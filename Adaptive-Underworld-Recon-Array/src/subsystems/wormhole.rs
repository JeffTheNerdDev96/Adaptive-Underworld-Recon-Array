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

use crate::core::eve_data::{WormholeTypeInfo, eve_data};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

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
        let elapsed_secs = (Utc::now().timestamp() - self.created_at_utc).max(0) as f64;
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
}

impl Default for WormholeChain {
    fn default() -> Self {
        let mut chain = Self {
            nodes: Vec::new(),
            next_id: 1,
            extra_links: Vec::new(),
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
    let low = raw.to_ascii_lowercase();
    if low.contains("wormhole") {
        "Wormhole".to_string()
    } else if low.contains("data") {
        "Data Site".to_string()
    } else if low.contains("relic") {
        "Relic Site".to_string()
    } else if low.contains("gas") {
        "Gas Site".to_string()
    } else if low.contains("combat") {
        "Combat Site".to_string()
    } else if low.contains("ore") {
        "Ore Site".to_string()
    } else if raw.trim().is_empty() {
        "Cosmic Signature".to_string()
    } else {
        raw.trim().to_string()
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
    pub fn lookup_wormhole_type(code: &str) -> Option<&'static WormholeTypeInfo> {
        let key = code.trim().to_uppercase();
        eve_data().wormhole.wormhole_types.get(&key)
    }

    pub fn lookup_system_metadata(name: &str) -> (String, Option<String>, Vec<String>) {
        let trimmed = name.trim();
        let key = trimmed.to_uppercase();
        let data = &eve_data().wormhole;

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

        if key.starts_with('J') && key.len() == 7 && key[1..].chars().all(|c| c.is_ascii_digit()) {
            return (classify_j_number(&key).to_string(), None, Vec::new());
        }

        // Check K-Space map
        if let Some((_, sys)) = crate::subsystems::map::eve_map().lookup_system(trimmed) {
            let cls = if sys.security >= 0.45 {
                "Highsec"
            } else if sys.security > 0.0 {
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
        self.next_id += 1;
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
        id
    }

    /// Non-destructive Set Home: preserves all existing nodes, links, and signatures.
    /// If `name` already exists in the chain, promotes it to Home; otherwise updates/prepends root.
    pub fn set_home_system(&mut self, name: &str, class_override: Option<&str>) -> usize {
        let trimmed = name.trim();
        if let Some(idx) = self
            .nodes
            .iter()
            .position(|n| n.system_name.eq_ignore_ascii_case(trimmed))
        {
            let target_id = self.nodes[idx].id;
            if let Some(old_root) = self
                .nodes
                .iter_mut()
                .find(|n| n.parent_id.is_none() && n.id != target_id)
            {
                old_root.parent_id = Some(target_id);
                if old_root.incoming_wh_type == "HOME" {
                    old_root.incoming_wh_type = "K162".to_string();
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
            return root.id;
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
    }

    pub fn log_mass_jump(&mut self, node_id: usize, mass_kg: u64) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.mass_used_kg = node.mass_used_kg.saturating_add(mass_kg);
            let max_m = node.max_mass_kg.max(1);
            let pct_used = (node.mass_used_kg as f64) / (max_m as f64);
            node.mass_state = if pct_used >= 0.90 {
                MassState::Critical
            } else if pct_used >= 0.50 {
                MassState::Reduced
            } else {
                MassState::Fresh
            };
        }
    }

    pub fn reset_mass(&mut self, node_id: usize) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.mass_used_kg = 0;
            node.mass_state = MassState::Fresh;
        }
    }

    /// Update EOL statuses based on elapsed time; returns `(eol_count, expired_count)`.
    pub fn update_timers(&mut self) -> (usize, usize) {
        let mut eol = 0usize;
        let mut expired = 0usize;
        for node in &mut self.nodes {
            if node.parent_id.is_none() || node.lifetime_state == LifetimeState::NoTimer {
                continue;
            }
            let rem = node.remaining_hours();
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
        self.nodes.retain(|n| !to_remove.contains(&n.id));
        self.extra_links
            .retain(|l| !to_remove.contains(&l.from_id) && !to_remove.contains(&l.to_id));
    }

    pub fn remove_signature(&mut self, node_id: usize, sig_id: &str) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.signatures
                .retain(|s| !s.sig_id.eq_ignore_ascii_case(sig_id));
        }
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

        if !self.nodes.iter().any(|n| n.id == node_id) {
            return 0;
        }

        let matches: Vec<(usize, usize, String)> = re_sig
            .find_iter(raw_text)
            .map(|m| (m.start(), m.end(), m.as_str().to_uppercase()))
            .collect();

        let mut added = 0usize;
        for idx in 0..matches.len() {
            let (_, end, ref sig_id) = matches[idx];
            let chunk_end = matches
                .get(idx + 1)
                .map(|(s, _, _)| *s)
                .unwrap_or(raw_text.len());
            let chunk = raw_text[end..chunk_end].trim();

            let (group, name, pct) = if chunk.contains('\t') {
                let cols: Vec<&str> = chunk.split('\t').map(|s| s.trim()).collect();
                // After sig_id: cols[0] is usually "Cosmic Signature", cols[1] group, cols[2] name, cols[3] pct
                let mut g = String::new();
                let mut n = String::new();
                let mut p = re_pct
                    .captures(chunk)
                    .map(|c| c[1].replace(' ', ""))
                    .unwrap_or_else(|| "0%".to_string());
                for col in cols {
                    let low = col.to_ascii_lowercase();
                    if col.is_empty()
                        || low == "cosmic signature"
                        || low == "cosmic anomaly"
                        || re_dist.is_match(col)
                    {
                        continue;
                    }
                    if col.ends_with('%') {
                        p = col.replace(' ', "");
                        continue;
                    }
                    if g.is_empty()
                        && (low.contains("wormhole")
                            || low.contains("data")
                            || low.contains("relic")
                            || low.contains("gas")
                            || low.contains("combat")
                            || low.contains("ore"))
                    {
                        g = normalize_sig_group(col);
                    } else if n.is_empty() {
                        n = col.to_string();
                    }
                }
                if g.is_empty() {
                    g = "Cosmic Signature".to_string();
                }
                (g, n, p)
            } else {
                // Collapsed single-line / space-separated chunk
                let pct = re_pct
                    .captures(chunk)
                    .map(|c| c[1].replace(' ', ""))
                    .unwrap_or_else(|| "0%".to_string());
                let stripped = re_dist.replace_all(chunk, "");
                let stripped = re_pct.replace_all(&stripped, "");
                let stripped = stripped
                    .replace("Cosmic Signature", "")
                    .replace("Cosmic Anomaly", "");
                let cleaned = stripped.trim();
                let g = normalize_sig_group(cleaned);
                let n = cleaned
                    .replace("Wormhole", "")
                    .replace("Data Site", "")
                    .replace("Relic Site", "")
                    .replace("Gas Site", "")
                    .replace("Combat Site", "")
                    .replace("Ore Site", "")
                    .trim()
                    .to_string();
                (g, n, pct)
            };

            if self.add_or_update_signature(node_id, sig_id, &group, &name, &pct) {
                added += 1;
            }
        }

        added
    }

    pub fn weather_effects(
        effect_name: &str,
        wh_class: &str,
    ) -> Option<(String, HashMap<String, f64>)> {
        let phenom = eve_data().wormhole.weather_phenomena.get(effect_name)?;
        let tier = wh_class
            .trim_start_matches(['C', 'c'])
            .chars()
            .next()
            .filter(|c| ('1'..='6').contains(c))
            .map(|c| c.to_string())
            .unwrap_or_else(|| "3".to_string());
        let mods = phenom.effects.get(&tier).cloned().unwrap_or_default();
        Some((phenom.description.clone(), mods))
    }
}
