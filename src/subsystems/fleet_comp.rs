// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Friendly vs. Hostile Fleet Composition Analyzer & Matchup Heuristics.

use crate::core::eve_data::eve_data;
use crate::subsystems::dscan::parse_dscan;
use std::collections::BTreeMap;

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
}

#[derive(Debug, Clone)]
pub struct MatchupAssessment {
    pub friendly: FleetBreakdown,
    pub hostile: FleetBreakdown,
    pub verdict: String,
    pub tactical_notes: Vec<String>,
}

pub fn classify_fleet(raw_text: &str) -> FleetBreakdown {
    let dscan = parse_dscan(raw_text);
    let data = eve_data();
    let mut fb = FleetBreakdown {
        total_ships: dscan.total_ships,
        ..Default::default()
    };

    for (ship_name, qty) in dscan.ship_counts {
        fb.by_hull.insert(ship_name.clone(), qty);
        let Some((_, info)) = data.lookup_ship(&ship_name) else {
            fb.support_other += qty;
            continue;
        };
        let cls = info.ship_class.to_lowercase();
        let role = info.role.to_lowercase();
        let threat = info.threat.to_lowercase();

        if cls.contains("titan")
            || cls.contains("supercarrier")
            || cls.contains("dreadnought")
            || cls.contains("carrier")
            || cls.contains("force auxiliary")
        {
            fb.capitals += qty;
        } else if cls.contains("logistics") || threat.contains("logi") || role.contains("logistics") {
            fb.logistics += qty;
        } else if cls.contains("interdictor")
            || cls.contains("heavy interdiction")
            || cls.contains("interceptor")
            || threat.contains("bubble")
        {
            fb.tackle_dictors += qty;
        } else if cls.contains("strategic cruiser") {
            fb.strategic_cruisers += qty;
        } else if cls.contains("recon")
            || cls.contains("electronic attack")
            || threat.contains("ecm")
            || role.contains("ewar")
        {
            fb.recons_ewar += qty;
        } else if cls.contains("covert") || cls.contains("stealth bomber") || threat.contains("covert") {
            fb.covert_ops += qty;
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
        } else {
            fb.support_other += qty;
        }
    }

    fb
}

pub fn evaluate_matchup(friendly_text: &str, hostile_text: &str) -> MatchupAssessment {
    let friendly = classify_fleet(friendly_text);
    let hostile = classify_fleet(hostile_text);
    let mut notes = Vec::new();

    if friendly.total_ships == 0 && hostile.total_ships == 0 {
        return MatchupAssessment {
            friendly,
            hostile,
            verdict: "Paste friendly and/or hostile fleet compositions to evaluate.".to_string(),
            tactical_notes: notes,
        };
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

    // Capitals
    if hostile.capitals > friendly.capitals {
        notes.push(format!(
            "CAPITAL WARNING: {} hostile capital(s) detected vs {} friendly. Maintain transversal & watch cyno.",
            hostile.capitals, friendly.capitals
        ));
    }

    // Tackle / Bubble control
    if hostile.tackle_dictors >= 3 {
        notes.push(format!(
            "Heavy Interdiction/Tackle: {} hostile dictors/tacklers — expect drag bubbles and aggressive screening.",
            hostile.tackle_dictors
        ));
    }

    // EWAR / Recons
    if hostile.recons_ewar >= 2 {
        notes.push(format!(
            "EWAR Threat: {} hostile Recons/EAS — watch for damps, jams, neuts, and cyno lit.",
            hostile.recons_ewar
        ));
    }

    // Score heuristic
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
        tactical_notes: notes,
    }
}
