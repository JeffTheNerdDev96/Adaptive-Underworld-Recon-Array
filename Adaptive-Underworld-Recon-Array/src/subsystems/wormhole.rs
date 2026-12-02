// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Anokis Wormhole Chain Mapper:
// - Interactive topology tree for J-Space (C1-C6, Thera, Pochven, K-Space)
// - Full WORMHOLE_TYPES lookup (max mass, jump mass, lifetime hours, dest class)
// - Rolling mass jump logger with automatic Fresh -> Reduced -> Critical state
// - Real-time connection lifetime countdowns with automatic EOL & Clear Expired
// - Static exit resolution & environmental weather effects from wormhole.json
// - EVE Probe Scanner clipboard ingestion & signature filtering/deletion
// - Local JSON save/load

use crate::core::eve_data::{eve_data, WormholeTypeInfo};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MassState {
    Fresh,
    Reduced,
    Critical,
}

impl MassState {
    pub fn as_str(&self) -> &'static str {
        match self {
            MassState::Fresh => "Fresh (>50%)",
            MassState::Reduced => "Reduced (<50%)",
            MassState::Critical => "Crit (<10%)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LifetimeState {
    Stable,
    EndOfLife,
}

impl LifetimeState {
    pub fn as_str(&self) -> &'static str {
        match self {
            LifetimeState::Stable => "Stable (>4h)",
            LifetimeState::EndOfLife => "EOL (<4h)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CosmicSignature {
    pub sig_id: String,
    pub group: String,
    pub name: String,
    pub signal_pct: String,
}

fn default_timestamp() -> i64 {
    Utc::now().timestamp()
}

fn default_lifetime() -> u32 {
    24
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
        if self.parent_id.is_none() || self.lifetime_hours == 0 {
            return f64::INFINITY;
        }
        let elapsed_secs = (Utc::now().timestamp() - self.created_at_utc).max(0) as f64;
        (self.lifetime_hours as f64) - (elapsed_secs / 3600.0)
    }

    pub fn is_expired(&self) -> bool {
        self.parent_id.is_some() && self.remaining_hours() <= 0.0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeChain {
    pub nodes: Vec<WormholeNode>,
    pub next_id: usize,
}

impl Default for WormholeChain {
    fn default() -> Self {
        let mut chain = Self {
            nodes: Vec::new(),
            next_id: 1,
        };
        chain.add_system("J115405", None, "HOME");
        chain
    }
}

impl WormholeChain {
    pub fn lookup_wormhole_type(code: &str) -> Option<&'static WormholeTypeInfo> {
        let key = code.trim().to_uppercase();
        eve_data().wormhole.wormhole_types.get(&key)
    }

    pub fn lookup_system_metadata(name: &str) -> (String, Option<String>, Vec<String>) {
        let key = name.trim().to_uppercase();
        let data = &eve_data().wormhole;
        if let Some(canon) = data.canonical_wh_systems.get(&key) {
            return (
                canon.class_label(),
                canon.effect.clone(),
                canon.statics.clone(),
            );
        }
        if key == "THERA" {
            return ("Thera".to_string(), None, vec!["K162".to_string()]);
        }
        if key.starts_with('J') && key.len() == 7 && key[1..].chars().all(|c| c.is_ascii_digit()) {
            return ("J-Space".to_string(), None, Vec::new());
        }
        // Check K-Space map
        if let Some((_, sys)) = crate::subsystems::map::eve_map().lookup_system(name) {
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
        let trimmed = name.trim();
        let wh_code = wh_type.trim().to_uppercase();
        let (wh_class, effect, statics) = Self::lookup_system_metadata(trimmed);
        let wh_info = Self::lookup_wormhole_type(&wh_code);
        let max_mass_kg = wh_info.map(|w| w.max_mass_kg).unwrap_or(2_000_000_000);
        let jump_mass_kg = wh_info.map(|w| w.jump_mass_kg).unwrap_or(300_000_000);
        let lifetime_hours = wh_info.map(|w| w.lifetime_hours).unwrap_or(24);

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
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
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
            if node.parent_id.is_none() {
                continue;
            }
            let rem = node.remaining_hours();
            if rem <= 0.0 {
                node.lifetime_state = LifetimeState::EndOfLife;
                expired += 1;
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
    }

    pub fn remove_signature(&mut self, node_id: usize, sig_id: &str) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.signatures.retain(|s| !s.sig_id.eq_ignore_ascii_case(sig_id));
        }
    }

    /// Parse EVE Probe Scanner clipboard copy-paste into cosmic signatures for a node.
    pub fn ingest_probe_scanner(&mut self, node_id: usize, raw_text: &str) -> usize {
        let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) else {
            return 0;
        };
        let mut added = 0;
        for line in raw_text.lines() {
            let cols: Vec<&str> = line.split('\t').map(|s| s.trim()).collect();
            if cols.len() < 3 {
                continue;
            }
            let sig_id = cols[0].to_uppercase();
            if sig_id.len() != 7 || sig_id.as_bytes()[3] != b'-' {
                continue;
            }
            let group = cols.get(2).copied().unwrap_or("Cosmic Signature").to_string();
            let name = cols.get(3).copied().unwrap_or("").to_string();
            let signal_pct = cols.get(4).copied().unwrap_or("0%").to_string();

            if let Some(existing) = node.signatures.iter_mut().find(|s| s.sig_id == sig_id) {
                if !group.is_empty() {
                    existing.group = group;
                }
                if !name.is_empty() {
                    existing.name = name;
                }
                if !signal_pct.is_empty() {
                    existing.signal_pct = signal_pct;
                }
            } else {
                node.signatures.push(CosmicSignature {
                    sig_id,
                    group,
                    name,
                    signal_pct,
                });
                added += 1;
            }
        }
        added
    }

    pub fn weather_effects(effect_name: &str, wh_class: &str) -> Option<(String, HashMap<String, f64>)> {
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
