// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Friendly vs. Hostile Fleet Composition Analyzer & Matchup Heuristics:
// - Columnar EVE Overview / Fleet Window / D-Scan / Free-Text paste parser
// - Per-role hull breakdown maps
// - Doctrine identification & dominant tank/DPS profile counter advice
// - Tactical primary-calling priority order

use crate::core::eve_data::eve_data;
use crate::subsystems::dscan::parse_dscan;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Default)]
pub struct FleetBreakdown {
    pub total_ships: usize,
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
    pub primary_order: Vec<String>,
    pub tactical_notes: Vec<String>,
}

fn is_distance_cell(cell: &str) -> bool {
    let low = cell.trim().to_ascii_lowercase();
    low == "-" || low.ends_with(" km") || low.ends_with(" m") || low.ends_with(" au")
}

/// Columnar Overview / Fleet Window / D-Scan aware ship counter.
/// Avoids false-matching pilot names when tab-separated columns are present.
fn extract_fleet_ship_counts(raw_text: &str) -> HashMap<String, usize> {
    let data = eve_data();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut unmatched_lines = String::new();

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains('\t') {
            let cols: Vec<&str> = trimmed.split('\t').map(|s| s.trim()).collect();
            // In EVE Overview / D-Scan / Fleet Window pastes, ship type is typically in col 2 (or last non-distance text col)
            let mut matched = None;
            if let Some(c2) = cols.get(2) {
                if !is_distance_cell(c2) {
                    if let Some((canon, _)) = data.lookup_ship(c2) {
                        matched = Some(canon);
                    }
                }
            }
            if matched.is_none() {
                // Scan from right-to-left skipping distance/numeric columns so pilot names in col 0/1 don't shadow hull type
                for col in cols.iter().rev() {
                    if col.is_empty() || is_distance_cell(col) || col.chars().all(|c| c.is_ascii_digit()) {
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
                continue;
            }
        }
        unmatched_lines.push_str(trimmed);
        unmatched_lines.push('\n');
    }

    if !unmatched_lines.is_empty() {
        let fallback = parse_dscan(&unmatched_lines);
        for (ship, qty) in fallback.ship_counts {
            *counts.entry(ship).or_insert(0) += qty;
        }
    }
    counts
}

pub fn format_role_cell(total: usize, hulls: Option<&BTreeMap<String, usize>>) -> String {
    if total == 0 {
        return "0".to_string();
    }
    let Some(map) = hulls else {
        return total.to_string();
    };
    let mut items: Vec<(&String, &usize)> = map.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
    let summary: Vec<String> = items
        .into_iter()
        .take(3)
        .map(|(name, qty)| format!("{}x {}", qty, name))
        .collect();
    format!("{} ({})", total, summary.join(", "))
}

pub fn classify_fleet(raw_text: &str) -> FleetBreakdown {
    let ship_counts = extract_fleet_ship_counts(raw_text);
    let data = eve_data();
    let total_ships: usize = ship_counts.values().sum();
    let mut fb = FleetBreakdown {
        total_ships,
        ..Default::default()
    };

    let mut shield_weight = 0usize;
    let mut armor_weight = 0usize;
    let mut top_mainline: Option<(String, usize)> = None;

    for (ship_name, qty) in ship_counts {
        fb.by_hull.insert(ship_name.clone(), qty);
        let Some((_, info)) = data.lookup_ship(&ship_name) else {
            fb.support_other += qty;
            *fb.role_hulls.entry("Support / Other".into()).or_default().entry(ship_name).or_insert(0) += qty;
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

        let bucket = if cls.contains("titan")
            || cls.contains("supercarrier")
            || cls.contains("dreadnought")
            || cls.contains("carrier")
            || cls.contains("force auxiliary")
        {
            fb.capitals += qty;
            "Capitals / Supers"
        } else if cls.contains("logistics") || threat.contains("logi") || role.contains("logistics") {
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
        } else if cls.contains("covert") || cls.contains("stealth bomber") || threat.contains("covert") {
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

    if let Some((hull, qty)) = top_mainline {
        if qty >= 2 || total_ships <= 3 {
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
    }

    fb
}

pub fn evaluate_matchup(friendly_text: &str, hostile_text: &str) -> MatchupAssessment {
    let friendly = classify_fleet(friendly_text);
    let hostile = classify_fleet(hostile_text);
    let mut notes = Vec::new();
    let mut primary_order = Vec::new();

    if friendly.total_ships == 0 && hostile.total_ships == 0 {
        return MatchupAssessment {
            friendly,
            hostile,
            verdict: "Paste friendly and/or hostile fleet compositions to evaluate.".to_string(),
            primary_order,
            tactical_notes: notes,
        };
    }

    // Build tactical primary calling order against hostile fleet
    if hostile.recons_ewar > 0 {
        primary_order.push(format!("1. EWAR / Recons ({}) — neutralize damps/jams/cyno", hostile.recons_ewar));
    }
    if hostile.logistics > 0 {
        primary_order.push(format!("2. Logistics ({}) — break hostile rep chain", hostile.logistics));
    }
    if hostile.tackle_dictors > 0 {
        primary_order.push(format!("3. Interdictors / Tackle ({}) — clear bubbles & scram", hostile.tackle_dictors));
    }
    if hostile.strategic_cruisers + hostile.mainline_dps > 0 {
        primary_order.push(format!(
            "4. Mainline DPS ({}) — focus lowest-buffer hulls first",
            hostile.strategic_cruisers + hostile.mainline_dps
        ));
    }

    // Tank counter advice
    if hostile.dominant_tank == "Shield" {
        notes.push("Hostile Tank: Predominantly SHIELD — prioritize EM / Thermal damage profiles.".to_string());
    } else if hostile.dominant_tank == "Armor" {
        notes.push("Hostile Tank: Predominantly ARMOR — prioritize Explosive / Kinetic damage profiles.".to_string());
    }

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

    // Logistics ratio
    if friendly.logistics > hostile.logistics + 1 {
        notes.push(format!(
            "Logistics Edge: {} friendly logi vs {} hostile — sustain favors prolonged engagement.",
            friendly.logistics, hostile.logistics
        ));
    } else if hostile.logistics > friendly.logistics + 1 {
        notes.push(format!(
            "Hostile Logistics Heavy: {} hostile logi vs {} friendly — prioritize alpha/headshot or EWAR on logi wing.",
            hostile.logistics, friendly.logistics
        ));
    }

    if hostile.capitals > friendly.capitals {
        notes.push(format!(
            "CAPITAL WARNING: {} hostile capital(s) detected vs {} friendly. Maintain transversal & watch cyno.",
            hostile.capitals, friendly.capitals
        ));
    }

    if hostile.tackle_dictors >= 3 {
        notes.push(format!(
            "Heavy Interdiction/Tackle: {} hostile dictors/tacklers — expect drag bubbles and aggressive screening.",
            hostile.tackle_dictors
        ));
    }

    if hostile.recons_ewar >= 2 {
        notes.push(format!(
            "EWAR Threat: {} hostile Recons/EAS — watch for damps, jams, neuts, and cyno lit.",
            hostile.recons_ewar
        ));
    }

    let f_score = friendly.mainline_dps as f64 * 1.0
        + friendly.strategic_cruisers as f64 * 1.4
        + friendly.logistics as f64 * 1.6
        + friendly.recons_ewar as f64 * 1.2
        + friendly.capitals as f64 * 6.0;
    let h_score = hostile.mainline_dps as f64 * 1.0
        + hostile.strategic_cruisers as f64 * 1.4
        + hostile.logistics as f64 * 1.6
        + hostile.recons_ewar as f64 * 1.2
        + hostile.capitals as f64 * 6.0;

    let verdict = if hostile.total_ships == 0 {
        format!("Friendly fleet analyzed ({} hulls ready).", friendly.total_ships)
    } else if friendly.total_ships == 0 {
        format!("Hostile fleet analyzed ({} hulls spotted).", hostile.total_ships)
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
        primary_order,
        tactical_notes: notes,
    }
}
