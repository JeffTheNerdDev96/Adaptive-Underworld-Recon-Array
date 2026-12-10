// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Friendly vs. Hostile Fleet Composition Analyzer & Matchup Heuristics (Pure Rust):
// - Multi-format parser: EVE Overview, Fleet Window, D-Scan, comma lists,
//   bare-quantity lines (`8 Muninn`), double-space columns, & intel chat lines
// - Unmatched line counter, per-role hull breakdowns with `"+N more"` overflow
// - Logi-to-DPS ratio, Recon Threat Level, named hull callouts, doctrine/tank
//   counter advice, sequential primary-calling priority order

//! Friendly vs. hostile fleet composition parser, role breakdown, doctrine/tank detection, and primary-calling priority engine.

use crate::core::eve_data::{ShipInfo, ships_data};
use crate::core::fast_hash::FxHashMap;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::sync::OnceLock;

const MAX_FLEET_COMP_INPUT_BYTES: usize = 2 * 1024 * 1024;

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

#[derive(Debug, Clone, Default)]
pub struct FleetBreakdown {
    pub total_ships: usize,
    pub unmatched_lines: usize,
    pub logistics: usize,
    pub tackle_dictors: usize,
    pub strategic_cruisers: usize,
    pub mainline_dps: usize,
    pub recons_ewar: usize,
    pub covert_ops: usize,
    pub capitals: usize,
    pub support_other: usize,
    pub by_hull: BTreeMap<String, usize>,
    pub role_hulls: HashMap<String, BTreeMap<String, usize>>,
    pub detected_doctrine: String,
    pub dominant_tank: String,
}

#[derive(Debug, Clone)]
pub struct MatchupAssessment {
    pub friendly: FleetBreakdown,
    pub hostile: FleetBreakdown,
    pub verdict: String,
    pub recon_threat_level: String,
    pub logi_to_dps_summary: String,
    pub primary_order: Vec<String>,
    pub tactical_notes: Vec<String>,
}

struct CompRegexes {
    chat_prefix: Regex,
}

fn comp_re() -> &'static CompRegexes {
    static RE: OnceLock<CompRegexes> = OnceLock::new();
    RE.get_or_init(|| CompRegexes {
        chat_prefix: Regex::new(r"^\[\s*[\d.\s:]+\s*\]\s*[^>]+>\s*").expect("valid static regex"),
    })
}

#[inline]
fn ends_with_ascii_ci(s: &str, suffix: &str) -> bool {
    let sb = s.as_bytes();
    let pb = suffix.as_bytes();
    sb.len() >= pb.len() && sb[sb.len() - pb.len()..].eq_ignore_ascii_case(pb)
}

#[inline]
fn is_distance_cell(cell: &str) -> bool {
    let t = cell.trim();
    t == "-"
        || ends_with_ascii_ci(t, "km")
        || ends_with_ascii_ci(t, " m")
        || ends_with_ascii_ci(t, "m3")
        || ends_with_ascii_ci(t, "au")
}

#[inline]
fn is_wreck_or_capsule(cell: &str) -> bool {
    let t = cell.trim();
    t.eq_ignore_ascii_case("capsule") || contains_ascii_ci(t, "wreck")
}

/// Greedy left-to-right longest-hull scanner for free-text lines (`8 Muninn`,
/// `4 Cerberus, 4 Scimitar`, `[ 19:15:23 ] Scout > +3 Muninn Cerberus holding gate`).
fn consume_ships<'a>(
    segment: &'a str,
    tokens: &mut Vec<&'a str>,
    counts: &mut FxHashMap<&'static str, (usize, &'static ShipInfo)>,
) -> usize {
    let ships = ships_data();
    tokens.clear();
    for raw in segment.split_whitespace() {
        let tok = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '+');
        if !tok.is_empty() {
            tokens.push(tok);
        }
    }

    let mut stack_buf = [0u8; 128];
    let mut matched_total = 0usize;
    let mut i = 0usize;
    let mut pending_qty: Option<usize> = None;

    while i < tokens.len() {
        let tok = tokens[i];
        // Leading quantity token: `+3`, `8`, `5x`, `x5`
        if let Some(q) = parse_qty_token(tok) {
            pending_qty = Some(q);
            i += 1;
            continue;
        }
        // Try longest 4->1 n-gram ship match
        let mut hit = false;
        for n in (1..=4).rev() {
            if i + n > tokens.len() {
                continue;
            }
            let found = if n == 1 {
                ships.lookup_ship(tokens[i])
            } else {
                let slice = &tokens[i..i + n];
                let total_len: usize = slice.iter().map(|s| s.len()).sum::<usize>() + (n - 1);
                if total_len <= stack_buf.len() {
                    let mut pos = 0usize;
                    for (k, part) in slice.iter().enumerate() {
                        if k > 0 {
                            stack_buf[pos] = b' ';
                            pos += 1;
                        }
                        let b = part.as_bytes();
                        stack_buf[pos..pos + b.len()].copy_from_slice(b);
                        pos += b.len();
                    }
                    std::str::from_utf8(&stack_buf[..pos])
                        .ok()
                        .and_then(|phrase| ships.lookup_ship(phrase))
                } else {
                    let phrase = slice.join(" ");
                    ships.lookup_ship(&phrase)
                }
            };

            if let Some((canon, info)) = found {
                let mut qty = pending_qty.take().unwrap_or(1);
                // Check trailing `xN` token immediately after ship name
                if i + n < tokens.len()
                    && let Some(tq) = parse_trailing_x_token(tokens[i + n])
                {
                    qty = tq;
                    i += 1;
                }
                if let Some((cnt, _)) = counts.get_mut(canon) {
                    *cnt = cnt.saturating_add(qty);
                } else {
                    counts.insert(canon, (qty, info));
                }
                matched_total = matched_total.saturating_add(qty);
                i += n;
                hit = true;
                break;
            }
        }
        if !hit {
            pending_qty = None;
            i += 1;
        }
    }
    matched_total
}

fn parse_qty_token(tok: &str) -> Option<usize> {
    let t = tok.trim();
    if let Some(rest) = t.strip_prefix('+') {
        let n = rest.parse::<usize>().ok()?;
        return (1..200).contains(&n).then_some(n);
    }
    if let Some(rest) = t
        .strip_suffix('x')
        .or_else(|| t.strip_suffix('X'))
        .or_else(|| t.strip_suffix('*'))
    {
        let n = rest.parse::<usize>().ok()?;
        return (1..=500).contains(&n).then_some(n);
    }
    if let Some(rest) = t.strip_prefix('x').or_else(|| t.strip_prefix('X')) {
        let n = rest.parse::<usize>().ok()?;
        return (1..=500).contains(&n).then_some(n);
    }
    if t.bytes().all(|b| b.is_ascii_digit()) {
        let n = t.parse::<usize>().ok()?;
        // Guard `< 200` against EVE type IDs
        return (1..200).contains(&n).then_some(n);
    }
    None
}

fn parse_trailing_x_token(tok: &str) -> Option<usize> {
    let t = tok.trim();
    if let Some(rest) = t
        .strip_prefix('x')
        .or_else(|| t.strip_prefix('X'))
        .or_else(|| t.strip_prefix('*'))
    {
        let n = rest.parse::<usize>().ok()?;
        return (1..=500).contains(&n).then_some(n);
    }
    None
}

/// Match a tab-delimited row (`type_id \t name \t ship_type \t distance` or 2-col `name \t ship_type`).
/// When Col 2 exists, lookup is locked authoritatively to Col 2 so pilot-editable Col 1 never
/// matches when Col 2 is a Wreck, Capsule, or non-ship object.
fn match_tab_row(cols: &[&str]) -> Option<(&'static str, &'static ShipInfo)> {
    let ships = ships_data();
    if let Some(&c2) = cols.get(2) {
        if c2.is_empty()
            || is_distance_cell(c2)
            || is_wreck_or_capsule(c2)
            || c2.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        return ships.lookup_ship(c2);
    }

    // 2-column tab row: check Col 1 first; if Col 1 is Wreck/Capsule do not fall back to Col 0.
    let c1 = cols.get(1).copied().unwrap_or("");
    if is_wreck_or_capsule(c1) {
        return None;
    }
    if !c1.is_empty()
        && !is_distance_cell(c1)
        && !c1.bytes().all(|b| b.is_ascii_digit())
        && let Some(hit) = ships.lookup_ship(c1)
    {
        return Some(hit);
    }
    let c0 = cols.first().copied().unwrap_or("");
    if !c0.is_empty()
        && !is_distance_cell(c0)
        && !is_wreck_or_capsule(c0)
        && !c0.bytes().all(|b| b.is_ascii_digit())
    {
        return ships.lookup_ship(c0);
    }
    None
}

/// Columnar Overview / Fleet Window / D-Scan / Free-Text ship counter.
/// Returns `(ship_counts, unmatched_lines)`.
fn extract_fleet_ship_counts(
    raw_text: &str,
) -> (FxHashMap<&'static str, (usize, &'static ShipInfo)>, usize) {
    let raw_text = cap_utf8(raw_text, MAX_FLEET_COMP_INPUT_BYTES);
    let rx = comp_re();
    let mut counts: FxHashMap<&'static str, (usize, &'static ShipInfo)> = FxHashMap::default();
    let mut unmatched_lines = 0usize;
    let mut cols: Vec<&str> = Vec::with_capacity(8);
    let mut tokens: Vec<&str> = Vec::with_capacity(16);

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // 1. Tab-delimited columnar rows (EVE Overview / Fleet Window / D-Scan)
        if trimmed.contains('\t') {
            cols.clear();
            cols.extend(trimmed.split('\t').map(str::trim));
            if cols.len() >= 2 {
                if let Some((canon, info)) = match_tab_row(&cols) {
                    if let Some((cnt, _)) = counts.get_mut(canon) {
                        *cnt = cnt.saturating_add(1);
                    } else {
                        counts.insert(canon, (1, info));
                    }
                } else {
                    unmatched_lines = unmatched_lines.saturating_add(1);
                }
                continue;
            }
        }

        // 2. Free-text / comma-separated / chat intel lines
        let stripped = if trimmed.starts_with('[')
            && let Some(m) = rx.chat_prefix.find(trimmed)
        {
            &trimmed[m.end()..]
        } else {
            trimmed
        };
        let mut line_hits = 0usize;
        for seg in stripped.split([',', ';', '|']) {
            let s = seg.trim();
            if !s.is_empty() {
                line_hits = line_hits.saturating_add(consume_ships(s, &mut tokens, &mut counts));
            }
        }
        if line_hits == 0 {
            unmatched_lines = unmatched_lines.saturating_add(1);
        }
    }

    (counts, unmatched_lines)
}

#[derive(Debug, Clone)]
pub struct PreformattedRoleRow {
    pub role: &'static str,
    pub friendly_count: usize,
    pub hostile_count: usize,
    pub friendly_cell: String,
    pub hostile_cell: String,
    pub delta: isize,
}

pub const FLEET_ROLE_ORDER: [&str; 8] = [
    "Mainline DPS",
    "Logistics",
    "Strategic Cruisers (T3C)",
    "Interdictors / Tackle",
    "T2 Recons / EWAR",
    "Covert Ops / Bombers",
    "Capitals / Supers",
    "Support / Other",
];

/// Pre-format all 8 role summary rows for `CompositionTabState` once per assessment change.
pub fn preformat_matchup_role_rows(assessment: &MatchupAssessment) -> Vec<PreformattedRoleRow> {
    let f = &assessment.friendly;
    let h = &assessment.hostile;
    let counts = [
        (f.mainline_dps, h.mainline_dps),
        (f.logistics, h.logistics),
        (f.strategic_cruisers, h.strategic_cruisers),
        (f.tackle_dictors, h.tackle_dictors),
        (f.recons_ewar, h.recons_ewar),
        (f.covert_ops, h.covert_ops),
        (f.capitals, h.capitals),
        (f.support_other, h.support_other),
    ];
    FLEET_ROLE_ORDER
        .iter()
        .zip(counts)
        .map(|(&role, (fc, hc))| PreformattedRoleRow {
            role,
            friendly_count: fc,
            hostile_count: hc,
            friendly_cell: format_role_cell(fc, f.role_hulls.get(role)),
            hostile_cell: format_role_cell(hc, h.role_hulls.get(role)),
            delta: fc as isize - hc as isize,
        })
        .collect()
}

/// Format a per-role cell showing top 3 hulls plus `", +N more"` overflow indicator.
pub fn format_role_cell(total: usize, hulls: Option<&BTreeMap<String, usize>>) -> String {
    if total == 0 {
        return "0".to_string();
    }
    let Some(map) = hulls else {
        return total.to_string();
    };
    let mut items: Vec<(&String, &usize)> = map.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    let overflow = items.len().saturating_sub(3);
    let mut out = format!("{} (", total);
    for (idx, (name, qty)) in items.into_iter().take(3).enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{}x {}", qty, name);
    }
    if overflow > 0 {
        let _ = write!(out, ", +{} more)", overflow);
    } else {
        out.push(')');
    }
    out
}

fn top_hulls_list(hulls: Option<&BTreeMap<String, usize>>, limit: usize) -> String {
    let Some(map) = hulls else {
        return String::new();
    };
    let mut items: Vec<(&String, &usize)> = map.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    let mut out = String::new();
    for (idx, (n, q)) in items.into_iter().take(limit).enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{}x {}", q, n);
    }
    out
}

pub fn classify_fleet(raw_text: &str) -> FleetBreakdown {
    let (ship_counts, unmatched_lines) = extract_fleet_ship_counts(raw_text);
    let mut total_ships = 0usize;
    for &(qty, _) in ship_counts.values() {
        total_ships = total_ships.saturating_add(qty);
    }
    let mut fb = FleetBreakdown {
        total_ships,
        unmatched_lines,
        ..Default::default()
    };

    let mut shield_weight = 0usize;
    let mut armor_weight = 0usize;
    let mut top_mainline: Option<(&'static str, usize)> = None;

    for (canon, (qty, info)) in ship_counts {
        fb.by_hull.insert(canon.to_string(), qty);
        let cls = info.ship_class.as_str();
        let role = info.role.as_str();
        let threat = info.threat.as_str();
        let tank = info.tank.as_str();

        if contains_ascii_ci(tank, "shield") {
            shield_weight = shield_weight.saturating_add(qty);
        } else if contains_ascii_ci(tank, "armor") {
            armor_weight = armor_weight.saturating_add(qty);
        }

        // Force Auxiliary counts in BOTH Capitals and Logistics (capital logi backbone)
        let bucket = if contains_ascii_ci(cls, "force auxiliary") {
            fb.capitals = fb.capitals.saturating_add(qty);
            fb.logistics = fb.logistics.saturating_add(qty);
            let logi_entry = fb
                .role_hulls
                .entry("Logistics".to_string())
                .or_default()
                .entry(canon.to_string())
                .or_insert(0);
            *logi_entry = logi_entry.saturating_add(qty);
            "Capitals / Supers"
        } else if contains_ascii_ci(cls, "titan")
            || contains_ascii_ci(cls, "supercarrier")
            || contains_ascii_ci(cls, "dreadnought")
            || contains_ascii_ci(cls, "carrier")
        {
            fb.capitals = fb.capitals.saturating_add(qty);
            "Capitals / Supers"
        } else if contains_ascii_ci(cls, "logistics")
            || contains_ascii_ci(threat, "logi")
            || contains_ascii_ci(role, "logistics")
            || contains_ascii_ci(role, "remote repair")
            || contains_ascii_ci(role, "remote rep")
        {
            fb.logistics = fb.logistics.saturating_add(qty);
            "Logistics"
        } else if contains_ascii_ci(cls, "interdictor")
            || contains_ascii_ci(cls, "heavy interdiction")
            || contains_ascii_ci(cls, "interceptor")
            || contains_ascii_ci(threat, "bubble")
        {
            fb.tackle_dictors = fb.tackle_dictors.saturating_add(qty);
            "Interdictors / Tackle"
        } else if contains_ascii_ci(cls, "strategic cruiser") {
            fb.strategic_cruisers = fb.strategic_cruisers.saturating_add(qty);
            if top_mainline.is_none_or(|(_, q)| qty > q) {
                top_mainline = Some((canon, qty));
            }
            "Strategic Cruisers (T3C)"
        } else if contains_ascii_ci(cls, "recon")
            || contains_ascii_ci(cls, "electronic attack")
            || contains_ascii_ci(threat, "ecm")
            || contains_ascii_ci(role, "ewar")
        {
            fb.recons_ewar = fb.recons_ewar.saturating_add(qty);
            "T2 Recons / EWAR"
        } else if contains_ascii_ci(cls, "covert")
            || contains_ascii_ci(cls, "stealth bomber")
            || contains_ascii_ci(cls, "blockade runner")
            || contains_ascii_ci(threat, "covert")
        {
            fb.covert_ops = fb.covert_ops.saturating_add(qty);
            "Covert Ops / Bombers"
        } else if contains_ascii_ci(cls, "battleship")
            || contains_ascii_ci(cls, "marauder")
            || contains_ascii_ci(cls, "battlecruiser")
            || contains_ascii_ci(cls, "command ship")
            || contains_ascii_ci(cls, "cruiser")
            || contains_ascii_ci(cls, "destroyer")
            || contains_ascii_ci(cls, "assault frigate")
            || contains_ascii_ci(cls, "frigate")
        {
            fb.mainline_dps = fb.mainline_dps.saturating_add(qty);
            if top_mainline.is_none_or(|(_, q)| qty > q) {
                top_mainline = Some((canon, qty));
            }
            "Mainline DPS"
        } else {
            fb.support_other = fb.support_other.saturating_add(qty);
            "Support / Other"
        };

        let bucket_entry = fb
            .role_hulls
            .entry(bucket.to_string())
            .or_default()
            .entry(canon.to_string())
            .or_insert(0);
        *bucket_entry = bucket_entry.saturating_add(qty);
    }

    fb.dominant_tank = if shield_weight > armor_weight && shield_weight > 0 {
        "Shield".to_string()
    } else if armor_weight > shield_weight && armor_weight > 0 {
        "Armor".to_string()
    } else if shield_weight > 0 {
        "Mixed Shield/Armor".to_string()
    } else {
        String::new()
    };

    if let Some((hull, qty)) = top_mainline
        && (qty >= 2 || total_ships <= 3)
    {
        fb.detected_doctrine = format!(
            "{} Core{}",
            hull,
            if fb.dominant_tank.is_empty() {
                String::new()
            } else {
                format!(" ({})", fb.dominant_tank)
            }
        );
    }

    fb
}

pub fn evaluate_matchup(friendly_text: &str, hostile_text: &str) -> MatchupAssessment {
    let friendly = classify_fleet(friendly_text);
    let hostile = classify_fleet(hostile_text);
    let mut notes = Vec::new();
    let mut primary_order = Vec::new();

    let f_dps_pool = friendly
        .mainline_dps
        .saturating_add(friendly.strategic_cruisers);
    let h_dps_pool = hostile
        .mainline_dps
        .saturating_add(hostile.strategic_cruisers);
    let logi_to_dps_summary = format!(
        "Logi-to-DPS (incl. T3C): Friendly {}:{} vs Hostile {}:{}",
        friendly.logistics, f_dps_pool, hostile.logistics, h_dps_pool
    );
    let recon_threat_level = match hostile.recons_ewar {
        0 => "None",
        1 => "Low",
        2..=3 => "Medium",
        _ => "High",
    }
    .to_string();

    if friendly.total_ships == 0 && hostile.total_ships == 0 {
        return MatchupAssessment {
            friendly,
            hostile,
            verdict: "Paste friendly and/or hostile fleet compositions to evaluate.".to_string(),
            recon_threat_level,
            logi_to_dps_summary,
            primary_order,
            tactical_notes: notes,
        };
    }

    // Sequential primary calling order (no numbering gaps!)
    let mut step = 1usize;
    if hostile.recons_ewar > 0 {
        let hulls = top_hulls_list(hostile.role_hulls.get("T2 Recons / EWAR"), 3);
        primary_order.push(format!(
            "{}. EWAR / Recons ({}: {}) — neutralize damps/jams/cyno",
            step, hostile.recons_ewar, hulls
        ));
        step += 1;
    }
    if hostile.logistics > 0 {
        let hulls = top_hulls_list(hostile.role_hulls.get("Logistics"), 3);
        primary_order.push(format!(
            "{}. Logistics ({}: {}) — break hostile rep chain",
            step, hostile.logistics, hulls
        ));
        step += 1;
    }
    if hostile.tackle_dictors > 0 {
        let hulls = top_hulls_list(hostile.role_hulls.get("Interdictors / Tackle"), 3);
        primary_order.push(format!(
            "{}. Interdictors / Tackle ({}: {}) — clear bubbles & scram",
            step, hostile.tackle_dictors, hulls
        ));
        step += 1;
    }
    if h_dps_pool > 0 {
        primary_order.push(format!(
            "{}. Mainline DPS ({}) — focus lowest-buffer hulls first",
            step, h_dps_pool
        ));
    }

    // Tank counter advice
    if hostile.dominant_tank == "Shield" {
        notes.push(
            "Hostile Tank: Predominantly SHIELD — prioritize EM / Thermal damage profiles."
                .to_string(),
        );
    } else if hostile.dominant_tank == "Armor" {
        notes.push(
            "Hostile Tank: Predominantly ARMOR — prioritize Explosive / Kinetic damage profiles."
                .to_string(),
        );
    }

    notes.push(format!(
        "{} · Recon Threat: {}",
        logi_to_dps_summary, recon_threat_level
    ));

    // Numbers comparison
    if hostile.total_ships > 0 {
        if friendly.total_ships == 0 {
            notes.push(format!(
                "No friendly fleet entered — {} hostile hull(s) spotted.",
                hostile.total_ships
            ));
        } else {
            let ratio = friendly.total_ships as f64 / hostile.total_ships as f64;
            if ratio >= 1.35 {
                notes.push(format!(
                    "Numbers Advantage: Friendly outnumbers hostile {:.2}:1 ({} vs {}).",
                    ratio, friendly.total_ships, hostile.total_ships
                ));
            } else if ratio <= 0.70 {
                let hostile_ratio = hostile.total_ships as f64 / friendly.total_ships as f64;
                notes.push(format!(
                    "Outnumbered: Hostile outnumbers friendly {:.2}:1 ({} vs {}). Avoid brawling on zero.",
                    hostile_ratio, hostile.total_ships, friendly.total_ships
                ));
            } else {
                notes.push(format!(
                    "Even Numbers: {} friendly vs {} hostile — execution and logi positioning decide.",
                    friendly.total_ships, hostile.total_ships
                ));
            }
        }
    }

    // Named hull callouts
    if hostile.tackle_dictors > 0 {
        let hulls = top_hulls_list(hostile.role_hulls.get("Interdictors / Tackle"), 3);
        notes.push(format!("Interdiction / Tackle Threat: {}", hulls));
    }
    if hostile.recons_ewar > 0 {
        let hulls = top_hulls_list(hostile.role_hulls.get("T2 Recons / EWAR"), 3);
        notes.push(format!("T2 Recon / EWAR Threat: {}", hulls));
    }
    if hostile.logistics > 0 {
        let hulls = top_hulls_list(hostile.role_hulls.get("Logistics"), 3);
        notes.push(format!("Hostile Logistics Backbone: {}", hulls));
    }
    if hostile.capitals > friendly.capitals {
        notes.push(format!(
            "CAPITAL WARNING: {} hostile capital(s) detected vs {} friendly. Maintain transversal & watch cyno.",
            hostile.capitals, friendly.capitals
        ));
    }

    // Weighted combat power score including tackle, covert ops, and support
    let score = |fb: &FleetBreakdown| -> f64 {
        fb.mainline_dps as f64 * 1.0
            + fb.strategic_cruisers as f64 * 1.4
            + fb.logistics as f64 * 1.6
            + fb.recons_ewar as f64 * 1.2
            + fb.tackle_dictors as f64 * 0.6
            + fb.covert_ops as f64 * 0.5
            + fb.support_other as f64 * 0.3
            + fb.capitals as f64 * 6.0
    };
    let f_score = score(&friendly);
    let h_score = score(&hostile);

    let verdict = if hostile.total_ships == 0 {
        format!(
            "Friendly fleet analyzed ({} hulls ready).",
            friendly.total_ships
        )
    } else if friendly.total_ships == 0 {
        format!(
            "Hostile fleet analyzed ({} hulls spotted).",
            hostile.total_ships
        )
    } else if f_score >= h_score * 1.25 {
        "FAVORABLE ENGAGEMENT — Friendly fleet holds combat power advantage.".to_string()
    } else if h_score >= f_score * 1.25 {
        "UNFAVORABLE / HIGH RISK — Hostile force has superior combat power. Consider kiting or disengaging.".to_string()
    } else {
        "CONTESTED / EVEN MATCHUP — Focus primary discipline and protect logistics.".to_string()
    };

    MatchupAssessment {
        friendly,
        hostile,
        verdict,
        recon_threat_level,
        logi_to_dps_summary,
        primary_order,
        tactical_notes: notes,
    }
}
