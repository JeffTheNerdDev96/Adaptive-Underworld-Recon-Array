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

/// Maximum input byte length accepted by [`classify_fleet`] to bound parse cost.
const MAX_FLEET_COMP_INPUT_BYTES: usize = 2 * 1024 * 1024;

/// Ship-class keywords identifying non-FAX capital hulls.
const CAPITAL_CLASS_KEYWORDS: &[&str] = &["titan", "supercarrier", "dreadnought", "carrier"];

/// Ship-role keywords identifying logistics hulls.
const LOGISTICS_ROLE_KEYWORDS: &[&str] = &["logistics", "remote repair", "remote rep"];

/// Ship-class keywords identifying tackle and interdiction hulls.
const TACKLE_CLASS_KEYWORDS: &[&str] = &["interdictor", "heavy interdiction", "interceptor"];

/// Ship-class keywords identifying T2 recon and EWAR hulls.
const RECON_CLASS_KEYWORDS: &[&str] = &["recon", "electronic attack"];

/// Ship-class keywords identifying covert ops and stealth bomber hulls.
const COVERT_CLASS_KEYWORDS: &[&str] = &["covert", "stealth bomber", "blockade runner"];

/// Ship-class keywords identifying mainline combat DPS hulls.
const MAINLINE_DPS_CLASS_KEYWORDS: &[&str] = &[
    "battleship",
    "marauder",
    "battlecruiser",
    "command ship",
    "cruiser",
    "destroyer",
    "assault frigate",
    "frigate",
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

/// Aggregated role counts, hull breakdown, doctrine, and tank profile for one fleet.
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

/// Side-by-side friendly vs. hostile fleet evaluation, primary order, and tactical notes.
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

/// Lazily compiled regexes used by the fleet composition parser.
struct CompRegexes {
    chat_prefix: Regex,
}

/// Return the lazily initialized [`CompRegexes`] singleton.
fn comp_re() -> &'static CompRegexes {
    static RE: OnceLock<CompRegexes> = OnceLock::new();
    RE.get_or_init(|| CompRegexes {
        chat_prefix: Regex::new(r"^\[\s*[\d.\s:]+\s*\]\s*[^>]+>\s*").expect("valid static regex"),
    })
}

/// Case-insensitive ASCII suffix check.
#[inline]
fn ends_with_ascii_ci(s: &str, suffix: &str) -> bool {
    let sb = s.as_bytes();
    let pb = suffix.as_bytes();
    sb.len() >= pb.len() && sb[sb.len() - pb.len()..].eq_ignore_ascii_case(pb)
}

/// Return `true` if a table cell looks like a distance or volume value rather than a hull name.
#[inline]
fn is_distance_cell(cell: &str) -> bool {
    let t = cell.trim();
    t == "-"
        || ends_with_ascii_ci(t, "km")
        || ends_with_ascii_ci(t, " m")
        || ends_with_ascii_ci(t, "m3")
        || ends_with_ascii_ci(t, "au")
}

/// Return `true` if a table cell represents a capsule or wreck.
#[inline]
fn is_wreck_or_capsule(cell: &str) -> bool {
    let t = cell.trim();
    t.eq_ignore_ascii_case("capsule") || contains_ascii_ci(t, "wreck")
}

/// Return `true` if `cell` is a candidate ship name (non-empty, non-distance, non-wreck, non-numeric).
#[inline]
fn is_candidate_ship_cell(cell: &str) -> bool {
    !cell.is_empty()
        && !is_distance_cell(cell)
        && !is_wreck_or_capsule(cell)
        && !cell.bytes().all(|b| b.is_ascii_digit())
}

/// Increment or insert a ship count entry in `counts`.
#[inline]
fn add_ship_count(
    counts: &mut FxHashMap<&'static str, (usize, &'static ShipInfo)>,
    canon: &'static str,
    info: &'static ShipInfo,
    qty: usize,
) {
    if let Some((cnt, _)) = counts.get_mut(canon) {
        *cnt = cnt.saturating_add(qty);
    } else {
        counts.insert(canon, (qty, info));
    }
}

/// Split `segment` on whitespace and trim non-alphanumeric punctuation (except `-` and `+`).
fn tokenize_segment<'a>(segment: &'a str, tokens: &mut Vec<&'a str>) {
    tokens.clear();
    for raw in segment.split_whitespace() {
        let tok = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '+');
        if !tok.is_empty() {
            tokens.push(tok);
        }
    }
}

/// Look up a multi-token ship phrase using a stack buffer when it fits, falling back to `String`.
fn lookup_token_slice(
    slice: &[&str],
    stack_buf: &mut [u8; 128],
) -> Option<(&'static str, &'static ShipInfo)> {
    let ships = ships_data();
    if slice.len() == 1 {
        return ships.lookup_ship(slice[0]);
    }
    let total_len: usize = slice.iter().map(|s| s.len()).sum::<usize>() + (slice.len() - 1);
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
}

/// Try matching the longest 4→1 token n-gram starting at `start` against the ship database.
fn match_longest_ship_ngram(
    tokens: &[&str],
    start: usize,
    stack_buf: &mut [u8; 128],
) -> Option<(usize, &'static str, &'static ShipInfo)> {
    let max_n = 4.min(tokens.len().saturating_sub(start));
    for n in (1..=max_n).rev() {
        if let Some((canon, info)) = lookup_token_slice(&tokens[start..start + n], stack_buf) {
            return Some((n, canon, info));
        }
    }
    None
}

/// Greedy left-to-right longest-hull scanner for free-text lines (`8 Muninn`,
/// `4 Cerberus, 4 Scimitar`, `[ 19:15:23 ] Scout > +3 Muninn Cerberus holding gate`).
fn consume_ships<'a>(
    segment: &'a str,
    tokens: &mut Vec<&'a str>,
    counts: &mut FxHashMap<&'static str, (usize, &'static ShipInfo)>,
) -> usize {
    tokenize_segment(segment, tokens);
    let mut stack_buf = [0u8; 128];
    let mut matched_total = 0usize;
    let mut i = 0usize;
    let mut pending_qty: Option<usize> = None;

    while i < tokens.len() {
        if let Some(q) = parse_qty_token(tokens[i]) {
            pending_qty = Some(q);
            i += 1;
            continue;
        }
        if let Some((n, canon, info)) = match_longest_ship_ngram(tokens, i, &mut stack_buf) {
            let mut qty = pending_qty.take().unwrap_or(1);
            if i + n < tokens.len()
                && let Some(tq) = parse_trailing_x_token(tokens[i + n])
            {
                qty = tq;
                i += 1;
            }
            add_ship_count(counts, canon, info, qty);
            matched_total = matched_total.saturating_add(qty);
            i += n;
        } else {
            pending_qty = None;
            i += 1;
        }
    }
    matched_total
}

/// Parse a leading quantity token (`+3`, `8`, `5x`, `x5`, `5*`).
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

/// Parse a trailing multiplier token (`x5`, `X5`, `*5`) immediately following a ship name.
fn parse_trailing_x_token(tok: &str) -> Option<usize> {
    let t = tok.trim();
    let rest = t
        .strip_prefix('x')
        .or_else(|| t.strip_prefix('X'))
        .or_else(|| t.strip_prefix('*'))?;
    let n = rest.parse::<usize>().ok()?;
    (1..=500).contains(&n).then_some(n)
}

/// Match a tab-delimited row (`type_id \t name \t ship_type \t distance` or 2-col `name \t ship_type`).
/// When Col 2 exists, lookup is locked authoritatively to Col 2 so pilot-editable Col 1 never
/// matches when Col 2 is a Wreck, Capsule, or non-ship object.
fn match_tab_row(cols: &[&str]) -> Option<(&'static str, &'static ShipInfo)> {
    let ships = ships_data();
    if let Some(&c2) = cols.get(2) {
        return is_candidate_ship_cell(c2)
            .then(|| ships.lookup_ship(c2))
            .flatten();
    }

    // 2-column tab row: check Col 1 first; if Col 1 is Wreck/Capsule do not fall back to Col 0.
    let c1 = cols.get(1).copied().unwrap_or("");
    if is_wreck_or_capsule(c1) {
        return None;
    }
    if is_candidate_ship_cell(c1)
        && let Some(hit) = ships.lookup_ship(c1)
    {
        return Some(hit);
    }
    let c0 = cols.first().copied().unwrap_or("");
    is_candidate_ship_cell(c0)
        .then(|| ships.lookup_ship(c0))
        .flatten()
}

/// Strip an EVE chat timestamp/speaker prefix (`[ 19:15:23 ] Scout > `) if present.
fn strip_chat_prefix(line: &str) -> &str {
    if line.starts_with('[')
        && let Some(m) = comp_re().chat_prefix.find(line)
    {
        return &line[m.end()..];
    }
    line
}

/// Parse a free-text line split by `,`, `;`, or `|`, returning total matched ship count.
fn process_freetext_line<'a>(
    trimmed: &'a str,
    tokens: &mut Vec<&'a str>,
    counts: &mut FxHashMap<&'static str, (usize, &'static ShipInfo)>,
) -> usize {
    let stripped = strip_chat_prefix(trimmed);
    let mut line_hits = 0usize;
    for seg in stripped.split([',', ';', '|']) {
        let s = seg.trim();
        if !s.is_empty() {
            line_hits = line_hits.saturating_add(consume_ships(s, tokens, counts));
        }
    }
    line_hits
}

/// Columnar Overview / Fleet Window / D-Scan / Free-Text ship counter.
/// Returns `(ship_counts, unmatched_lines)`.
fn extract_fleet_ship_counts(
    raw_text: &str,
) -> (FxHashMap<&'static str, (usize, &'static ShipInfo)>, usize) {
    let raw_text = cap_utf8(raw_text, MAX_FLEET_COMP_INPUT_BYTES);
    let mut counts: FxHashMap<&'static str, (usize, &'static ShipInfo)> = FxHashMap::default();
    let mut unmatched_lines = 0usize;
    let mut cols: Vec<&str> = Vec::with_capacity(8);
    let mut tokens: Vec<&str> = Vec::with_capacity(16);

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.contains('\t') {
            cols.clear();
            cols.extend(trimmed.split('\t').map(str::trim));
            if cols.len() >= 2 {
                if let Some((canon, info)) = match_tab_row(&cols) {
                    add_ship_count(&mut counts, canon, info, 1);
                } else {
                    unmatched_lines = unmatched_lines.saturating_add(1);
                }
                continue;
            }
        }

        if process_freetext_line(trimmed, &mut tokens, &mut counts) == 0 {
            unmatched_lines = unmatched_lines.saturating_add(1);
        }
    }

    (counts, unmatched_lines)
}

/// Pre-formatted role comparison row for UI table rendering.
#[derive(Debug, Clone)]
pub struct PreformattedRoleRow {
    pub role: &'static str,
    pub friendly_count: usize,
    pub hostile_count: usize,
    pub friendly_cell: String,
    pub hostile_cell: String,
    pub delta: isize,
}

/// Canonical display ordering of the 8 fleet role buckets.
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

/// Format the top `limit` hulls in a role bucket as `"Nx Hull, My Hull"`.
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

/// Internal role classification bucket assigned to each ship hull.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FleetRole {
    ForceAuxiliary,
    Capital,
    Logistics,
    TackleDictor,
    StrategicCruiser,
    ReconEwar,
    CovertOps,
    MainlineDps,
    SupportOther,
}

/// Determine the [`FleetRole`] for a ship based on its class, role, and threat metadata.
fn determine_ship_role(info: &ShipInfo) -> FleetRole {
    let cls = info.ship_class.as_str();
    let role = info.role.as_str();
    let threat = info.threat.as_str();

    if contains_ascii_ci(cls, "force auxiliary") {
        FleetRole::ForceAuxiliary
    } else if contains_any_ascii_ci(cls, CAPITAL_CLASS_KEYWORDS) {
        FleetRole::Capital
    } else if contains_ascii_ci(cls, "logistics")
        || contains_ascii_ci(threat, "logi")
        || contains_any_ascii_ci(role, LOGISTICS_ROLE_KEYWORDS)
    {
        FleetRole::Logistics
    } else if contains_any_ascii_ci(cls, TACKLE_CLASS_KEYWORDS)
        || contains_ascii_ci(threat, "bubble")
    {
        FleetRole::TackleDictor
    } else if contains_ascii_ci(cls, "strategic cruiser") {
        FleetRole::StrategicCruiser
    } else if contains_any_ascii_ci(cls, RECON_CLASS_KEYWORDS)
        || contains_ascii_ci(threat, "ecm")
        || contains_ascii_ci(role, "ewar")
    {
        FleetRole::ReconEwar
    } else if contains_any_ascii_ci(cls, COVERT_CLASS_KEYWORDS)
        || contains_ascii_ci(threat, "covert")
    {
        FleetRole::CovertOps
    } else if contains_any_ascii_ci(cls, MAINLINE_DPS_CLASS_KEYWORDS) {
        FleetRole::MainlineDps
    } else {
        FleetRole::SupportOther
    }
}

/// Add `qty` of `canon` into `fb.role_hulls[bucket]`.
fn record_role_hull(fb: &mut FleetBreakdown, bucket: &str, canon: &str, qty: usize) {
    let entry = fb
        .role_hulls
        .entry(bucket.to_string())
        .or_default()
        .entry(canon.to_string())
        .or_insert(0);
    *entry = entry.saturating_add(qty);
}

/// Apply one hull's role counts and optional mainline-core tracking to `fb`.
fn apply_ship_role(
    fb: &mut FleetBreakdown,
    canon: &'static str,
    qty: usize,
    info: &ShipInfo,
    top_mainline: &mut Option<(&'static str, usize)>,
) {
    let bucket = match determine_ship_role(info) {
        // Force Auxiliary counts in BOTH Capitals and Logistics (capital logi backbone)
        FleetRole::ForceAuxiliary => {
            fb.capitals = fb.capitals.saturating_add(qty);
            fb.logistics = fb.logistics.saturating_add(qty);
            record_role_hull(fb, "Logistics", canon, qty);
            "Capitals / Supers"
        }
        FleetRole::Capital => {
            fb.capitals = fb.capitals.saturating_add(qty);
            "Capitals / Supers"
        }
        FleetRole::Logistics => {
            fb.logistics = fb.logistics.saturating_add(qty);
            "Logistics"
        }
        FleetRole::TackleDictor => {
            fb.tackle_dictors = fb.tackle_dictors.saturating_add(qty);
            "Interdictors / Tackle"
        }
        FleetRole::StrategicCruiser => {
            fb.strategic_cruisers = fb.strategic_cruisers.saturating_add(qty);
            if top_mainline.is_none_or(|(_, q)| qty > q) {
                *top_mainline = Some((canon, qty));
            }
            "Strategic Cruisers (T3C)"
        }
        FleetRole::ReconEwar => {
            fb.recons_ewar = fb.recons_ewar.saturating_add(qty);
            "T2 Recons / EWAR"
        }
        FleetRole::CovertOps => {
            fb.covert_ops = fb.covert_ops.saturating_add(qty);
            "Covert Ops / Bombers"
        }
        FleetRole::MainlineDps => {
            fb.mainline_dps = fb.mainline_dps.saturating_add(qty);
            if top_mainline.is_none_or(|(_, q)| qty > q) {
                *top_mainline = Some((canon, qty));
            }
            "Mainline DPS"
        }
        FleetRole::SupportOther => {
            fb.support_other = fb.support_other.saturating_add(qty);
            "Support / Other"
        }
    };
    record_role_hull(fb, bucket, canon, qty);
}

/// Resolve the fleet's dominant tank label from accumulated shield and armor hull weights.
fn resolve_dominant_tank(shield_weight: usize, armor_weight: usize) -> String {
    if shield_weight > armor_weight && shield_weight > 0 {
        "Shield".to_string()
    } else if armor_weight > shield_weight && armor_weight > 0 {
        "Armor".to_string()
    } else if shield_weight > 0 {
        "Mixed Shield/Armor".to_string()
    } else {
        String::new()
    }
}

/// Format the detected doctrine string from the top mainline hull and dominant tank.
fn format_detected_doctrine(
    top_mainline: Option<(&'static str, usize)>,
    total_ships: usize,
    dominant_tank: &str,
) -> String {
    let Some((hull, qty)) = top_mainline else {
        return String::new();
    };
    if qty < 2 && total_ships > 3 {
        return String::new();
    }
    if dominant_tank.is_empty() {
        format!("{} Core", hull)
    } else {
        format!("{} Core ({})", hull, dominant_tank)
    }
}

/// Parse raw fleet text (Overview, Fleet Window, D-Scan, or free-text) into a [`FleetBreakdown`].
pub fn classify_fleet(raw_text: &str) -> FleetBreakdown {
    let (ship_counts, unmatched_lines) = extract_fleet_ship_counts(raw_text);
    let total_ships = ship_counts
        .values()
        .fold(0usize, |acc, &(qty, _)| acc.saturating_add(qty));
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
        let tank = info.tank.as_str();
        if contains_ascii_ci(tank, "shield") {
            shield_weight = shield_weight.saturating_add(qty);
        } else if contains_ascii_ci(tank, "armor") {
            armor_weight = armor_weight.saturating_add(qty);
        }
        apply_ship_role(&mut fb, canon, qty, info, &mut top_mainline);
    }

    fb.dominant_tank = resolve_dominant_tank(shield_weight, armor_weight);
    fb.detected_doctrine = format_detected_doctrine(top_mainline, total_ships, &fb.dominant_tank);
    fb
}

/// Map hostile recon/EWAR ship count to a qualitative threat level string.
fn classify_recon_threat(recons_ewar: usize) -> String {
    match recons_ewar {
        0 => "None",
        1 => "Low",
        2..=3 => "Medium",
        _ => "High",
    }
    .to_string()
}

/// Build the sequential primary-calling priority list with no numbering gaps.
fn build_primary_order(hostile: &FleetBreakdown, h_dps_pool: usize) -> Vec<String> {
    let mut primary_order = Vec::new();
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

    primary_order
}

/// Append tank counter advice, logi/recon summary, and numbers comparison notes.
fn append_tank_and_numbers_notes(
    friendly: &FleetBreakdown,
    hostile: &FleetBreakdown,
    logi_to_dps_summary: &str,
    recon_threat_level: &str,
    notes: &mut Vec<String>,
) {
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

    if hostile.total_ships == 0 {
        return;
    }
    if friendly.total_ships == 0 {
        notes.push(format!(
            "No friendly fleet entered — {} hostile hull(s) spotted.",
            hostile.total_ships
        ));
        return;
    }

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

/// Append named hostile hull callouts for tackle, recon/EWAR, logistics, and capital superiority.
fn append_hostile_threat_callouts(
    friendly: &FleetBreakdown,
    hostile: &FleetBreakdown,
    notes: &mut Vec<String>,
) {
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
}

/// Compute a weighted combat power score for a fleet breakdown.
fn fleet_combat_score(fb: &FleetBreakdown) -> f64 {
    fb.mainline_dps as f64 * 1.0
        + fb.strategic_cruisers as f64 * 1.4
        + fb.logistics as f64 * 1.6
        + fb.recons_ewar as f64 * 1.2
        + fb.tackle_dictors as f64 * 0.6
        + fb.covert_ops as f64 * 0.5
        + fb.support_other as f64 * 0.3
        + fb.capitals as f64 * 6.0
}

/// Determine the overall engagement verdict string from friendly and hostile breakdowns.
fn compute_matchup_verdict(friendly: &FleetBreakdown, hostile: &FleetBreakdown) -> String {
    if hostile.total_ships == 0 {
        return format!(
            "Friendly fleet analyzed ({} hulls ready).",
            friendly.total_ships
        );
    }
    if friendly.total_ships == 0 {
        return format!(
            "Hostile fleet analyzed ({} hulls spotted).",
            hostile.total_ships
        );
    }

    let f_score = fleet_combat_score(friendly);
    let h_score = fleet_combat_score(hostile);
    if f_score >= h_score * 1.25 {
        "FAVORABLE ENGAGEMENT — Friendly fleet holds combat power advantage.".to_string()
    } else if h_score >= f_score * 1.25 {
        "UNFAVORABLE / HIGH RISK — Hostile force has superior combat power. Consider kiting or disengaging.".to_string()
    } else {
        "CONTESTED / EVEN MATCHUP — Focus primary discipline and protect logistics.".to_string()
    }
}

/// Evaluate a friendly vs. hostile fleet composition matchup and produce tactical recommendations.
pub fn evaluate_matchup(friendly_text: &str, hostile_text: &str) -> MatchupAssessment {
    let friendly = classify_fleet(friendly_text);
    let hostile = classify_fleet(hostile_text);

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
    let recon_threat_level = classify_recon_threat(hostile.recons_ewar);

    if friendly.total_ships == 0 && hostile.total_ships == 0 {
        return MatchupAssessment {
            friendly,
            hostile,
            verdict: "Paste friendly and/or hostile fleet compositions to evaluate.".to_string(),
            recon_threat_level,
            logi_to_dps_summary,
            primary_order: Vec::new(),
            tactical_notes: Vec::new(),
        };
    }

    let primary_order = build_primary_order(&hostile, h_dps_pool);
    let mut notes = Vec::new();
    append_tank_and_numbers_notes(
        &friendly,
        &hostile,
        &logi_to_dps_summary,
        &recon_threat_level,
        &mut notes,
    );
    append_hostile_threat_callouts(&friendly, &hostile, &mut notes);
    let verdict = compute_matchup_verdict(&friendly, &hostile);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_fleet_parses_freetext_and_chat_intel() {
        let input = "\
            [ 19:15:23 ] Scout > +4 Muninn, 2x Scimitar, Sabre x2\n\
            1 Huginn\n\
            nonsense unmatched line\n\
        ";
        let fb = classify_fleet(input);
        assert_eq!(fb.total_ships, 9);
        assert_eq!(fb.unmatched_lines, 1);
        assert_eq!(fb.mainline_dps, 4);
        assert_eq!(fb.logistics, 2);
        assert_eq!(fb.tackle_dictors, 2);
        assert_eq!(fb.recons_ewar, 1);
        assert_eq!(fb.by_hull.get("Muninn"), Some(&4));
        assert_eq!(fb.by_hull.get("Scimitar"), Some(&2));
        assert_eq!(fb.by_hull.get("Sabre"), Some(&2));
        assert_eq!(fb.by_hull.get("Huginn"), Some(&1));
        assert!(fb.detected_doctrine.starts_with("Muninn Core"));
    }

    #[test]
    fn classify_fleet_tab_rows_ignore_wrecks_capsules_and_pilot_names() {
        let input = "\
            12015\tTitan Bait\tMuninn\t25 km\n\
            12015\tMuninn\tMuninn Wreck\t10 km\n\
            670\tMuninn\tCapsule\t5 km\n\
            22456\tScout\tSabre\t14 km\n\
        ";
        let fb = classify_fleet(input);
        assert_eq!(fb.total_ships, 2);
        assert_eq!(fb.unmatched_lines, 2);
        assert_eq!(fb.capitals, 0);
        assert_eq!(fb.mainline_dps, 1);
        assert_eq!(fb.tackle_dictors, 1);
    }

    #[test]
    fn classify_fleet_counts_fax_in_capitals_and_logistics() {
        let fb = classify_fleet("1 Apostle\n5 Nightmare");
        assert_eq!(fb.total_ships, 6);
        assert_eq!(fb.capitals, 1);
        assert_eq!(fb.logistics, 1);
        assert_eq!(fb.mainline_dps, 5);
        assert_eq!(
            fb.role_hulls
                .get("Logistics")
                .and_then(|m| m.get("Apostle")),
            Some(&1)
        );
        assert_eq!(
            fb.role_hulls
                .get("Capitals / Supers")
                .and_then(|m| m.get("Apostle")),
            Some(&1)
        );
    }

    #[test]
    fn evaluate_matchup_empty_and_single_side_verdicts() {
        let empty = evaluate_matchup("", "");
        assert_eq!(empty.friendly.total_ships, 0);
        assert_eq!(empty.hostile.total_ships, 0);
        assert!(empty.verdict.contains("Paste friendly"));
        assert_eq!(empty.recon_threat_level, "None");
        assert!(empty.primary_order.is_empty());

        let friendly_only = evaluate_matchup("5 Muninn", "");
        assert!(friendly_only.verdict.contains("Friendly fleet analyzed"));

        let hostile_only = evaluate_matchup("", "5 Muninn");
        assert!(hostile_only.verdict.contains("Hostile fleet analyzed"));
    }

    #[test]
    fn evaluate_matchup_primary_order_verdict_and_callouts() {
        let friendly = "10 Muninn, 4 Scimitar, 2 Sabre";
        let hostile = "4 Cerberus, 1 Basilisk, 2 Huginn, 1 Sabre";
        let m = evaluate_matchup(friendly, hostile);

        assert!(m.verdict.starts_with("FAVORABLE ENGAGEMENT"));
        assert_eq!(m.recon_threat_level, "Medium");
        assert_eq!(m.primary_order.len(), 4);
        assert!(m.primary_order[0].starts_with("1. EWAR / Recons"));
        assert!(m.primary_order[1].starts_with("2. Logistics"));
        assert!(m.primary_order[2].starts_with("3. Interdictors / Tackle"));
        assert!(m.primary_order[3].starts_with("4. Mainline DPS"));
        assert!(
            m.tactical_notes
                .iter()
                .any(|n| n.contains("Numbers Advantage"))
        );
        assert!(
            m.tactical_notes
                .iter()
                .any(|n| n.contains("T2 Recon / EWAR Threat"))
        );

        let rows = preformat_matchup_role_rows(&m);
        assert_eq!(rows.len(), FLEET_ROLE_ORDER.len());
    }

    #[test]
    fn format_role_cell_shows_overflow_beyond_three_hulls() {
        let mut hulls = BTreeMap::new();
        hulls.insert("Muninn".to_string(), 5);
        hulls.insert("Cerberus".to_string(), 4);
        hulls.insert("Eagle".to_string(), 3);
        hulls.insert("Caracal".to_string(), 2);
        let formatted = format_role_cell(14, Some(&hulls));
        assert_eq!(formatted, "14 (5x Muninn, 4x Cerberus, 3x Eagle, +1 more)");
        assert_eq!(format_role_cell(0, Some(&hulls)), "0");
    }
}
