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

use crate::core::eve_data::ships_data;
use crate::core::input_safety::{parse_float_safe, parse_int_eu_safe};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::time::Instant;

const AU_KM: f64 = 149_597_870.7;
const MAX_DSCAN_INPUT_BYTES: usize = 2 * 1024 * 1024;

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
}

static DSCAN_RE: OnceLock<DScanRegexes> = OnceLock::new();

fn re() -> &'static DScanRegexes {
    DSCAN_RE.get_or_init(|| DScanRegexes {
        qty_prefix: Regex::new(r"^(\d{1,3})\s*[xX*]\s*(.+)$").expect("valid static regex"),
        qty_bare_prefix: Regex::new(r"^(\d{1,3})\s+(.+)$").expect("valid static regex"),
        qty_suffix: Regex::new(r"^(.*?)\s+[xX*]\s*(\d{1,3})$").expect("valid static regex"),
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

#[inline]
fn is_word_boundary_after(text: &str, idx: usize) -> bool {
    if idx >= text.len() {
        return true;
    }
    let b = text.as_bytes()[idx];
    if b < 0x80 {
        !(b.is_ascii_alphanumeric() || b == b'_')
    } else {
        text[idx..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '_')
    }
}

/// Format distance in AU with exact `m` / `km` precision for on-grid ranges (`< 10,000 km`).
pub fn format_distance_au(au: Option<f64>) -> String {
    let Some(v) = au else {
        return "-".to_string();
    };
    if !v.is_finite() || v < 0.0 {
        return "-".to_string();
    }
    let km = v * AU_KM;
    if km < 1.0 {
        format!("{:.0} m", km * 1000.0)
    } else if v < 0.1 {
        format!("{:.0} km", km)
    } else {
        format!("{:.2} AU", v)
    }
}

/// Single-pass distance parser supporting `AU`, `km`, and `m` suffixes without regex overhead.
fn parse_distance_au(text: &str) -> Option<(f64, bool)> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut best_km: Option<(f64, bool)> = None;
    let mut best_m: Option<(f64, bool)> = None;

    while i < len {
        let b = bytes[i];
        if !b.is_ascii_digit() {
            i += 1;
            continue;
        }
        // Reject leading minus sign on standalone negative numbers (e.g. `-5 km`)
        if i > 0 && bytes[i - 1] == b'-' && (i == 1 || !bytes[i - 2].is_ascii_alphanumeric()) {
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            continue;
        }

        let num_start = i;
        let mut last_digit_end = i + 1;
        let mut j = i + 1;
        while j < len {
            let c = bytes[j];
            if c.is_ascii_digit() {
                j += 1;
                last_digit_end = j;
            } else if matches!(c, b',' | b'.' | b' ' | b'\t') {
                j += 1;
            } else if c == 0xC2 && j + 1 < len && bytes[j + 1] == 0xA0 {
                j += 2;
            } else if c == 0xE2 && j + 2 < len && bytes[j + 1] == 0x80 && bytes[j + 2] == 0xAF {
                j += 3;
            } else {
                break;
            }
        }

        let num_slice = &text[num_start..last_digit_end];
        if j + 2 <= len
            && bytes[j..j + 2].eq_ignore_ascii_case(b"au")
            && is_word_boundary_after(text, j + 2)
        {
            if let Some(au) = parse_float_safe(num_slice)
                && au.is_finite()
                && au >= 0.0
            {
                return Some((au, false));
            }
            i = j + 2;
        } else if j + 2 <= len
            && bytes[j..j + 2].eq_ignore_ascii_case(b"km")
            && is_word_boundary_after(text, j + 2)
        {
            if best_km.is_none()
                && let Some(km) = parse_float_safe(num_slice)
                && km.is_finite()
                && km >= 0.0
            {
                best_km = Some((km / AU_KM, km <= 1000.0));
            }
            i = j + 2;
        } else if j < len
            && bytes[j].eq_ignore_ascii_case(&b'm')
            && is_word_boundary_after(text, j + 1)
        {
            if best_km.is_none()
                && best_m.is_none()
                && let Some(m) = parse_int_eu_safe(num_slice)
                    .map(|v| v as f64)
                    .or_else(|| parse_float_safe(num_slice))
                && m.is_finite()
                && m >= 0.0
            {
                best_m = Some((m / (AU_KM * 1000.0), true));
            }
            i = j + 1;
        } else {
            i = j.max(i + 1);
        }
    }

    best_km.or(best_m)
}

/// Greedy 4->1 n-gram ship finder for free-text lines like `"Sabre on gate 14 km"`.
fn find_ship_ngram(text: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let ships = ships_data();
    let tokens: Vec<&str> = text
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-'))
        .filter(|t| !t.is_empty())
        .collect();

    let mut stack_buf = [0u8; 128];
    for i in 0..tokens.len() {
        for n in (1..=4).rev() {
            if i + n > tokens.len() {
                continue;
            }
            let slice = &tokens[i..i + n];
            let total_len: usize = slice.iter().map(|s| s.len()).sum::<usize>() + (n - 1);
            if total_len <= stack_buf.len() {
                let mut pos = 0usize;
                for (k, tok) in slice.iter().enumerate() {
                    if k > 0 {
                        stack_buf[pos] = b' ';
                        pos += 1;
                    }
                    let b = tok.as_bytes();
                    stack_buf[pos..pos + b.len()].copy_from_slice(b);
                    pos += b.len();
                }
                if let Ok(phrase) = std::str::from_utf8(&stack_buf[..pos])
                    && let Some((canon, info)) = ships.lookup_ship(phrase)
                {
                    return Some((canon, &info.ship_class, &info.threat));
                }
            } else {
                let phrase = slice.join(" ");
                if let Some((canon, info)) = ships.lookup_ship(&phrase) {
                    return Some((canon, &info.ship_class, &info.threat));
                }
            }
        }
    }
    None
}

fn class_threat_label(ship_class: &str) -> &'static str {
    if contains_ascii_ci(ship_class, "titan")
        || contains_ascii_ci(ship_class, "supercarrier")
        || contains_ascii_ci(ship_class, "dreadnought")
        || contains_ascii_ci(ship_class, "carrier")
        || contains_ascii_ci(ship_class, "force auxiliary")
    {
        "CAPITAL / SUPER"
    } else if contains_ascii_ci(ship_class, "recon")
        || contains_ascii_ci(ship_class, "electronic attack")
    {
        "EWAR / CYNO"
    } else if contains_ascii_ci(ship_class, "logistics") {
        "LOGISTICS"
    } else if contains_ascii_ci(ship_class, "interdictor")
        || contains_ascii_ci(ship_class, "heavy interdiction")
        || contains_ascii_ci(ship_class, "interceptor")
    {
        "TACKLE / BUBBLE"
    } else if contains_ascii_ci(ship_class, "strategic cruiser")
        || contains_ascii_ci(ship_class, "battleship")
        || contains_ascii_ci(ship_class, "marauder")
        || contains_ascii_ci(ship_class, "black ops")
    {
        "HEAVY COMBAT"
    } else if contains_ascii_ci(ship_class, "covert")
        || contains_ascii_ci(ship_class, "stealth bomber")
    {
        "COVERT / CLOAKY"
    } else {
        "COMBAT"
    }
}

#[inline]
fn record_tactical_object(analysis: &mut DScanAnalysis, label: &'static str) {
    if let Some(cnt) = analysis.tactical_objects.get_mut(label) {
        *cnt = cnt.saturating_add(1);
    } else {
        analysis.tactical_objects.insert(label.to_string(), 1);
    }
}

fn match_tactical_object(text: &str) -> Option<&'static str> {
    for &(needle, label) in TACTICAL_OBJECT_PATTERNS {
        if contains_ascii_ci(text, needle) {
            return Some(label);
        }
    }
    None
}

pub fn parse_dscan(raw_text: &str) -> DScanAnalysis {
    let raw_text = cap_utf8(raw_text, MAX_DSCAN_INPUT_BYTES);
    let ships = ships_data();
    let rx = re();
    let mut analysis = DScanAnalysis::default();
    let mut by_class: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut threat_flags = DScanThreatFlags::default();

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        analysis.raw_line_count = analysis.raw_line_count.saturating_add(1);

        // Branch 1: Standard EVE tab-delimited D-Scan rows (`type_id \t name \t ship_type \t distance`)
        if trimmed.contains('\t') {
            let mut split = trimmed.split('\t').map(str::trim);
            let c0 = split.next();
            let c1 = split.next();
            let c2 = split.next();
            let c3 = split.next();

            // Parse distance strictly from Col 3 on tab rows (prevents Col 1 pilot-name distance hijack)
            let (dist_au, on_grid) = c3
                .and_then(parse_distance_au)
                .map(|(au, og)| (Some(au), og))
                .unwrap_or((None, false));

            let mut is_tactical_object = false;
            let mut found_ship: Option<(&str, &str, &str)> = None;

            // Check column 2 (Type) authoritatively when present. Never fall back to col 1
            // (pilot-editable ship name) for ship matching OR tactical object scanning!
            if let Some(type_col) = c2 {
                if let Some(label) = match_tactical_object(type_col) {
                    record_tactical_object(&mut analysis, label);
                    is_tactical_object = true;
                }
                if !is_tactical_object
                    && !type_col.is_empty()
                    && !contains_ascii_ci(type_col, "wreck")
                    && !type_col.eq_ignore_ascii_case("capsule")
                    && !type_col.bytes().all(|b| b.is_ascii_digit())
                    && let Some((canon, info)) = ships.lookup_ship(type_col)
                {
                    found_ship = Some((canon, &info.ship_class, &info.threat));
                }
            } else {
                // 2-column tab row: inspect columns without a separate Type column
                for col in [c0, c1].into_iter().flatten() {
                    if col.is_empty()
                        || contains_ascii_ci(col, "wreck")
                        || col.eq_ignore_ascii_case("capsule")
                        || col.bytes().all(|b| b.is_ascii_digit())
                    {
                        continue;
                    }
                    if let Some((canon, info)) = ships.lookup_ship(col) {
                        found_ship = Some((canon, &info.ship_class, &info.threat));
                        break;
                    }
                }
                if found_ship.is_none() {
                    for col in [c0, c1].into_iter().flatten() {
                        if let Some(label) = match_tactical_object(col) {
                            record_tactical_object(&mut analysis, label);
                            break;
                        }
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
            }
            continue;
        }

        // Branch 2: Flexible free-text / comma / semicolon / pipe lists (`5x Sabre, 3x Muninn`, `8 Muninn`, `Sabre 14 km`)
        for seg in trimmed.split([',', ';', '|']) {
            let s = seg.trim();
            if s.is_empty() {
                continue;
            }
            let (dist_au, on_grid) = parse_distance_au(s)
                .map(|(au, og)| (Some(au), og))
                .unwrap_or((None, false));

            let mut qty = 1usize;
            let mut candidate = s;
            if let Some(c) = rx.qty_prefix.captures(s) {
                qty = c[1].parse::<usize>().unwrap_or(1).clamp(1, 500);
                candidate = c.get(2).map_or("", |m| m.as_str().trim());
            } else if let Some(c) = rx.qty_suffix.captures(s) {
                qty = c[2].parse::<usize>().unwrap_or(1).clamp(1, 500);
                candidate = c.get(1).map_or("", |m| m.as_str().trim());
            } else if let Some(c) = rx.qty_bare_prefix.captures(s) {
                let n = c[1].parse::<usize>().unwrap_or(0);
                // Guard `< 200` so EVE type IDs (e.g. `22456 Sabre`) are never treated as quantities
                if (1..200).contains(&n) {
                    qty = n;
                    candidate = c.get(2).map_or("", |m| m.as_str().trim());
                }
            }

            let found = ships
                .lookup_ship(candidate)
                .map(|(canon, info)| (canon, info.ship_class.as_str(), info.threat.as_str()))
                .or_else(|| find_ship_ngram(candidate));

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
            } else if let Some(label) = match_tactical_object(s) {
                record_tactical_object(&mut analysis, label);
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
            let mut total_count = 0usize;
            for &q in ship_map.values() {
                total_count = total_count.saturating_add(q);
            }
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
    analysis.total_ships = analysis.total_ships.saturating_add(qty);
    if on_grid {
        analysis.on_grid_count = analysis.on_grid_count.saturating_add(qty);
    }
    if let Some(au) = dist_au
        && au.is_finite()
        && au >= 0.0
    {
        let km = au * AU_KM;
        if km <= 20.0 {
            analysis.range_brackets.point_le_20km =
                analysis.range_brackets.point_le_20km.saturating_add(qty);
        } else if km <= 150.0 {
            analysis.range_brackets.grid_20_150km =
                analysis.range_brackets.grid_20_150km.saturating_add(qty);
        } else if au <= 14.3 {
            analysis.range_brackets.off_grid_gt_150km = analysis
                .range_brackets
                .off_grid_gt_150km
                .saturating_add(qty);
            analysis.range_brackets.dscan_sphere =
                analysis.range_brackets.dscan_sphere.saturating_add(qty);
        } else {
            analysis.range_brackets.off_grid_gt_150km = analysis
                .range_brackets
                .off_grid_gt_150km
                .saturating_add(qty);
        }
        analysis.closest_ship_au = Some(analysis.closest_ship_au.map_or(au, |cur| cur.min(au)));
        if let Some(cur) = analysis.ship_closest_au.get_mut(name) {
            *cur = cur.min(au);
        } else {
            analysis.ship_closest_au.insert(name.to_string(), au);
        }
    }

    if contains_ascii_ci(class, "titan")
        || contains_ascii_ci(class, "supercarrier")
        || contains_ascii_ci(class, "dreadnought")
        || contains_ascii_ci(class, "carrier")
        || contains_ascii_ci(class, "force auxiliary")
    {
        flags.has_capital = true;
    } else if contains_ascii_ci(class, "interdictor")
        || contains_ascii_ci(class, "heavy interdiction")
        || contains_ascii_ci(class, "strategic cruiser")
        || contains_ascii_ci(class, "battleship")
        || contains_ascii_ci(class, "marauder")
        || contains_ascii_ci(class, "black ops")
    {
        flags.has_high_combat_or_tackle = true;
    } else if contains_ascii_ci(class, "recon")
        || contains_ascii_ci(class, "electronic attack")
        || contains_ascii_ci(class, "logistics")
    {
        flags.has_ewar_or_logi = true;
    }

    if let Some(cur) = analysis.ship_counts.get_mut(name) {
        *cur = cur.saturating_add(qty);
    } else {
        analysis.ship_counts.insert(name.to_string(), qty);
    }

    let cls = if class.is_empty() { "Unknown" } else { class };
    if let Some(ship_map) = by_class.get_mut(cls) {
        if let Some(cur) = ship_map.get_mut(name) {
            *cur = cur.saturating_add(qty);
        } else {
            ship_map.insert(name.to_string(), qty);
        }
    } else {
        let mut ship_map = BTreeMap::new();
        ship_map.insert(name.to_string(), qty);
        by_class.insert(cls.to_string(), ship_map);
    }

    if !threat.is_empty() {
        if let Some(cur) = analysis.threat_counts.get_mut(threat) {
            *cur = cur.saturating_add(qty);
        } else {
            analysis.threat_counts.insert(threat.to_string(), qty);
        }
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
            diff.unchanged_total = diff.unchanged_total.saturating_add(p_qty);
        } else {
            diff.unchanged_total = diff.unchanged_total.saturating_add(c_qty);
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
