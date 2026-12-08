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

use crate::core::eve_data::eve_data;
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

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
    col_split: Regex,
    seg_split: Regex,
    chat_prefix: Regex,
}

fn comp_re() -> &'static CompRegexes {
    static RE: OnceLock<CompRegexes> = OnceLock::new();
    RE.get_or_init(|| CompRegexes {
        col_split: Regex::new(r"\t+|\s{2,}").expect("valid static regex"),
        seg_split: Regex::new(r"[,;|]+").expect("valid static regex"),
        chat_prefix: Regex::new(r"^\[\s*[\d.\s:]+\s*\]\s*[^>]+>\s*").expect("valid static regex"),
    })
}

fn is_distance_cell(cell: &str) -> bool {
    let low = cell.trim().to_ascii_lowercase();
    low == "-"
        || low.ends_with(" km")
        || low.ends_with("km")
        || low.ends_with(" m")
        || low.ends_with("m3")
        || low.ends_with(" au")
        || low.ends_with("au")
}

/// Greedy left-to-right longest-hull scanner for free-text lines (`8 Muninn`,
/// `4 Cerberus, 4 Scimitar`, `[ 19:15:23 ] Scout > +3 Muninn Cerberus holding gate`).
fn consume_ships(segment: &str, counts: &mut HashMap<String, usize>) -> usize {
    let data = eve_data();
    let tokens: Vec<String> = segment
        .split_whitespace()
        .map(|t| {
            t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '+')
                .to_string()
        })
        .filter(|t| !t.is_empty())
        .collect();

    let mut matched_total = 0usize;
    let mut i = 0usize;
    let mut pending_qty: Option<usize> = None;

    while i < tokens.len() {
        let tok = &tokens[i];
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
            let phrase = tokens[i..i + n].join(" ");
            if let Some((canon, _)) = data.lookup_ship(&phrase) {
                let mut qty = pending_qty.take().unwrap_or(1);
                // Check trailing `xN` token immediately after ship name
                if i + n < tokens.len()
                    && let Some(tq) = parse_trailing_x_token(&tokens[i + n])
                {
                    qty = tq;
                    i += 1;
                }
                *counts.entry(canon.to_string()).or_insert(0) += qty;
                matched_total += qty;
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
    if t.chars().all(|c| c.is_ascii_digit()) {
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

/// Columnar Overview / Fleet Window / D-Scan / Free-Text ship counter.
/// Returns `(ship_counts, unmatched_lines)`.
fn extract_fleet_ship_counts(raw_text: &str) -> (HashMap<String, usize>, usize) {
    let data = eve_data();
    let rx = comp_re();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut unmatched_lines = 0usize;

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        // 1. Tab or multi-space columnar rows (EVE Overview / Fleet Window / D-Scan)
        let cols: Vec<&str> = rx.col_split.split(trimmed).map(|s| s.trim()).collect();
        if cols.len() >= 2 && trimmed.contains('\t') {
            let mut matched = None;
            if let Some(c2) = cols.get(2)
                && !is_distance_cell(c2)
                && let Some((canon, _)) = data.lookup_ship(c2)
            {
                matched = Some(canon);
            }
            if matched.is_none() {
                for col in cols.iter().rev() {
                    if col.is_empty()
                        || is_distance_cell(col)
                        || col.chars().all(|c| c.is_ascii_digit())
                    {
                        continue;
                    }
                    if let Some((canon, _)) = data.lookup_ship(col) {
                        matched = Some(canon);
                        break;
                    }
                }
            }
            if let Some(canon) = matched {
                *counts.entry(canon.to_string()).or_insert(0) += 1;
            } else {
                unmatched_lines += 1;
            }
            continue;
        }

        // 2. Free-text / comma-separated / chat intel lines
        let stripped = rx.chat_prefix.replace(trimmed, "");
        let mut line_hits = 0usize;
        for seg in rx.seg_split.split(&stripped) {
            line_hits += consume_ships(seg.trim(), &mut counts);
        }
        if line_hits == 0 {
            unmatched_lines += 1;
        }
    }

    (counts, unmatched_lines)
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
    let summary: Vec<String> = items
        .into_iter()
        .take(3)
        .map(|(name, qty)| format!("{}x {}", qty, name))
        .collect();
    if overflow > 0 {
        format!("{} ({}, +{} more)", total, summary.join(", "), overflow)
    } else {
        format!("{} ({})", total, summary.join(", "))
    }
}

fn top_hulls_list(hulls: Option<&BTreeMap<String, usize>>, limit: usize) -> String {
    let Some(map) = hulls else {
        return String::new();
    };
    let mut items: Vec<(&String, &usize)> = map.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    items
        .into_iter()
        .take(limit)
        .map(|(n, q)| format!("{}x {}", q, n))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn classify_fleet(raw_text: &str) -> FleetBreakdown {
    let (ship_counts, unmatched_lines) = extract_fleet_ship_counts(raw_text);
    let data = eve_data();
    let total_ships: usize = ship_counts.values().sum();
    let mut fb = FleetBreakdown {
        total_ships,
        unmatched_lines,
        ..Default::default()
    };

    let mut shield_weight = 0usize;
    let mut armor_weight = 0usize;
    let mut top_mainline: Option<(String, usize)> = None;

    for (ship_name, qty) in ship_counts {
        fb.by_hull.insert(ship_name.clone(), qty);
        let Some((_, info)) = data.lookup_ship(&ship_name) else {
            fb.support_other += qty;
            *fb.role_hulls
                .entry("Support / Other".into())
                .or_default()
                .entry(ship_name)
                .or_insert(0) += qty;
            continue;
        };
        let cls = info.ship_class.to_lowercase();
        let role = info.role.to_lowercase();
        let threat = info.threat.to_lowercase();
        let tank = info.tank.to_lowercase();

        if tank.contains("shield") {
            shield_weight += qty;
        } else if tank.contains("armor") {
            armor_weight += qty;
        }

        // Force Auxiliary counts in BOTH Capitals and Logistics (capital logi backbone)
        let bucket = if cls.contains("force auxiliary") {
            fb.capitals += qty;
            fb.logistics += qty;
            *fb.role_hulls
                .entry("Logistics".to_string())
                .or_default()
                .entry(ship_name.clone())
                .or_insert(0) += qty;
            "Capitals / Supers"
        } else if cls.contains("titan")
            || cls.contains("supercarrier")
            || cls.contains("dreadnought")
            || cls.contains("carrier")
        {
            fb.capitals += qty;
            "Capitals / Supers"
        } else if cls.contains("logistics")
            || threat.contains("logi")
            || role.contains("logistics")
            || role.contains("remote repair")
            || role.contains("remote rep")
        {
            fb.logistics += qty;
            "Logistics"
        } else if cls.contains("interdictor")
            || cls.contains("heavy interdiction")
            || cls.contains("interceptor")
            || threat.contains("bubble")
        {
            fb.tackle_dictors += qty;
            "Interdictors / Tackle"
        } else if cls.contains("strategic cruiser") {
            fb.strategic_cruisers += qty;
            if top_mainline.as_ref().is_none_or(|(_, q)| qty > *q) {
                top_mainline = Some((ship_name.clone(), qty));
            }
            "Strategic Cruisers (T3C)"
        } else if cls.contains("recon")
            || cls.contains("electronic attack")
            || threat.contains("ecm")
            || role.contains("ewar")
        {
            fb.recons_ewar += qty;
            "T2 Recons / EWAR"
        } else if cls.contains("covert")
            || cls.contains("stealth bomber")
            || cls.contains("blockade runner")
            || threat.contains("covert")
        {
            fb.covert_ops += qty;
            "Covert Ops / Bombers"
        } else if cls.contains("battleship")
            || cls.contains("marauder")
            || cls.contains("battlecruiser")
            || cls.contains("command ship")
            || cls.contains("cruiser")
            || cls.contains("destroyer")
            || cls.contains("assault frigate")
            || cls.contains("frigate")
        {
            fb.mainline_dps += qty;
            if top_mainline.as_ref().is_none_or(|(_, q)| qty > *q) {
                top_mainline = Some((ship_name.clone(), qty));
            }
            "Mainline DPS"
        } else {
            fb.support_other += qty;
            "Support / Other"
        };

        *fb.role_hulls
            .entry(bucket.to_string())
            .or_default()
            .entry(ship_name)
            .or_insert(0) += qty;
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

    let f_dps_pool = friendly.mainline_dps + friendly.strategic_cruisers;
    let h_dps_pool = hostile.mainline_dps + hostile.strategic_cruisers;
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
        let ratio = friendly.total_ships as f64 / hostile.total_ships as f64;
        if ratio >= 1.35 {
            notes.push(format!(
                "Numbers Advantage: Friendly outnumbers hostile {:.2}:1 ({} vs {}).",
                ratio, friendly.total_ships, hostile.total_ships
            ));
        } else if ratio <= 0.70 {
            notes.push(format!(
                "Outnumbered: Hostile outnumbers friendly {:.2}:1 ({} vs {}). Avoid brawling on zero.",
                1.0 / ratio.max(0.01),
                hostile.total_ships,
                friendly.total_ships
            ));
        } else {
            notes.push(format!(
                "Even Numbers: {} friendly vs {} hostile — execution and logi positioning decide.",
                friendly.total_ships, hostile.total_ships
            ));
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
