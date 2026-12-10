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

/// Kilometers per Astronomical Unit (IAU definition).
const AU_KM: f64 = 149_597_870.7;

/// Maximum input byte length accepted by [`parse_dscan`] to bound parse cost.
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
    /// Return a human-readable uppercase banner label for this threat tier.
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

/// Aggregated ship counts and closest distance for a single ship class in a D-Scan.
#[derive(Debug, Clone)]
pub struct DScanClassSummary {
    pub ship_class: String,
    pub threat_classification: String,
    pub total_count: usize,
    pub closest_au: Option<f64>,
    pub ships: Vec<(String, usize, Option<f64>)>,
}

/// Complete parsed Directional Scanner snapshot with counts, distances, tactical objects, and verdict.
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

/// Delta between two consecutive [`DScanAnalysis`] snapshots.
#[derive(Debug, Clone, Default)]
pub struct DScanSnapshotDiff {
    pub added: Vec<(String, usize)>,
    pub removed: Vec<(String, usize)>,
    pub unchanged_total: usize,
    pub time_delta_sec: f64,
}

/// Lazily compiled quantity regexes for free-text D-Scan lines.
struct DScanRegexes {
    qty_prefix: Regex,
    qty_bare_prefix: Regex,
    qty_suffix: Regex,
}

/// Process-wide singleton storage for [`DScanRegexes`].
static DSCAN_RE: OnceLock<DScanRegexes> = OnceLock::new();

/// Return the lazily initialized [`DScanRegexes`] singleton.
fn re() -> &'static DScanRegexes {
    DSCAN_RE.get_or_init(|| DScanRegexes {
        qty_prefix: Regex::new(r"^(\d{1,3})\s*[xX*]\s*(.+)$").expect("valid static regex"),
        qty_bare_prefix: Regex::new(r"^(\d{1,3})\s+(.+)$").expect("valid static regex"),
        qty_suffix: Regex::new(r"^(.*?)\s+[xX*]\s*(\d{1,3})$").expect("valid static regex"),
    })
}

/// 20-pattern table mapping lowercase D-Scan substrings to tactical object display labels.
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

/// Ship-class keywords identifying capital and supercapital hulls.
const CAPITAL_KEYWORDS: &[&str] = &[
    "titan",
    "supercarrier",
    "dreadnought",
    "carrier",
    "force auxiliary",
];

/// Ship-class keywords identifying high-combat or heavy tackle hulls for threat tiering.
const HIGH_COMBAT_TACKLE_KEYWORDS: &[&str] = &[
    "interdictor",
    "heavy interdiction",
    "strategic cruiser",
    "battleship",
    "marauder",
    "black ops",
];

/// Ship-class keywords identifying EWAR or logistics hulls for threat tiering.
const EWAR_LOGI_KEYWORDS: &[&str] = &["recon", "electronic attack", "logistics"];

/// Ordered rules mapping ship-class keywords to human-readable [`DScanClassSummary`] threat labels.
const CLASS_THREAT_RULES: &[(&[&str], &str)] = &[
    (CAPITAL_KEYWORDS, "CAPITAL / SUPER"),
    (&["recon", "electronic attack"], "EWAR / CYNO"),
    (&["logistics"], "LOGISTICS"),
    (
        &["interdictor", "heavy interdiction", "interceptor"],
        "TACKLE / BUBBLE",
    ),
    (
        &["strategic cruiser", "battleship", "marauder", "black ops"],
        "HEAVY COMBAT",
    ),
    (&["covert", "stealth bomber"], "COVERT / CLOAKY"),
];

/// Supported EVE D-Scan distance units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DistanceUnit {
    Au,
    Km,
    Meters,
}

/// Suffix-to-unit specification entry, ordered longest suffix first.
struct DistanceUnitSpec {
    suffix: &'static [u8],
    unit: DistanceUnit,
}

/// Unit suffix lookup table (longest match first so `"km"` matches before `"m"`).
const DISTANCE_UNITS: [DistanceUnitSpec; 3] = [
    DistanceUnitSpec {
        suffix: b"au",
        unit: DistanceUnit::Au,
    },
    DistanceUnitSpec {
        suffix: b"km",
        unit: DistanceUnit::Km,
    },
    DistanceUnitSpec {
        suffix: b"m",
        unit: DistanceUnit::Meters,
    },
];

/// Truncate `s` to at most `max_bytes` on a valid UTF-8 character boundary.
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

/// Case-insensitive ASCII substring search where `needle_lower` is already lowercase.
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

/// Return `true` if `haystack` contains any lowercase ASCII needle in `needles`.
#[inline]
fn contains_any_ascii_ci(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|&n| contains_ascii_ci(haystack, n))
}

/// Return `true` if byte offset `idx` in `text` is at end-of-string or a non-word character.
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

/// Return `true` if the digit at `digit_idx` is immediately preceded by a standalone `-` sign.
#[inline]
fn is_negative_number_prefix(bytes: &[u8], digit_idx: usize) -> bool {
    digit_idx > 0
        && bytes[digit_idx - 1] == b'-'
        && (digit_idx == 1 || !bytes[digit_idx - 2].is_ascii_alphanumeric())
}

/// Advance past a formatted number (digits, `,`, `.`, spaces, NBSP, NNBSP) starting at `start`.
/// Returns `(last_digit_end, unit_start)`.
fn scan_number_span(bytes: &[u8], start: usize) -> (usize, usize) {
    let len = bytes.len();
    let mut last_digit_end = start + 1;
    let mut j = start + 1;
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
    (last_digit_end, j)
}

/// Match a [`DistanceUnit`] suffix at byte offset `pos` in `text`, verifying a trailing word boundary.
/// Returns `(unit, next_byte_index)`.
fn match_distance_unit(text: &str, pos: usize) -> Option<(DistanceUnit, usize)> {
    let bytes = text.as_bytes();
    for spec in &DISTANCE_UNITS {
        let end = pos + spec.suffix.len();
        if end <= bytes.len()
            && bytes[pos..end].eq_ignore_ascii_case(spec.suffix)
            && is_word_boundary_after(text, end)
        {
            return Some((spec.unit, end));
        }
    }
    None
}

/// Parse `num_slice` and convert it into `(distance_au, is_on_grid)` for the given [`DistanceUnit`].
fn convert_distance_to_au(num_slice: &str, unit: DistanceUnit) -> Option<(f64, bool)> {
    match unit {
        DistanceUnit::Au => {
            let au = parse_float_safe(num_slice)?;
            (au.is_finite() && au >= 0.0).then_some((au, false))
        }
        DistanceUnit::Km => {
            let km = parse_float_safe(num_slice)?;
            (km.is_finite() && km >= 0.0).then_some((km / AU_KM, km <= 1000.0))
        }
        DistanceUnit::Meters => {
            let m = parse_int_eu_safe(num_slice)
                .map(|v| v as f64)
                .or_else(|| parse_float_safe(num_slice))?;
            (m.is_finite() && m >= 0.0).then_some((m / (AU_KM * 1000.0), true))
        }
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
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        if is_negative_number_prefix(bytes, i) {
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            continue;
        }

        let (last_digit_end, unit_start) = scan_number_span(bytes, i);
        let num_slice = &text[i..last_digit_end];
        let Some((unit, next_i)) = match_distance_unit(text, unit_start) else {
            i = unit_start.max(i + 1);
            continue;
        };

        match unit {
            DistanceUnit::Au => {
                if let Some(val) = convert_distance_to_au(num_slice, unit) {
                    return Some(val);
                }
            }
            DistanceUnit::Km if best_km.is_none() => {
                best_km = convert_distance_to_au(num_slice, unit);
            }
            DistanceUnit::Meters if best_km.is_none() && best_m.is_none() => {
                best_m = convert_distance_to_au(num_slice, unit);
            }
            _ => {}
        }
        i = next_i;
    }

    best_km.or(best_m)
}

/// Look up a slice of whitespace-separated tokens in the ship database using a stack buffer.
fn lookup_ship_tokens(
    slice: &[&str],
    stack_buf: &mut [u8; 128],
) -> Option<(&'static str, &'static str, &'static str)> {
    let ships = ships_data();
    let total_len: usize = slice.iter().map(|s| s.len()).sum::<usize>() + (slice.len() - 1);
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
        std::str::from_utf8(&stack_buf[..pos])
            .ok()
            .and_then(|phrase| ships.lookup_ship(phrase))
            .map(|(canon, info)| (canon, info.ship_class.as_str(), info.threat.as_str()))
    } else {
        let phrase = slice.join(" ");
        ships
            .lookup_ship(&phrase)
            .map(|(canon, info)| (canon, info.ship_class.as_str(), info.threat.as_str()))
    }
}

/// Greedy 4->1 n-gram ship finder for free-text lines like `"Sabre on gate 14 km"`.
fn find_ship_ngram(text: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let tokens: Vec<&str> = text
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-'))
        .filter(|t| !t.is_empty())
        .collect();

    let mut stack_buf = [0u8; 128];
    for i in 0..tokens.len() {
        let max_n = 4.min(tokens.len() - i);
        for n in (1..=max_n).rev() {
            if let Some(hit) = lookup_ship_tokens(&tokens[i..i + n], &mut stack_buf) {
                return Some(hit);
            }
        }
    }
    None
}

/// Map a ship class string to its tactical threat category label.
fn class_threat_label(ship_class: &str) -> &'static str {
    for &(keywords, label) in CLASS_THREAT_RULES {
        if contains_any_ascii_ci(ship_class, keywords) {
            return label;
        }
    }
    "COMBAT"
}

/// Increment or insert a tactical object count in `analysis.tactical_objects`.
#[inline]
fn record_tactical_object(analysis: &mut DScanAnalysis, label: &'static str) {
    if let Some(cnt) = analysis.tactical_objects.get_mut(label) {
        *cnt = cnt.saturating_add(1);
    } else {
        analysis.tactical_objects.insert(label.to_string(), 1);
    }
}

/// Match `text` against [`TACTICAL_OBJECT_PATTERNS`] and return the first matching label.
fn match_tactical_object(text: &str) -> Option<&'static str> {
    for &(needle, label) in TACTICAL_OBJECT_PATTERNS {
        if contains_ascii_ci(text, needle) {
            return Some(label);
        }
    }
    None
}

/// Return `true` if a D-Scan cell should be skipped during ship lookup (empty, wreck, capsule, or pure digits).
#[inline]
fn is_ignored_ship_cell(cell: &str) -> bool {
    cell.is_empty()
        || contains_ascii_ci(cell, "wreck")
        || cell.eq_ignore_ascii_case("capsule")
        || cell.bytes().all(|b| b.is_ascii_digit())
}

/// Resolve a 2-column tab row (without a dedicated Type column) to a ship or tactical object.
fn match_two_col_tab_row(
    c0: Option<&str>,
    c1: Option<&str>,
    analysis: &mut DScanAnalysis,
) -> Option<(&'static str, &'static str, &'static str)> {
    let ships = ships_data();
    for col in [c0, c1].into_iter().flatten() {
        if is_ignored_ship_cell(col) {
            continue;
        }
        if let Some((canon, info)) = ships.lookup_ship(col) {
            return Some((canon, info.ship_class.as_str(), info.threat.as_str()));
        }
    }
    for col in [c0, c1].into_iter().flatten() {
        if let Some(label) = match_tactical_object(col) {
            record_tactical_object(analysis, label);
            break;
        }
    }
    None
}

/// Parse one tab-delimited EVE D-Scan row (`type_id \t name \t ship_type \t distance` or 2-col).
fn parse_tab_dscan_line(
    trimmed: &str,
    analysis: &mut DScanAnalysis,
    by_class: &mut BTreeMap<String, BTreeMap<String, usize>>,
    threat_flags: &mut DScanThreatFlags,
) {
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

    let found_ship = if let Some(type_col) = c2 {
        // Check column 2 (Type) authoritatively when present. Never fall back to col 1
        // (pilot-editable ship name) for ship matching OR tactical object scanning!
        if let Some(label) = match_tactical_object(type_col) {
            record_tactical_object(analysis, label);
            return;
        }
        if is_ignored_ship_cell(type_col) {
            None
        } else {
            ships_data()
                .lookup_ship(type_col)
                .map(|(canon, info)| (canon, info.ship_class.as_str(), info.threat.as_str()))
        }
    } else {
        match_two_col_tab_row(c0, c1, analysis)
    };

    if let Some((name, class, threat)) = found_ship {
        record_ship(
            analysis,
            by_class,
            &ShipRecordEntry {
                name,
                class,
                threat,
                qty: 1,
                dist_au,
                on_grid,
            },
            threat_flags,
        );
    }
}

/// Extract an optional quantity multiplier and ship candidate substring from a free-text segment.
fn extract_freetext_qty_and_candidate<'a>(seg: &'a str, rx: &DScanRegexes) -> (usize, &'a str) {
    if let Some(c) = rx.qty_prefix.captures(seg) {
        let qty = c[1].parse::<usize>().unwrap_or(1).clamp(1, 500);
        let candidate = c.get(2).map_or("", |m| m.as_str().trim());
        return (qty, candidate);
    }
    if let Some(c) = rx.qty_suffix.captures(seg) {
        let qty = c[2].parse::<usize>().unwrap_or(1).clamp(1, 500);
        let candidate = c.get(1).map_or("", |m| m.as_str().trim());
        return (qty, candidate);
    }
    if let Some(c) = rx.qty_bare_prefix.captures(seg) {
        let n = c[1].parse::<usize>().unwrap_or(0);
        // Guard `< 200` so EVE type IDs (e.g. `22456 Sabre`) are never treated as quantities
        if (1..200).contains(&n) {
            let candidate = c.get(2).map_or("", |m| m.as_str().trim());
            return (n, candidate);
        }
    }
    (1, seg)
}

/// Parse one free-text / comma / semicolon / pipe D-Scan line (`5x Sabre, 3x Muninn`, `Sabre 14 km`).
fn parse_freetext_dscan_line(
    trimmed: &str,
    analysis: &mut DScanAnalysis,
    by_class: &mut BTreeMap<String, BTreeMap<String, usize>>,
    threat_flags: &mut DScanThreatFlags,
) {
    let ships = ships_data();
    let rx = re();
    for seg in trimmed.split([',', ';', '|']) {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        let (dist_au, on_grid) = parse_distance_au(s)
            .map(|(au, og)| (Some(au), og))
            .unwrap_or((None, false));
        let (qty, candidate) = extract_freetext_qty_and_candidate(s, rx);

        let found = ships
            .lookup_ship(candidate)
            .map(|(canon, info)| (canon, info.ship_class.as_str(), info.threat.as_str()))
            .or_else(|| find_ship_ngram(candidate));

        if let Some((name, class, threat)) = found {
            record_ship(
                analysis,
                by_class,
                &ShipRecordEntry {
                    name,
                    class,
                    threat,
                    qty,
                    dist_au,
                    on_grid,
                },
                threat_flags,
            );
        } else if let Some(label) = match_tactical_object(s) {
            record_tactical_object(analysis, label);
        }
    }
}

/// Compute the 5-tier [`DScanThreatVerdict`] from accumulated counts and ship-class threat flags.
fn compute_threat_verdict(
    analysis: &DScanAnalysis,
    flags: &DScanThreatFlags,
) -> DScanThreatVerdict {
    if analysis.total_ships == 0 {
        DScanThreatVerdict::Clear
    } else if flags.has_capital || analysis.total_ships >= 35 {
        DScanThreatVerdict::Critical
    } else if flags.has_high_combat_or_tackle
        || analysis.on_grid_count >= 5
        || analysis.total_ships >= 15
    {
        DScanThreatVerdict::Red
    } else if flags.has_ewar_or_logi || analysis.total_ships >= 5 {
        DScanThreatVerdict::Amber
    } else {
        DScanThreatVerdict::Yellow
    }
}

/// Build sorted [`DScanClassSummary`] entries from per-class hull counts and closest distances.
fn build_class_summaries(
    by_class: BTreeMap<String, BTreeMap<String, usize>>,
    ship_closest_au: &HashMap<String, f64>,
) -> Vec<DScanClassSummary> {
    let mut summaries: Vec<DScanClassSummary> = by_class
        .into_iter()
        .map(|(ship_class, ship_map)| {
            let total_count = ship_map
                .values()
                .fold(0usize, |acc, &q| acc.saturating_add(q));
            let mut cls_closest: Option<f64> = None;
            let mut ships: Vec<(String, usize, Option<f64>)> = ship_map
                .into_iter()
                .map(|(n, q)| {
                    let au = ship_closest_au.get(&n).copied();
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
    summaries
}

/// Parse raw Directional Scanner clipboard text (tab-delimited or free-text) into a [`DScanAnalysis`].
pub fn parse_dscan(raw_text: &str) -> DScanAnalysis {
    let raw_text = cap_utf8(raw_text, MAX_DSCAN_INPUT_BYTES);
    let mut analysis = DScanAnalysis::default();
    let mut by_class: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut threat_flags = DScanThreatFlags::default();

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        analysis.raw_line_count = analysis.raw_line_count.saturating_add(1);

        if trimmed.contains('\t') {
            parse_tab_dscan_line(trimmed, &mut analysis, &mut by_class, &mut threat_flags);
        } else {
            parse_freetext_dscan_line(trimmed, &mut analysis, &mut by_class, &mut threat_flags);
        }
    }

    analysis.threat_verdict = compute_threat_verdict(&analysis, &threat_flags);
    analysis.class_summaries = build_class_summaries(by_class, &analysis.ship_closest_au);
    analysis
}

/// Parameters for recording one parsed ship entry into [`DScanAnalysis`].
struct ShipRecordEntry<'a> {
    name: &'a str,
    class: &'a str,
    threat: &'a str,
    qty: usize,
    dist_au: Option<f64>,
    on_grid: bool,
}

/// Boolean escalation flags accumulated while scanning ships in a D-Scan.
#[derive(Default)]
struct DScanThreatFlags {
    has_capital: bool,
    has_high_combat_or_tackle: bool,
    has_ewar_or_logi: bool,
}

/// Update range brackets and closest-distance trackers for a finite non-negative distance in AU.
fn update_distance_brackets(analysis: &mut DScanAnalysis, name: &str, qty: usize, au: f64) {
    let km = au * AU_KM;
    if km <= 20.0 {
        analysis.range_brackets.point_le_20km =
            analysis.range_brackets.point_le_20km.saturating_add(qty);
    } else if km <= 150.0 {
        analysis.range_brackets.grid_20_150km =
            analysis.range_brackets.grid_20_150km.saturating_add(qty);
    } else {
        analysis.range_brackets.off_grid_gt_150km = analysis
            .range_brackets
            .off_grid_gt_150km
            .saturating_add(qty);
        if au <= 14.3 {
            analysis.range_brackets.dscan_sphere =
                analysis.range_brackets.dscan_sphere.saturating_add(qty);
        }
    }
    analysis.closest_ship_au = Some(analysis.closest_ship_au.map_or(au, |cur| cur.min(au)));
    if let Some(cur) = analysis.ship_closest_au.get_mut(name) {
        *cur = cur.min(au);
    } else {
        analysis.ship_closest_au.insert(name.to_string(), au);
    }
}

/// Set threat escalation flags in `flags` based on a hull's ship class.
fn update_threat_flags(class: &str, flags: &mut DScanThreatFlags) {
    if contains_any_ascii_ci(class, CAPITAL_KEYWORDS) {
        flags.has_capital = true;
    } else if contains_any_ascii_ci(class, HIGH_COMBAT_TACKLE_KEYWORDS) {
        flags.has_high_combat_or_tackle = true;
    } else if contains_any_ascii_ci(class, EWAR_LOGI_KEYWORDS) {
        flags.has_ewar_or_logi = true;
    }
}

/// Increment a ship's count inside the nested `by_class[class][name]` map.
fn increment_class_ship_count(
    by_class: &mut BTreeMap<String, BTreeMap<String, usize>>,
    class: &str,
    name: &str,
    qty: usize,
) {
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
}

/// Record a matched ship into counts, range brackets, class buckets, and threat flags.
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
        update_distance_brackets(analysis, name, qty, au);
    }

    update_threat_flags(class, flags);

    if let Some(cur) = analysis.ship_counts.get_mut(name) {
        *cur = cur.saturating_add(qty);
    } else {
        analysis.ship_counts.insert(name.to_string(), qty);
    }

    increment_class_ship_count(by_class, class, name, qty);

    if !threat.is_empty() {
        if let Some(cur) = analysis.threat_counts.get_mut(threat) {
            *cur = cur.saturating_add(qty);
        } else {
            analysis.threat_counts.insert(threat.to_string(), qty);
        }
    }
}

/// Compute added, removed, and unchanged ship counts between two [`DScanAnalysis`] snapshots.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_distance_au_handles_au_km_meters_and_priorities() {
        let (au, on_grid) = parse_distance_au("4.5 AU").expect("AU");
        assert!((au - 4.5).abs() < 1e-9);
        assert!(!on_grid);

        let (km_au, km_og) = parse_distance_au("14 km").expect("km");
        assert!((km_au - 14.0 / AU_KM).abs() < 1e-12);
        assert!(km_og);

        let (far_km_au, far_km_og) = parse_distance_au("2,500 km").expect("far km");
        assert!((far_km_au - 2500.0 / AU_KM).abs() < 1e-12);
        assert!(!far_km_og);

        let (m_au, m_og) = parse_distance_au("500 m").expect("meters");
        assert!((m_au - 500.0 / (AU_KM * 1000.0)).abs() < 1e-15);
        assert!(m_og);

        // AU takes precedence over km/m in the same string
        let (prio_au, prio_og) = parse_distance_au("500 m / 2.0 AU").expect("priority");
        assert!((prio_au - 2.0).abs() < 1e-9);
        assert!(!prio_og);

        // Negative numbers and non-word-boundary suffixes are rejected
        assert!(parse_distance_au("-5 km").is_none());
        assert!(parse_distance_au("10ms").is_none());
        assert!(parse_distance_au("5kmh").is_none());
        assert!(parse_distance_au("-").is_none());
    }

    #[test]
    fn format_distance_au_formats_ranges_cleanly() {
        assert_eq!(format_distance_au(None), "-");
        assert_eq!(format_distance_au(Some(-1.0)), "-");
        assert_eq!(format_distance_au(Some(f64::NAN)), "-");
        assert_eq!(format_distance_au(Some(500.0 / (AU_KM * 1000.0))), "500 m");
        assert_eq!(format_distance_au(Some(25.0 / AU_KM)), "25 km");
        assert_eq!(format_distance_au(Some(4.25)), "4.25 AU");
    }

    #[test]
    fn parse_dscan_tab_rows_brackets_tactical_objects_and_isolation() {
        let scan = "\
            22456\tTitan 1 m\tSabre\t14 km\n\
            12015\tDPS 1\tMuninn\t80 km\n\
            11987\tLogi 1\tScimitar\t5.2 AU\n\
            30488\tProbe\tCombat Scanner Probe\t2.0 AU\n\
            12015\tDead\tMuninn Wreck\t10 km\n\
            670\tPod\tCapsule\t10 km\n\
        ";
        let analysis = parse_dscan(scan);
        assert_eq!(analysis.raw_line_count, 6);
        assert_eq!(analysis.total_ships, 3);
        assert_eq!(analysis.on_grid_count, 2);
        assert_eq!(analysis.range_brackets.point_le_20km, 1);
        assert_eq!(analysis.range_brackets.grid_20_150km, 1);
        assert_eq!(analysis.range_brackets.off_grid_gt_150km, 1);
        assert_eq!(analysis.range_brackets.dscan_sphere, 1);
        assert_eq!(
            analysis.tactical_objects.get("Combat Scanner Probes"),
            Some(&1)
        );
        // Pilot name "Titan 1 m" in Col 1 must NOT escalate to Critical or hijack distance
        assert_eq!(analysis.threat_verdict, DScanThreatVerdict::Red);
        assert!(analysis.ship_counts.get("Sabre") == Some(&1));
        assert!(analysis.ship_counts.get("Muninn") == Some(&1));
        assert!(analysis.ship_counts.get("Scimitar") == Some(&1));
    }

    #[test]
    fn parse_dscan_freetext_quantities_type_id_guard_and_verdicts() {
        assert_eq!(parse_dscan("").threat_verdict, DScanThreatVerdict::Clear);

        let freetext = "5x Muninn, Sabre x2 | 22456 Sabre; Mobile Depot";
        let analysis = parse_dscan(freetext);
        assert_eq!(analysis.ship_counts.get("Muninn"), Some(&5));
        assert_eq!(analysis.ship_counts.get("Sabre"), Some(&3));
        assert_eq!(analysis.total_ships, 8);
        assert_eq!(analysis.tactical_objects.get("Mobile Depot"), Some(&1));
        assert_eq!(analysis.threat_verdict, DScanThreatVerdict::Red);

        let capital_scan = parse_dscan("1 Apostle");
        assert_eq!(capital_scan.threat_verdict, DScanThreatVerdict::Critical);
    }

    #[test]
    fn diff_snapshots_reports_added_removed_and_unchanged() {
        let prev = parse_dscan("3x Muninn, 2x Sabre");
        let curr = parse_dscan("5x Muninn, 1x Sabre, 1x Huginn");
        let diff = diff_snapshots(&prev, &curr);
        assert_eq!(diff.unchanged_total, 4);
        assert_eq!(
            diff.added,
            vec![("Muninn".to_string(), 2), ("Huginn".to_string(), 1)]
        );
        assert_eq!(diff.removed, vec![("Sabre".to_string(), 1)]);
    }
}
