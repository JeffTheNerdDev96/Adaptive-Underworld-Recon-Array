// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Directional Scanner (D-Scan) Parser, Tactical Object Detector, Range Bracket
// Categorizer, 5-Tier Threat Verdict & Snapshot Diffing Engine (100% Pure Rust).

//! Directional Scanner (D-Scan) parser, 20-pattern tactical object detector, 5-tier threat verdict classifier, and snapshot baseline differ.

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{parse_float_safe, parse_int_eu_safe};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::time::Instant;

const AU_KM: f64 = 149_597_870.7;

/// 5-tier overall D-Scan tactical threat verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum DScanThreatVerdict {
    #[default]
    Clear,
    Yellow,
    Amber,
    Red,
    Critical,
}

impl DScanThreatVerdict {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Clear => "CLEAR",
            Self::Yellow => "YELLOW (ACTIVE HOSTILES)",
            Self::Amber => "AMBER (EWAR / FLEET THREAT)",
            Self::Red => "RED (HIGH COMBAT / TACKLE THREAT)",
            Self::Critical => "CRITICAL (CAPITAL / TITAN OMNI-THREAT)",
        }
    }
}

/// 4 tactical range brackets matching EVE grid & point distances.
#[derive(Debug, Clone, Default)]
pub struct DScanRangeBrackets {
    pub point_le_20km: usize,
    pub grid_20_150km: usize,
    pub off_grid_gt_150km: usize,
    pub dscan_sphere: usize,
}

#[derive(Debug, Clone)]
pub struct DScanClassSummary {
    pub ship_class: String,
    pub threat_classification: String,
    pub total_count: usize,
    pub closest_au: Option<f64>,
    pub ships: Vec<(String, usize, Option<f64>)>,
}

#[derive(Debug, Clone)]
pub struct DScanAnalysis {
    pub created_at: Instant,
    pub total_ships: usize,
    pub threat_verdict: DScanThreatVerdict,
    pub range_brackets: DScanRangeBrackets,
    pub class_summaries: Vec<DScanClassSummary>,
    pub ship_counts: HashMap<String, usize>,
    pub ship_closest_au: HashMap<String, f64>,
    pub threat_counts: BTreeMap<String, usize>,
    pub tactical_objects: BTreeMap<String, usize>,
    pub closest_ship_au: Option<f64>,
    pub on_grid_count: usize,
    pub raw_line_count: usize,
}

impl Default for DScanAnalysis {
    fn default() -> Self {
        Self {
            created_at: Instant::now(),
            total_ships: 0,
            threat_verdict: DScanThreatVerdict::Clear,
            range_brackets: DScanRangeBrackets::default(),
            class_summaries: Vec::new(),
            ship_counts: HashMap::new(),
            ship_closest_au: HashMap::new(),
            threat_counts: BTreeMap::new(),
            tactical_objects: BTreeMap::new(),
            closest_ship_au: None,
            on_grid_count: 0,
            raw_line_count: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DScanSnapshotDiff {
    pub added: Vec<(String, usize)>,
    pub removed: Vec<(String, usize)>,
    pub unchanged_total: usize,
    pub time_delta_sec: f64,
}

struct DScanRegexes {
    qty_prefix: Regex,
    qty_bare_prefix: Regex,
    qty_suffix: Regex,
    dist_au: Regex,
    dist_km: Regex,
    dist_m: Regex,
    seg_split: Regex,
}

static DSCAN_RE: OnceLock<DScanRegexes> = OnceLock::new();

fn re() -> &'static DScanRegexes {
    DSCAN_RE.get_or_init(|| DScanRegexes {
        qty_prefix: Regex::new(r"^(\d{1,3})\s*[xX*]\s*(.+)$").expect("valid static regex"),
        qty_bare_prefix: Regex::new(r"^(\d{1,3})\s+(.+)$").expect("valid static regex"),
        qty_suffix: Regex::new(r"^(.*?)\s+[xX*]\s*(\d{1,3})$").expect("valid static regex"),
        dist_au: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*au\b")
            .expect("valid static regex"),
        dist_km: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*km\b")
            .expect("valid static regex"),
        dist_m: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*m\b").expect("valid static regex"),
        seg_split: Regex::new(r"[,;|]+").expect("valid static regex"),
    })
}

const TACTICAL_OBJECT_PATTERNS: &[(&str, &str)] = &[
    ("combat scanner probe", "Combat Scanner Probes"),
    ("core scanner probe", "Core Scanner Probes"),
    ("mobile warp disruptor", "Warp Disruption Bubble"),
    ("warp disruption field", "Warp Disruption Bubble"),
    ("cynosural", "Cynosural Field / Beacon"),
    ("mobile cyno", "Mobile Cyno Inhibitor/Beacon"),
    ("mobile depot", "Mobile Depot"),
    ("mobile tractor unit", "Mobile Tractor Unit"),
    ("astrahus", "Upwell Citadel (Astrahus)"),
    ("fortizar", "Upwell Citadel (Fortizar)"),
    ("keepstar", "Upwell Citadel (Keepstar)"),
    ("raitaru", "Upwell EC (Raitaru)"),
    ("azbel", "Upwell EC (Azbel)"),
    ("sotiyo", "Upwell EC (Sotiyo)"),
    ("athanor", "Upwell Refinery (Athanor)"),
    ("tatara", "Upwell Refinery (Tatara)"),
    ("ansiblex", "Ansiblex Jump Gate"),
    ("pharolux", "Pharolux Cyno Beacon"),
    ("tenebrex", "Tenebrex Cyno Jammer"),
    ("force field", "POS Force Field"),
];

/// Format distance in AU with exact `m` / `km` precision for on-grid ranges (`< 10,000 km`).
pub fn format_distance_au(au: Option<f64>) -> String {
    let Some(v) = au else {
        return "-".to_string();
    };
    let km = v * AU_KM;
    if km < 1.0 {
        format!("{:.0} m", km * 1000.0)
    } else if v < 0.1 {
        format!("{:.0} km", km)
    } else {
        format!("{:.2} AU", v)
    }
}

fn parse_distance_au(text: &str) -> Option<(f64, bool)> {
    let rx = re();
    if let Some(c) = rx.dist_au.captures(text) {
        let au = parse_float_safe(&c[1])?;
        return Some((au, false));
    }
    if let Some(c) = rx.dist_km.captures(text) {
        let km = parse_float_safe(&c[1])?;
        return Some((km / AU_KM, km <= 1000.0));
    }
    if let Some(c) = rx.dist_m.captures(text) {
        let m = parse_int_eu_safe(&c[1])
            .map(|v| v as f64)
            .or_else(|| parse_float_safe(&c[1]))?;
        return Some((m / (AU_KM * 1000.0), true));
    }
    None
}

/// Greedy 4->1 n-gram ship finder for free-text lines like `"Sabre on gate 14 km"`.
fn find_ship_ngram(text: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let data = eve_data();
    let tokens: Vec<String> = text
        .split_whitespace()
        .map(|t| {
            t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .to_string()
        })
        .filter(|t| !t.is_empty())
        .collect();
    for i in 0..tokens.len() {
        for n in (1..=4).rev() {
            if i + n > tokens.len() {
                continue;
            }
            let phrase = tokens[i..i + n].join(" ");
            if let Some((canon, info)) = data.lookup_ship(&phrase) {
                return Some((canon, &info.ship_class, &info.threat));
            }
        }
    }
    None
}

fn class_threat_label(ship_class: &str) -> &'static str {
    let c = ship_class.to_ascii_lowercase();
    if c.contains("titan")
        || c.contains("supercarrier")
        || c.contains("dreadnought")
        || c.contains("carrier")
        || c.contains("force auxiliary")
    {
        "CAPITAL / SUPER"
    } else if c.contains("recon") || c.contains("electronic attack") {
        "EWAR / CYNO"
    } else if c.contains("logistics") {
        "LOGISTICS"
    } else if c.contains("interdictor")
        || c.contains("heavy interdiction")
        || c.contains("interceptor")
    {
        "TACKLE / BUBBLE"
    } else if c.contains("strategic cruiser")
        || c.contains("battleship")
        || c.contains("marauder")
        || c.contains("black ops")
    {
        "HEAVY COMBAT"
    } else if c.contains("covert") || c.contains("stealth bomber") {
        "COVERT / CLOAKY"
    } else {
        "COMBAT"
    }
}

pub fn parse_dscan(raw_text: &str) -> DScanAnalysis {
    let data = eve_data();
    let rx = re();
    let mut analysis = DScanAnalysis::default();
    let mut by_class: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut threat_flags = DScanThreatFlags::default();

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        analysis.raw_line_count += 1;

        // Branch 1: Standard EVE tab-delimited D-Scan rows (`type_id \t name \t ship_type \t distance`)
        if trimmed.contains('\t') {
            let cols: Vec<&str> = trimmed.split('\t').map(|s| s.trim()).collect();
            let (dist_au, on_grid) = parse_distance_au(trimmed)
                .map(|(au, og)| (Some(au), og))
                .unwrap_or((None, false));

            let mut is_tactical_object = false;
            let mut found_ship: Option<(&str, &str, &str)> = None;

            // Check column 2 (Type) authoritatively when present. Never fall back to col 1
            // (pilot-editable ship name) if col 2 is non-empty, preventing a Wreck or Capsule
            // renamed "Sabre" from being miscounted as a Sabre!
            if let Some(type_col) = cols.get(2) {
                let low_type = type_col.to_ascii_lowercase();
                for &(needle, label) in TACTICAL_OBJECT_PATTERNS {
                    if low_type.contains(needle) {
                        *analysis
                            .tactical_objects
                            .entry(label.to_string())
                            .or_insert(0) += 1;
                        is_tactical_object = true;
                        break;
                    }
                }
                if !is_tactical_object
                    && !type_col.is_empty()
                    && !low_type.contains("wreck")
                    && low_type != "capsule"
                    && !type_col.chars().all(|c| c.is_ascii_digit())
                    && let Some((canon, info)) = data.lookup_ship(type_col)
                {
                    found_ship = Some((canon, &info.ship_class, &info.threat));
                }
            } else {
                // 2-column tab row: inspect columns without a separate Type column
                for col in &cols {
                    if col.is_empty() || col.chars().all(|c| c.is_ascii_digit()) {
                        continue;
                    }
                    if let Some((canon, info)) = data.lookup_ship(col) {
                        found_ship = Some((canon, &info.ship_class, &info.threat));
                        break;
                    }
                }
            }

            if is_tactical_object {
                continue;
            }
            if let Some((name, class, threat)) = found_ship {
                record_ship(
                    &mut analysis,
                    &mut by_class,
                    &ShipRecordEntry {
                        name,
                        class,
                        threat,
                        qty: 1,
                        dist_au,
                        on_grid,
                    },
                    &mut threat_flags,
                );
            } else {
                let low = trimmed.to_ascii_lowercase();
                for &(needle, label) in TACTICAL_OBJECT_PATTERNS {
                    if low.contains(needle) {
                        *analysis
                            .tactical_objects
                            .entry(label.to_string())
                            .or_insert(0) += 1;
                        break;
                    }
                }
            }
            continue;
        }

        // Branch 2: Flexible free-text / comma / semicolon / pipe lists (`5x Sabre, 3x Muninn`, `8 Muninn`, `Sabre 14 km`)
        for seg in rx.seg_split.split(trimmed) {
            let s = seg.trim();
            if s.is_empty() {
                continue;
            }
            let (dist_au, on_grid) = parse_distance_au(s)
                .map(|(au, og)| (Some(au), og))
                .unwrap_or((None, false));

            let mut qty = 1usize;
            let mut candidate = s.to_string();
            if let Some(c) = rx.qty_prefix.captures(s) {
                qty = c[1].parse::<usize>().unwrap_or(1).clamp(1, 500);
                candidate = c[2].trim().to_string();
            } else if let Some(c) = rx.qty_suffix.captures(s) {
                qty = c[2].parse::<usize>().unwrap_or(1).clamp(1, 500);
                candidate = c[1].trim().to_string();
            } else if let Some(c) = rx.qty_bare_prefix.captures(s) {
                let n = c[1].parse::<usize>().unwrap_or(0);
                // Guard `< 200` so EVE type IDs (e.g. `22456 Sabre`) are never treated as quantities
                if (1..200).contains(&n) {
                    qty = n;
                    candidate = c[2].trim().to_string();
                }
            }

            let found = data
                .lookup_ship(&candidate)
                .map(|(canon, info)| (canon, info.ship_class.as_str(), info.threat.as_str()))
                .or_else(|| find_ship_ngram(&candidate));

            if let Some((name, class, threat)) = found {
                record_ship(
                    &mut analysis,
                    &mut by_class,
                    &ShipRecordEntry {
                        name,
                        class,
                        threat,
                        qty,
                        dist_au,
                        on_grid,
                    },
                    &mut threat_flags,
                );
            } else {
                let low = s.to_ascii_lowercase();
                for &(needle, label) in TACTICAL_OBJECT_PATTERNS {
                    if low.contains(needle) {
                        *analysis
                            .tactical_objects
                            .entry(label.to_string())
                            .or_insert(0) += 1;
                        break;
                    }
                }
            }
        }
    }

    // Compute 5-tier overall threat verdict
    analysis.threat_verdict = if analysis.total_ships == 0 {
        DScanThreatVerdict::Clear
    } else if threat_flags.has_capital || analysis.total_ships >= 35 {
        DScanThreatVerdict::Critical
    } else if threat_flags.has_high_combat_or_tackle
        || analysis.on_grid_count >= 5
        || analysis.total_ships >= 15
    {
        DScanThreatVerdict::Red
    } else if threat_flags.has_ewar_or_logi || analysis.total_ships >= 5 {
        DScanThreatVerdict::Amber
    } else {
        DScanThreatVerdict::Yellow
    };

    let mut summaries: Vec<DScanClassSummary> = by_class
        .into_iter()
        .map(|(ship_class, ship_map)| {
            let total_count: usize = ship_map.values().sum();
            let mut cls_closest: Option<f64> = None;
            let mut ships: Vec<(String, usize, Option<f64>)> = ship_map
                .into_iter()
                .map(|(n, q)| {
                    let au = analysis.ship_closest_au.get(&n).copied();
                    if let Some(a) = au {
                        cls_closest = Some(cls_closest.map_or(a, |c| c.min(a)));
                    }
                    (n, q, au)
                })
                .collect();
            ships.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let threat_classification = class_threat_label(&ship_class).to_string();
            DScanClassSummary {
                ship_class,
                threat_classification,
                total_count,
                closest_au: cls_closest,
                ships,
            }
        })
        .collect();
    summaries.sort_by_key(|a| std::cmp::Reverse(a.total_count));
    analysis.class_summaries = summaries;

    analysis
}

struct ShipRecordEntry<'a> {
    name: &'a str,
    class: &'a str,
    threat: &'a str,
    qty: usize,
    dist_au: Option<f64>,
    on_grid: bool,
}

#[derive(Default)]
struct DScanThreatFlags {
    has_capital: bool,
    has_high_combat_or_tackle: bool,
    has_ewar_or_logi: bool,
}

fn record_ship(
    analysis: &mut DScanAnalysis,
    by_class: &mut BTreeMap<String, BTreeMap<String, usize>>,
    entry: &ShipRecordEntry<'_>,
    flags: &mut DScanThreatFlags,
) {
    let ShipRecordEntry {
        name,
        class,
        threat,
        qty,
        dist_au,
        on_grid,
    } = *entry;
    analysis.total_ships += qty;
    if on_grid {
        analysis.on_grid_count += qty;
    }
    if let Some(au) = dist_au {
        let km = au * AU_KM;
        if km <= 20.0 {
            analysis.range_brackets.point_le_20km += qty;
        } else if km <= 150.0 {
            analysis.range_brackets.grid_20_150km += qty;
        } else if au <= 14.3 {
            analysis.range_brackets.off_grid_gt_150km += qty;
            analysis.range_brackets.dscan_sphere += qty;
        } else {
            analysis.range_brackets.off_grid_gt_150km += qty;
        }
        analysis.closest_ship_au = Some(analysis.closest_ship_au.map_or(au, |cur| cur.min(au)));
        analysis
            .ship_closest_au
            .entry(name.to_string())
            .and_modify(|cur| *cur = cur.min(au))
            .or_insert(au);
    }

    let c_low = class.to_ascii_lowercase();
    if c_low.contains("titan")
        || c_low.contains("supercarrier")
        || c_low.contains("dreadnought")
        || c_low.contains("carrier")
        || c_low.contains("force auxiliary")
    {
        flags.has_capital = true;
    } else if c_low.contains("interdictor")
        || c_low.contains("heavy interdiction")
        || c_low.contains("strategic cruiser")
        || c_low.contains("battleship")
        || c_low.contains("marauder")
        || c_low.contains("black ops")
    {
        flags.has_high_combat_or_tackle = true;
    } else if c_low.contains("recon")
        || c_low.contains("electronic attack")
        || c_low.contains("logistics")
    {
        flags.has_ewar_or_logi = true;
    }

    *analysis.ship_counts.entry(name.to_string()).or_insert(0) += qty;
    let cls = if class.is_empty() { "Unknown" } else { class };
    *by_class
        .entry(cls.to_string())
        .or_default()
        .entry(name.to_string())
        .or_insert(0) += qty;
    if !threat.is_empty() {
        *analysis
            .threat_counts
            .entry(threat.to_string())
            .or_insert(0) += qty;
    }
}

pub fn diff_snapshots(prev: &DScanAnalysis, curr: &DScanAnalysis) -> DScanSnapshotDiff {
    let mut diff = DScanSnapshotDiff {
        time_delta_sec: curr
            .created_at
            .saturating_duration_since(prev.created_at)
            .as_secs_f64(),
        ..Default::default()
    };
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
    diff.added
        .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    diff.removed
        .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    diff
}
