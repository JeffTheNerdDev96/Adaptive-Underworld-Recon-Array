// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Directional Scanner (D-Scan) Parser, Class Grouping & Snapshot Diffing Engine.

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{parse_float_safe, parse_int_eu_safe};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct DScanEntry {
    pub ship_name: String,
    pub ship_class: String,
    pub threat: String,
    pub count: usize,
    pub closest_au: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct DScanClassSummary {
    pub ship_class: String,
    pub total_count: usize,
    pub ships: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct DScanAnalysis {
    pub total_ships: usize,
    pub class_summaries: Vec<DScanClassSummary>,
    pub ship_counts: HashMap<String, usize>,
    pub threat_counts: BTreeMap<String, usize>,
    pub on_grid_count: usize,
    pub raw_line_count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct DScanSnapshotDiff {
    pub added: Vec<(String, usize)>,
    pub removed: Vec<(String, usize)>,
    pub unchanged_total: usize,
}

struct DScanRegexes {
    qty_prefix: Regex,
    qty_suffix: Regex,
    dist_au: Regex,
    dist_km: Regex,
    dist_m: Regex,
}

static DSCAN_RE: OnceLock<DScanRegexes> = OnceLock::new();

fn re() -> &'static DScanRegexes {
    DSCAN_RE.get_or_init(|| DScanRegexes {
        qty_prefix: Regex::new(r"^(\d+)\s*[xX*]\s*(.+)$").unwrap(),
        qty_suffix: Regex::new(r"^(.*?)\s+[xX*]\s*(\d+)$").unwrap(),
        dist_au: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*au\b").unwrap(),
        dist_km: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*km\b").unwrap(),
        dist_m: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*m\b").unwrap(),
    })
}

fn parse_distance_au(text: &str) -> Option<(f64, bool)> {
    let rx = re();
    if let Some(c) = rx.dist_au.captures(text) {
        let au = parse_float_safe(&c[1])?;
        return Some((au, false));
    }
    if let Some(c) = rx.dist_km.captures(text) {
        let km = parse_float_safe(&c[1])?;
        return Some((km / 149_597_870.7, km <= 1000.0));
    }
    if let Some(c) = rx.dist_m.captures(text) {
        let m = parse_int_eu_safe(&c[1]).map(|v| v as f64).or_else(|| parse_float_safe(&c[1]))?;
        return Some((m / 149_597_870_700.0, true));
    }
    None
}

pub fn parse_dscan(raw_text: &str) -> DScanAnalysis {
    let data = eve_data();
    let rx = re();
    let mut analysis = DScanAnalysis::default();
    let mut by_class: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        analysis.raw_line_count += 1;

        let mut qty = 1usize;
        let mut found_ship: Option<(&str, &str, &str)> = None; // (name, class, threat)
        let mut on_grid = false;

        if let Some((_, og)) = parse_distance_au(trimmed) {
            on_grid = og;
        }

        // Standard EVE D-Scan clipboard format: type_id \t name \t ship_type \t distance
        let cols: Vec<&str> = trimmed.split('\t').map(|s| s.trim()).collect();
        for col in &cols {
            if col.is_empty() || col.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if let Some((canon, info)) = data.lookup_ship(col) {
                found_ship = Some((canon, &info.ship_class, &info.threat));
                break;
            }
        }

        // Fallback: quantity notation ("5x Sabre", "Sabre x5") or free-text ship name
        if found_ship.is_none() {
            let mut candidate = trimmed.to_string();
            if let Some(c) = rx.qty_prefix.captures(trimmed) {
                qty = c[1].parse::<usize>().unwrap_or(1).clamp(1, 500);
                candidate = c[2].trim().to_string();
            } else if let Some(c) = rx.qty_suffix.captures(trimmed) {
                qty = c[2].parse::<usize>().unwrap_or(1).clamp(1, 500);
                candidate = c[1].trim().to_string();
            }
            if let Some((canon, info)) = data.lookup_ship(&candidate) {
                found_ship = Some((canon, &info.ship_class, &info.threat));
            }
        }

        if let Some((name, class, threat)) = found_ship {
            analysis.total_ships += qty;
            if on_grid {
                analysis.on_grid_count += qty;
            }
            *analysis.ship_counts.entry(name.to_string()).or_insert(0) += qty;
            let cls = if class.is_empty() { "Unknown" } else { class };
            *by_class
                .entry(cls.to_string())
                .or_default()
                .entry(name.to_string())
                .or_insert(0) += qty;
            if !threat.is_empty() {
                *analysis.threat_counts.entry(threat.to_string()).or_insert(0) += qty;
            }
        }
    }

    let mut summaries: Vec<DScanClassSummary> = by_class
        .into_iter()
        .map(|(ship_class, ship_map)| {
            let total_count: usize = ship_map.values().sum();
            let mut ships: Vec<(String, usize)> = ship_map.into_iter().collect();
            ships.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            DScanClassSummary {
                ship_class,
                total_count,
                ships,
            }
        })
        .collect();
    summaries.sort_by(|a, b| b.total_count.cmp(&a.total_count));
    analysis.class_summaries = summaries;

    analysis
}

pub fn diff_snapshots(prev: &DScanAnalysis, curr: &DScanAnalysis) -> DScanSnapshotDiff {
    let mut diff = DScanSnapshotDiff::default();
    for (ship, &c_qty) in &curr.ship_counts {
        let p_qty = *prev.ship_counts.get(ship).unwrap_or(&0);
        if c_qty > p_qty {
            diff.added.push((ship.clone(), c_qty - p_qty));
            diff.unchanged_total += p_qty;
        } else {
            diff.unchanged_total += c_qty;
        }
    }
    for (ship, &p_qty) in &prev.ship_counts {
        let c_qty = *curr.ship_counts.get(ship).unwrap_or(&0);
        if p_qty > c_qty {
            diff.removed.push((ship.clone(), p_qty - c_qty));
        }
    }
    diff.added.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    diff.removed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    diff
}
