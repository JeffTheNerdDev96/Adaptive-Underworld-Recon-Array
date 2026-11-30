// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Industrial & Tactical Utilities Multi-Suite:
//   1. Cargo & Loot Valuation (offline ISK appraisal, m3 volume, hauler sizing)
//   2. Reprocessing & Refining (exact-first ore lookup, yield %, tax, net P/L)
//   3. Survey Scanner & Mining Ledger (rock depletion, m3/hr throughput)
//   4. Killmail Importer & EFT Exporter
//   5. Planetary Industry (PI) P0-P4 tree & POCO customs export tax
//   6. Item & Market Index (searchable offline SDE baseline table)

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{parse_float_safe, parse_u64_safe};
use std::collections::BTreeMap;

// ============================================================================
// 1. Cargo & Loot Valuation
// ============================================================================

#[derive(Debug, Clone)]
pub struct AppraisedItem {
    pub name: String,
    pub quantity: u64,
    pub unit_price_isk: f64,
    pub total_isk: f64,
    pub total_m3: f64,
    pub priced: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ValuationReport {
    pub items: Vec<AppraisedItem>,
    pub total_isk: f64,
    pub total_m3: f64,
    pub recommended_hauler: String,
    pub unpriced_count: usize,
}

pub fn appraise_cargo(raw_text: &str) -> ValuationReport {
    let data = eve_data();
    let mut report = ValuationReport::default();

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split('\t').map(|s| s.trim()).collect();
        let (name, qty, explicit_m3) = if cols.len() >= 2 {
            let n = cols[0].to_string();
            let q = parse_u64_safe(cols[1]).unwrap_or(1).max(1);
            let m3 = cols.iter().skip(2).find_map(|c| {
                let low = c.to_lowercase();
                if low.contains("m3") || low.contains("m³") {
                    parse_float_safe(&low.replace("m3", "").replace("m³", ""))
                } else {
                    None
                }
            });
            (n, q, m3)
        } else {
            // Try "Item Name x10" or "10x Item Name"
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 2 {
                if let Some(q) = parse_u64_safe(parts.last().unwrap().trim_start_matches(['x', 'X'])) {
                    (parts[..parts.len() - 1].join(" "), q.max(1), None)
                } else {
                    (trimmed.to_string(), 1, None)
                }
            } else {
                (trimmed.to_string(), 1, None)
            }
        };

        if let Some((canon, price, unit_m3)) = data.lookup_item_price(&name) {
            let total_isk = price * qty as f64;
            let total_m3 = explicit_m3.unwrap_or(unit_m3 * qty as f64);
            report.total_isk += total_isk;
            report.total_m3 += total_m3;
            report.items.push(AppraisedItem {
                name: canon.to_string(),
                quantity: qty,
                unit_price_isk: price,
                total_isk,
                total_m3,
                priced: true,
            });
        } else {
            let total_m3 = explicit_m3.unwrap_or(qty as f64);
            report.total_m3 += total_m3;
            report.unpriced_count += 1;
            report.items.push(AppraisedItem {
                name,
                quantity: qty,
                unit_price_isk: 0.0,
                total_isk: 0.0,
                total_m3,
                priced: false,
            });
        }
    }

    // Recommend smallest hauler that fits total_m3
    let mut haulers: Vec<(&String, f64)> = data
        .market
        .hauler_capacities
        .iter()
        .map(|(n, c)| (n, *c))
        .collect();
    haulers.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    report.recommended_hauler = haulers
        .iter()
        .find(|(_, cap)| *cap >= report.total_m3)
        .map(|(name, cap)| format!("{} ({:.0} m³)", name, cap))
        .unwrap_or_else(|| "Multiple Freighter Loads".to_string());

    report
}

// ============================================================================
// 2. Reprocessing & Refining
// ============================================================================

#[derive(Debug, Clone, Default)]
pub struct ReprocessingReport {
    pub ore_matched: String,
    pub units: u64,
    pub batches: u64,
    pub yield_pct: f64,
    pub tax_pct: f64,
    pub minerals: Vec<(String, u64, f64)>, // (mineral, qty, isk)
    pub gross_isk: f64,
    pub tax_isk: f64,
    pub net_isk: f64,
}

pub fn calculate_reprocessing(
    ore_name: &str,
    units: u64,
    yield_pct: f64,
    tax_pct: f64,
) -> Option<ReprocessingReport> {
    let data = eve_data();
    let (canon, table, is_compressed) = data.lookup_ore(ore_name)?;
    let batch_size: u64 = if is_compressed { 1 } else { 100 };
    let batches = units / batch_size;
    let eff = (yield_pct / 100.0).clamp(0.0, 1.0);

    let mut minerals = Vec::new();
    let mut gross_isk = 0.0;

    for (mineral, &per_batch) in table {
        let qty = (batches as f64 * per_batch * eff).floor() as u64;
        let price = *data.market.mineral_prices.get(mineral).unwrap_or(&0.0);
        let isk = qty as f64 * price;
        gross_isk += isk;
        minerals.push((mineral.clone(), qty, isk));
    }
    minerals.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

    let tax_isk = gross_isk * (tax_pct / 100.0).clamp(0.0, 1.0);
    let net_isk = gross_isk - tax_isk;

    Some(ReprocessingReport {
        ore_matched: if is_compressed {
            format!("Compressed {}", canon)
        } else {
            canon.to_string()
        },
        units,
        batches,
        yield_pct,
        tax_pct,
        minerals,
        gross_isk,
        tax_isk,
        net_isk,
    })
}

// ============================================================================
// 3. Survey Scanner & Mining Ledger
// ============================================================================

#[derive(Debug, Clone)]
pub struct SurveyRock {
    pub ore_name: String,
    pub units: u64,
    pub volume_m3: f64,
    pub distance: String,
    pub cycles_needed: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SurveyScanReport {
    pub rocks: Vec<SurveyRock>,
    pub total_m3: f64,
    pub estimated_minutes: f64,
    pub m3_per_hour: f64,
}

pub fn parse_survey_scan(
    raw_text: &str,
    laser_m3_per_cycle: f64,
    cycle_seconds: f64,
    laser_count: usize,
) -> SurveyScanReport {
    let mut report = SurveyScanReport::default();
    let throughput_per_cycle = (laser_m3_per_cycle * laser_count.max(1) as f64).max(1.0);
    let cycle_sec = cycle_seconds.max(1.0);
    report.m3_per_hour = throughput_per_cycle * (3600.0 / cycle_sec);

    for line in raw_text.lines() {
        let cols: Vec<&str> = line.split('\t').map(|s| s.trim()).collect();
        if cols.len() < 3 {
            continue;
        }
        let ore_name = cols[0].to_string();
        let units = parse_u64_safe(cols[1]).unwrap_or(0);
        let vol_str = cols[2].replace("m3", "").replace("m³", "");
        let volume_m3 = parse_float_safe(&vol_str).unwrap_or(units as f64 * 0.1);
        let distance = cols.get(3).copied().unwrap_or("").to_string();
        let cycles_needed = volume_m3 / throughput_per_cycle;

        report.total_m3 += volume_m3;
        report.rocks.push(SurveyRock {
            ore_name,
            units,
            volume_m3,
            distance,
            cycles_needed,
        });
    }

    report.estimated_minutes = if report.m3_per_hour > 0.0 {
        (report.total_m3 / report.m3_per_hour) * 60.0
    } else {
        0.0
    };
    report
}

// ============================================================================
// 4. Killmail Importer & EFT Exporter
// ============================================================================

#[derive(Debug, Clone, Default)]
pub struct KillmailReport {
    pub victim: String,
    pub ship_hull: String,
    pub system: String,
    pub total_damage: String,
    pub high_slots: Vec<String>,
    pub med_slots: Vec<String>,
    pub low_slots: Vec<String>,
    pub rig_slots: Vec<String>,
    pub drones: Vec<String>,
    pub cargo: Vec<String>,
    pub eft_export: String,
}

pub fn parse_killmail(raw_text: &str) -> KillmailReport {
    let data = eve_data();
    let mut km = KillmailReport::default();
    let mut in_items = false;

    for line in raw_text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if let Some(rest) = t.strip_prefix("Victim:") {
            km.victim = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = t.strip_prefix("Destroyed:") {
            km.ship_hull = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = t.strip_prefix("System:") {
            km.system = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = t.strip_prefix("Damage Taken:") {
            km.total_damage = rest.trim().to_string();
            continue;
        }
        if t.starts_with("Destroyed items:") || t.starts_with("Dropped items:") {
            in_items = true;
            continue;
        }
        if !in_items {
            continue;
        }

        // Strip ", Qty: N" and "(Cargo)" / "(Drone Bay)" annotations
        let is_cargo = t.contains("(Cargo)");
        let is_drone = t.contains("(Drone Bay)");
        let clean = t
            .split(", Qty:")
            .next()
            .unwrap_or(t)
            .replace("(Cargo)", "")
            .replace("(Drone Bay)", "")
            .trim()
            .to_string();

        if clean.is_empty() {
            continue;
        }
        if is_cargo {
            km.cargo.push(clean);
            continue;
        }
        if is_drone {
            km.drones.push(clean);
            continue;
        }

        // O(1) lookup via indexed canonical_modules (BUG-SEARCH-03)
        if let Some((canon, mod_info)) = data.lookup_module(&clean) {
            match mod_info.slot.to_lowercase().as_str() {
                "high" => km.high_slots.push(canon.to_string()),
                "med" | "medium" | "mid" => km.med_slots.push(canon.to_string()),
                "low" => km.low_slots.push(canon.to_string()),
                "rig" => km.rig_slots.push(canon.to_string()),
                _ => km.cargo.push(canon.to_string()),
            }
        } else {
            km.cargo.push(clean);
        }
    }

    if !km.ship_hull.is_empty() {
        let mut eft = format!("[{}, {}'s Killmail Fit]\n\n", km.ship_hull, km.victim);
        for m in &km.low_slots {
            eft.push_str(m);
            eft.push('\n');
        }
        eft.push('\n');
        for m in &km.med_slots {
            eft.push_str(m);
            eft.push('\n');
        }
        eft.push('\n');
        for m in &km.high_slots {
            eft.push_str(m);
            eft.push('\n');
        }
        eft.push('\n');
        for m in &km.rig_slots {
            eft.push_str(m);
            eft.push('\n');
        }
        if !km.drones.is_empty() {
            eft.push('\n');
            for d in &km.drones {
                eft.push_str(d);
                eft.push('\n');
            }
        }
        km.eft_export = eft;
    }

    km
}

// ============================================================================
// 5. Planetary Industry (PI) Calculator
// ============================================================================

#[derive(Debug, Clone, Default)]
pub struct PiCalculation {
    pub commodity: String,
    pub tier: String,
    pub units: u64,
    pub total_m3: f64,
    pub poco_export_tax_isk: f64,
    pub poco_import_tax_isk: f64,
    pub direct_inputs: Vec<String>,
    pub raw_p0_inputs: Vec<String>,
}

pub fn list_pi_commodities() -> Vec<(String, String)> {
    let pi = &eve_data().pi;
    let mut out = Vec::new();
    for k in pi.p4_recipes.keys() {
        out.push((k.clone(), "P4".to_string()));
    }
    for k in pi.p3_recipes.keys() {
        out.push((k.clone(), "P3".to_string()));
    }
    for k in pi.p2_recipes.keys() {
        out.push((k.clone(), "P2".to_string()));
    }
    for k in pi.p1_to_p0_map.keys() {
        out.push((k.clone(), "P1".to_string()));
    }
    out.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    out
}

pub fn calculate_pi(commodity: &str, units: u64, poco_tax_pct: f64) -> PiCalculation {
    let pi = &eve_data().pi;
    let (tier, direct_inputs) = if let Some(ins) = pi.p4_recipes.get(commodity) {
        ("P4", ins.clone())
    } else if let Some(ins) = pi.p3_recipes.get(commodity) {
        ("P3", ins.clone())
    } else if let Some(ins) = pi.p2_recipes.get(commodity) {
        ("P2", ins.clone())
    } else if let Some(p0) = pi.p1_to_p0_map.get(commodity) {
        ("P1", vec![p0.clone()])
    } else {
        ("P0", Vec::new())
    };

    // Recursively resolve down to P0 raw resources
    let mut raw_p0 = BTreeMap::<String, usize>::new();
    fn resolve_p0(name: &str, out: &mut BTreeMap<String, usize>) {
        let pi = &eve_data().pi;
        if let Some(ins) = pi.p4_recipes.get(name) {
            for i in ins {
                resolve_p0(i, out);
            }
        } else if let Some(ins) = pi.p3_recipes.get(name) {
            for i in ins {
                resolve_p0(i, out);
            }
        } else if let Some(ins) = pi.p2_recipes.get(name) {
            for i in ins {
                resolve_p0(i, out);
            }
        } else if let Some(p0) = pi.p1_to_p0_map.get(name) {
            *out.entry(p0.clone()).or_insert(0) += 1;
        } else {
            *out.entry(name.to_string()).or_insert(0) += 1;
        }
    }
    resolve_p0(commodity, &mut raw_p0);

    let unit_vol = *pi.tier_volumes_m3.get(tier).unwrap_or(&1.0);
    let base_price = *pi.export_base_prices.get(tier).unwrap_or(&0.0);
    let tax_rate = (poco_tax_pct / 100.0).clamp(0.0, 1.0);
    let export_tax = base_price * units as f64 * tax_rate;
    let import_tax = export_tax * 0.5;

    PiCalculation {
        commodity: commodity.to_string(),
        tier: tier.to_string(),
        units,
        total_m3: unit_vol * units as f64,
        poco_export_tax_isk: export_tax,
        poco_import_tax_isk: import_tax,
        direct_inputs,
        raw_p0_inputs: raw_p0.into_keys().collect(),
    }
}
