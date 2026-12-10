// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Industrial & Tactical Utilities Engine (100% Pure Rust):
//   1. Cargo & Loot Valuation (volume heuristics, multi-format clipboard parser,
//      Bowhead exclusion, multi-trip freighter sizing, optional tier fallback)
//   2. Reprocessing & Refining (exact-first ore lookup, mineral-unit tax,
//      raw ore value vs refined mineral profit margin)
//   3. Survey Scanner & Mining Ledger (`Asteroid (...)` stripping, `m`->`km`,
//      whitespace fallback, `ceil` cycles & `Xm Ys` clear time)
//   4. Killmail Importer & EFT Exporter (zKillboard + section headers, T3C
//      subsystems, `[Empty ... slot]` placeholders, Drone Bay)
//   5. Planetary Industry (PI) recursive P0-P4 quantity/volume tree + POCO tax

//! Offline EVE industrial utilities: cargo valuation, ore reprocessing, survey scan / mining ledger, killmail-to-EFT extraction, and PI supply-chain trees.

use crate::core::eve_data::{EveData, PiDataset, eve_data, market_data, modules_data, pi_data};
use crate::core::input_safety::{parse_float_safe, parse_u64_safe};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const MAX_UTIL_INPUT_BYTES: usize = 2 * 1024 * 1024;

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
fn starts_with_ascii_ci(haystack: &str, prefix_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let pb = prefix_lower.as_bytes();
    hb.len() >= pb.len() && hb[..pb.len()].eq_ignore_ascii_case(pb)
}

#[inline]
fn strip_volume_suffix(s: &str) -> &str {
    let t = s.trim();
    t.strip_suffix("m3")
        .or_else(|| t.strip_suffix("M3"))
        .or_else(|| t.strip_suffix("m³"))
        .or_else(|| t.strip_suffix("M³"))
        .unwrap_or(t)
        .trim()
}

// ============================================================================
// 1. Cargo & Loot Valuation
// ============================================================================

#[derive(Debug, Clone)]
pub struct AppraisedItem {
    pub name: String,
    pub category: String,
    pub quantity: u64,
    pub unit_price_isk: f64,
    pub total_isk: f64,
    pub total_m3: f64,
    pub priced: bool,
    pub estimated_tier: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ValuationReport {
    pub items: Vec<AppraisedItem>,
    pub total_isk: f64,
    pub total_m3: f64,
    pub recommended_hauler: String,
    pub unpriced_count: usize,
}

fn is_valuation_header(cols: &[&str], trimmed: &str) -> bool {
    if trimmed.starts_with('#') {
        return true;
    }
    let c0 = cols.first().copied().unwrap_or("");
    let c1 = cols.get(1).copied().unwrap_or("");
    c0.eq_ignore_ascii_case("name")
        || c0.eq_ignore_ascii_case("item")
        || c0.eq_ignore_ascii_case("type")
        || c0.eq_ignore_ascii_case("total")
        || c0.eq_ignore_ascii_case("subtotal")
        || c1.eq_ignore_ascii_case("quantity")
        || c1.eq_ignore_ascii_case("qty")
        || c1.eq_ignore_ascii_case("count")
}

fn sorted_haulers() -> &'static [(String, f64)] {
    static HAULERS: OnceLock<Vec<(String, f64)>> = OnceLock::new();
    HAULERS.get_or_init(|| {
        let mut haulers: Vec<(String, f64)> = market_data()
            .dataset
            .hauler_capacities
            .iter()
            .filter(|(n, _)| !contains_ascii_ci(n, "bowhead"))
            .map(|(n, c)| (n.clone(), *c))
            .collect();
        haulers.sort_by(|a, b| a.1.total_cmp(&b.1));
        haulers
    })
}

pub fn appraise_cargo(raw_text: &str) -> ValuationReport {
    appraise_cargo_with_options(raw_text, false)
}

pub fn appraise_cargo_with_options(raw_text: &str, use_tier_fallback: bool) -> ValuationReport {
    static RE_LEAD_X: OnceLock<Regex> = OnceLock::new();
    static RE_LEAD_BARE: OnceLock<Regex> = OnceLock::new();
    static RE_CALIBER: OnceLock<Regex> = OnceLock::new();

    let re_lead_x = RE_LEAD_X
        .get_or_init(|| Regex::new(r"^([\d,.\s]+?)\s*[xX*]\s+(.+)$").expect("valid static regex"));
    let re_lead_bare =
        RE_LEAD_BARE.get_or_init(|| Regex::new(r"^([\d,.]+)\s+(.+)$").expect("valid static regex"));
    let re_caliber = RE_CALIBER.get_or_init(|| {
        Regex::new(r"(?i)^(?:mm|mn|gj|km|m3|w|kw|mw)\b").expect("valid static regex")
    });

    let raw_text = cap_utf8(raw_text, MAX_UTIL_INPUT_BYTES);
    let data = eve_data();
    let market = market_data();
    let mut report = ValuationReport::default();
    let mut cols: Vec<&str> = Vec::with_capacity(8);

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        cols.clear();
        if trimmed.contains('\t') {
            cols.extend(trimmed.split('\t').map(str::trim));
        } else {
            cols.push(trimmed);
        }
        if is_valuation_header(&cols, trimmed) {
            continue;
        }

        let (name, qty, explicit_m3, category) = if cols.len() >= 2 {
            let n = cols[0].to_string();
            let q = parse_u64_safe(cols[1]).unwrap_or(1).max(1);
            let mut cat = String::new();
            let mut m3 = None;
            for (idx, &c) in cols.iter().enumerate().skip(2) {
                if contains_ascii_ci(c, "m3") || c.contains("m³") {
                    let stripped = strip_volume_suffix(c);
                    if let Some(v) = parse_float_safe(stripped)
                        && v.is_finite()
                        && v >= 0.0
                    {
                        m3 = Some(v);
                    }
                } else if idx == 2 && !c.is_empty() && !contains_ascii_ci(c, "isk") {
                    cat = c.to_string();
                }
            }
            (n, q, m3, cat)
        } else if let Some(cap) = re_lead_x.captures(trimmed) {
            let q = parse_u64_safe(&cap[1]).unwrap_or(1).max(1);
            (cap[2].trim().to_string(), q, None, String::new())
        } else if let Some(cap) = re_lead_bare.captures(trimmed) {
            let rest = cap[2].trim();
            if re_caliber.is_match(rest) {
                (trimmed.to_string(), 1, None, String::new())
            } else {
                let q = parse_u64_safe(&cap[1]).unwrap_or(1).max(1);
                (rest.to_string(), q, None, String::new())
            }
        } else {
            // Trailing quantity ("Item Name x10" or "Item Name 10")
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if let Some((&last, init)) = parts.split_last()
                && !init.is_empty()
                && let Some(q) = parse_u64_safe(last.trim_start_matches(['x', 'X', '*']))
            {
                (init.join(" "), q.max(1), None, String::new())
            } else {
                (trimmed.to_string(), 1, None, String::new())
            }
        };

        let cat_hint = if category.is_empty() {
            None
        } else {
            Some(category.as_str())
        };

        if let Some((canon, price, indexed_m3)) = market.lookup_item_price(&name) {
            let total_isk = price * qty as f64;
            let total_m3 = match explicit_m3 {
                Some(v) => v,
                None => {
                    // Prefer heuristic volume over placeholder 1.0 m³ from flat JSON prices
                    let unit_m3 = if (indexed_m3 - 1.0).abs() < 1e-6 {
                        data.estimate_item_volume_m3(&name, cat_hint)
                    } else {
                        indexed_m3
                    };
                    unit_m3 * qty as f64
                }
            };
            report.total_isk += total_isk;
            report.total_m3 += total_m3;
            report.items.push(AppraisedItem {
                name: canon.to_string(),
                category: if category.is_empty() {
                    "SDE Market".to_string()
                } else {
                    category
                },
                quantity: qty,
                unit_price_isk: price,
                total_isk,
                total_m3,
                priced: true,
                estimated_tier: false,
            });
        } else {
            let total_m3 = explicit_m3
                .unwrap_or_else(|| data.estimate_item_volume_m3(&name, cat_hint) * qty as f64);
            report.total_m3 += total_m3;
            if use_tier_fallback {
                let est_price = EveData::estimate_tier_fallback_price(&name);
                let total_isk = est_price * qty as f64;
                report.total_isk += total_isk;
                report.items.push(AppraisedItem {
                    name,
                    category: if category.is_empty() {
                        "Tier Estimate".to_string()
                    } else {
                        category
                    },
                    quantity: qty,
                    unit_price_isk: est_price,
                    total_isk,
                    total_m3,
                    priced: true,
                    estimated_tier: true,
                });
            } else {
                report.unpriced_count += 1;
                report.items.push(AppraisedItem {
                    name,
                    category: if category.is_empty() {
                        "Unknown".to_string()
                    } else {
                        category
                    },
                    quantity: qty,
                    unit_price_isk: 0.0,
                    total_isk: 0.0,
                    total_m3,
                    priced: false,
                    estimated_tier: false,
                });
            }
        }
    }

    // Recommend smallest bulk-cargo hauler (cached, Bowhead Ship Maintenance Array excluded)
    let haulers = sorted_haulers();
    report.recommended_hauler = haulers
        .iter()
        .find(|(_, cap)| *cap >= report.total_m3)
        .map(|(name, cap)| format!("{} ({:.0} m³)", name, cap))
        .unwrap_or_else(|| {
            let max_cap = haulers
                .last()
                .map(|(_, c)| *c)
                .unwrap_or(880_000.0)
                .max(1.0);
            let trips = (report.total_m3 / max_cap).ceil() as u64;
            format!(
                "Standard Freighter ({:.0} m³) — {} trips needed",
                max_cap, trips
            )
        });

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
    /// `(mineral_name, qty, total_isk)`
    pub minerals: Vec<(String, u64, f64)>,
    /// `(mineral_name, unit_price_isk)`
    pub mineral_unit_prices: BTreeMap<String, f64>,
    pub gross_isk: f64,
    pub tax_isk: f64,
    pub net_isk: f64,
    pub raw_ore_value_isk: f64,
    pub net_gain_isk: f64,
    pub profit_margin_pct: f64,
}

pub fn calculate_reprocessing(
    ore_name: &str,
    units: u64,
    yield_pct: f64,
    tax_pct: f64,
) -> Option<ReprocessingReport> {
    let market = market_data();
    let (canon, table, is_compressed) = market.lookup_ore(ore_name)?;
    let batch_size: u64 = if is_compressed { 1 } else { 100 };
    let batches = units / batch_size;
    let clean_yield = if yield_pct.is_finite() {
        yield_pct
    } else {
        0.0
    };
    let clean_tax = if tax_pct.is_finite() { tax_pct } else { 0.0 };
    let eff = (clean_yield / 100.0).clamp(0.0, 1.0);
    let tax_frac = (clean_tax / 100.0).clamp(0.0, 1.0);

    let mut minerals = Vec::with_capacity(table.len());
    let mut mineral_unit_prices = BTreeMap::new();
    let mut gross_isk = 0.0;
    let mut net_isk = 0.0;

    for (mineral, &per_batch) in table {
        let gross_qty = (batches as f64 * per_batch * eff).floor() as u64;
        let net_qty = (batches as f64 * per_batch * eff * (1.0 - tax_frac)).floor() as u64;
        let price = *market.dataset.mineral_prices.get(mineral).unwrap_or(&0.0);
        gross_isk += gross_qty as f64 * price;
        let isk = net_qty as f64 * price;
        net_isk += isk;
        mineral_unit_prices.insert(mineral.clone(), price);
        minerals.push((mineral.clone(), net_qty, isk));
    }
    minerals.sort_by(|a, b| b.2.total_cmp(&a.2));

    let tax_isk = (gross_isk - net_isk).max(0.0);
    // Apply 100x scaling ONLY when falling back to uncompressed `canon` price (or non-compressed match),
    // never double-multiplying if `lookup_item_price(ore_name)` already matched a compressed entry.
    let raw_unit_price = if let Some((matched, p, _)) = market.lookup_item_price(ore_name) {
        let trimmed_m = matched.trim_start();
        if is_compressed
            && !starts_with_ascii_ci(trimmed_m, "compressed ")
            && !starts_with_ascii_ci(trimmed_m, "batch compressed ")
        {
            p * 100.0
        } else {
            p
        }
    } else if let Some((_, p, _)) = market.lookup_item_price(canon) {
        if is_compressed { p * 100.0 } else { p }
    } else {
        0.0
    };
    let raw_ore_value_isk = raw_unit_price * units as f64;
    let net_gain_isk = net_isk - raw_ore_value_isk;
    let profit_margin_pct = if raw_ore_value_isk > 0.0 {
        (net_gain_isk / raw_ore_value_isk) * 100.0
    } else {
        0.0
    };

    Some(ReprocessingReport {
        ore_matched: if is_compressed {
            format!("Compressed {}", canon)
        } else {
            canon.to_string()
        },
        units,
        batches,
        yield_pct: clean_yield,
        tax_pct: clean_tax,
        minerals,
        mineral_unit_prices,
        gross_isk,
        tax_isk,
        net_isk,
        raw_ore_value_isk,
        net_gain_isk,
        profit_margin_pct,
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
    pub cycles_ceil: u64,
}

#[derive(Debug, Clone, Default)]
pub struct SurveyScanReport {
    pub rocks: Vec<SurveyRock>,
    pub total_m3: f64,
    pub estimated_minutes: f64,
    pub clear_time_formatted: String,
    pub m3_per_hour: f64,
}

fn clean_asteroid_name(raw: &str) -> String {
    let t = raw.trim();
    if let Some(rest) = t
        .strip_prefix("Asteroid (")
        .or_else(|| t.strip_prefix("asteroid ("))
        && let Some(inner) = rest.strip_suffix(')')
    {
        return inner.trim().to_string();
    }
    t.to_string()
}

fn normalize_survey_distance(raw: &str) -> String {
    let t = raw.trim();
    let tb = t.as_bytes();
    if tb.len() >= 2
        && tb[tb.len() - 2..].eq_ignore_ascii_case(b" m")
        && !(tb.len() >= 3 && tb[tb.len() - 3..].eq_ignore_ascii_case(b" km"))
        && let Some(m) = parse_float_safe(&t[..t.len() - 2])
        && m.is_finite()
        && m >= 0.0
    {
        return format!("{:.2} km", m / 1000.0);
    }
    t.to_string()
}

fn strip_units_suffix(raw: &str) -> &str {
    let t = raw.trim();
    if t.len() >= 5 && t.as_bytes()[t.len() - 5..].eq_ignore_ascii_case(b"units") {
        t[..t.len() - 5].trim()
    } else {
        t
    }
}

pub fn parse_survey_scan(
    raw_text: &str,
    laser_m3_per_cycle: f64,
    cycle_seconds: f64,
    laser_count: usize,
) -> SurveyScanReport {
    static RE_WS_ROW: OnceLock<Regex> = OnceLock::new();
    let re_ws = RE_WS_ROW.get_or_init(|| {
        Regex::new(r"(?i)^(.+?)\s+([\d,.]+)\s*(?:units)?\s+([\d,.]+)\s*m[3³](?:\s+(.+))?$")
            .expect("valid static regex")
    });

    let raw_text = cap_utf8(raw_text, MAX_UTIL_INPUT_BYTES);
    let mut report = SurveyScanReport::default();
    let clean_laser_m3 = if laser_m3_per_cycle.is_finite() {
        laser_m3_per_cycle
    } else {
        0.0
    };
    let clean_cycle_sec = if cycle_seconds.is_finite() {
        cycle_seconds
    } else {
        1.0
    };
    let throughput_per_cycle = (clean_laser_m3 * laser_count.max(1) as f64).max(1.0);
    let cycle_sec = clean_cycle_sec.max(1.0);
    report.m3_per_hour = throughput_per_cycle * (3600.0 / cycle_sec);

    let mut cols: Vec<&str> = Vec::with_capacity(6);
    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if starts_with_ascii_ci(trimmed, "ore\t")
            || starts_with_ascii_ci(trimmed, "name\t")
            || starts_with_ascii_ci(trimmed, "type\t")
        {
            continue;
        }

        let parsed = if trimmed.contains('\t') {
            cols.clear();
            cols.extend(trimmed.split('\t').map(str::trim));
            if cols.len() >= 3 {
                let ore_name = clean_asteroid_name(cols[0]);
                let units = parse_u64_safe(strip_units_suffix(cols[1])).unwrap_or(0);
                let vol_str = strip_volume_suffix(cols[2]);
                let volume_opt = match parse_float_safe(vol_str) {
                    Some(v) if v.is_finite() && v >= 0.0 => Some(v),
                    Some(_) => None,
                    None => {
                        if vol_str.is_empty() || vol_str == "-" {
                            Some(units as f64 * 0.1)
                        } else {
                            None
                        }
                    }
                };
                volume_opt.map(|volume_m3| {
                    let distance = normalize_survey_distance(cols.get(3).copied().unwrap_or(""));
                    (ore_name, units, volume_m3, distance)
                })
            } else {
                None
            }
        } else if let Some(cap) = re_ws.captures(trimmed) {
            let ore_name = clean_asteroid_name(&cap[1]);
            let units = parse_u64_safe(&cap[2]).unwrap_or(0);
            let volume_opt = match parse_float_safe(&cap[3]) {
                Some(v) if v.is_finite() && v >= 0.0 => Some(v),
                Some(_) => None,
                None => Some(units as f64 * 0.1),
            };
            volume_opt.map(|volume_m3| {
                let distance =
                    normalize_survey_distance(cap.get(4).map(|m| m.as_str()).unwrap_or(""));
                (ore_name, units, volume_m3, distance)
            })
        } else {
            None
        };

        if let Some((ore_name, units, volume_m3, distance)) = parsed {
            if !volume_m3.is_finite() || volume_m3 < 0.0 {
                continue;
            }
            let cycles_needed = volume_m3 / throughput_per_cycle;
            let cycles_ceil = cycles_needed.ceil().max(1.0) as u64;
            report.total_m3 += volume_m3;
            report.rocks.push(SurveyRock {
                ore_name,
                units,
                volume_m3,
                distance,
                cycles_needed,
                cycles_ceil,
            });
        }
    }

    let total_secs = if report.m3_per_hour > 0.0 {
        (report.total_m3 / report.m3_per_hour) * 3600.0
    } else {
        0.0
    };
    let clean_secs = if total_secs.is_finite() && total_secs >= 0.0 {
        total_secs
    } else {
        0.0
    };
    report.estimated_minutes = clean_secs / 60.0;
    let total_rounded = clean_secs.round() as u64;
    let mins = total_rounded / 60;
    let secs = total_rounded % 60;
    report.clear_time_formatted = format!("{}m {}s", mins, secs);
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
    pub total_value_isk: String,
    pub high_slots: Vec<String>,
    pub med_slots: Vec<String>,
    pub low_slots: Vec<String>,
    pub rig_slots: Vec<String>,
    pub subsystems: Vec<String>,
    pub drones: Vec<String>,
    pub cargo: Vec<String>,
    pub eft_export: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KmSection {
    None,
    Auto,
    High,
    Med,
    Low,
    Rig,
    Subsystem,
    Drone,
    Cargo,
}

pub fn parse_killmail(raw_text: &str) -> KillmailReport {
    let raw_text = cap_utf8(raw_text, MAX_UTIL_INPUT_BYTES);
    let mods = modules_data();
    let mut km = KillmailReport::default();
    let mut section = KmSection::None;

    for line in raw_text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }

        if let Some(rest) = t
            .strip_prefix("Victim:")
            .or_else(|| t.strip_prefix("Character:"))
        {
            km.victim = rest.trim().to_string();
            continue;
        }
        if let Some(rest) = t
            .strip_prefix("Destroyed:")
            .or_else(|| t.strip_prefix("Ship:"))
        {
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
        if let Some(rest) = t
            .strip_prefix("Total Value:")
            .or_else(|| t.strip_prefix("Value:"))
        {
            km.total_value_isk = rest.trim().to_string();
            continue;
        }

        // Standard EVE Killmail headers AND zKillboard section headers
        if starts_with_ascii_ci(t, "destroyed items:") || starts_with_ascii_ci(t, "dropped items:")
        {
            section = KmSection::Auto;
            continue;
        }
        if starts_with_ascii_ci(t, "high power")
            || starts_with_ascii_ci(t, "[high")
            || t.eq_ignore_ascii_case("high slots")
        {
            section = KmSection::High;
            continue;
        }
        if starts_with_ascii_ci(t, "medium power")
            || starts_with_ascii_ci(t, "[med")
            || t.eq_ignore_ascii_case("medium slots")
        {
            section = KmSection::Med;
            continue;
        }
        if starts_with_ascii_ci(t, "low power")
            || starts_with_ascii_ci(t, "[low")
            || t.eq_ignore_ascii_case("low slots")
        {
            section = KmSection::Low;
            continue;
        }
        if starts_with_ascii_ci(t, "rig slot")
            || starts_with_ascii_ci(t, "[rig")
            || t.eq_ignore_ascii_case("rigs")
        {
            section = KmSection::Rig;
            continue;
        }
        if starts_with_ascii_ci(t, "subsystem") || starts_with_ascii_ci(t, "[subsystem") {
            section = KmSection::Subsystem;
            continue;
        }
        if starts_with_ascii_ci(t, "drone bay")
            || starts_with_ascii_ci(t, "[drone")
            || t.eq_ignore_ascii_case("drones")
        {
            section = KmSection::Drone;
            continue;
        }
        if starts_with_ascii_ci(t, "cargo")
            || starts_with_ascii_ci(t, "[cargo")
            || starts_with_ascii_ci(t, "fleet hangar")
        {
            section = KmSection::Cargo;
            continue;
        }

        if section == KmSection::None {
            continue;
        }

        let is_cargo = t.contains("(Cargo)");
        let is_drone = t.contains("(Drone Bay)");
        let base = t
            .split(", Qty:")
            .next()
            .unwrap_or(t)
            .split('\t')
            .next()
            .unwrap_or(t);
        let clean = if is_cargo || is_drone {
            base.replace("(Cargo)", "")
                .replace("(Drone Bay)", "")
                .trim()
                .to_string()
        } else {
            base.trim().to_string()
        };

        if clean.is_empty() {
            continue;
        }
        if is_cargo || section == KmSection::Cargo {
            km.cargo.push(clean);
            continue;
        }
        if is_drone || section == KmSection::Drone {
            km.drones.push(clean);
            continue;
        }

        match section {
            KmSection::High => km.high_slots.push(clean),
            KmSection::Med => km.med_slots.push(clean),
            KmSection::Low => km.low_slots.push(clean),
            KmSection::Rig => km.rig_slots.push(clean),
            KmSection::Subsystem => km.subsystems.push(clean),
            KmSection::Auto => {
                if let Some((canon, mod_info)) = mods.lookup_module_exact(&clean) {
                    if mod_info.slot.eq_ignore_ascii_case("high") {
                        km.high_slots.push(canon.to_string());
                    } else if mod_info.slot.eq_ignore_ascii_case("med")
                        || mod_info.slot.eq_ignore_ascii_case("medium")
                        || mod_info.slot.eq_ignore_ascii_case("mid")
                    {
                        km.med_slots.push(canon.to_string());
                    } else if mod_info.slot.eq_ignore_ascii_case("low") {
                        km.low_slots.push(canon.to_string());
                    } else if mod_info.slot.eq_ignore_ascii_case("rig") {
                        km.rig_slots.push(canon.to_string());
                    } else if mod_info.slot.eq_ignore_ascii_case("subsystem") {
                        km.subsystems.push(canon.to_string());
                    } else {
                        km.cargo.push(canon.to_string());
                    }
                } else {
                    km.cargo.push(clean);
                }
            }
            KmSection::None | KmSection::Drone | KmSection::Cargo => {}
        }
    }

    if !km.ship_hull.is_empty() {
        let mut eft = format!("[{}, {}'s Killmail Fit]\n\n", km.ship_hull, km.victim);
        if km.low_slots.is_empty() {
            eft.push_str("[Empty Low slot]\n");
        } else {
            for m in &km.low_slots {
                eft.push_str(m);
                eft.push('\n');
            }
        }
        eft.push('\n');
        if km.med_slots.is_empty() {
            eft.push_str("[Empty Med slot]\n");
        } else {
            for m in &km.med_slots {
                eft.push_str(m);
                eft.push('\n');
            }
        }
        eft.push('\n');
        if km.high_slots.is_empty() {
            eft.push_str("[Empty High slot]\n");
        } else {
            for m in &km.high_slots {
                eft.push_str(m);
                eft.push('\n');
            }
        }
        eft.push('\n');
        if km.rig_slots.is_empty() {
            eft.push_str("[Empty Rig slot]\n");
        } else {
            for m in &km.rig_slots {
                eft.push_str(m);
                eft.push('\n');
            }
        }
        if !km.subsystems.is_empty() {
            eft.push('\n');
            for s in &km.subsystems {
                eft.push_str(s);
                eft.push('\n');
            }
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
// 5. Planetary Industry (PI) Recursive Calculator
// ============================================================================

#[derive(Debug, Clone)]
pub struct PiDemandRow {
    pub commodity: String,
    pub tier: String,
    pub units_per_product: f64,
    pub daily_units_needed: u64,
    pub daily_volume_m3: f64,
}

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
    pub intermediate_demands: Vec<PiDemandRow>,
    pub raw_p0_demands: Vec<PiDemandRow>,
}

pub fn list_pi_commodities_slice() -> &'static [(String, String)] {
    static PI_COMMODITIES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    PI_COMMODITIES.get_or_init(|| {
        let pi = pi_data();
        let mut out = Vec::with_capacity(
            pi.p4_recipes.len() + pi.p3_recipes.len() + pi.p2_recipes.len() + pi.p1_to_p0_map.len(),
        );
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
        out.shrink_to_fit();
        out
    })
}

pub fn list_pi_commodities() -> Vec<(String, String)> {
    list_pi_commodities_slice().to_vec()
}

pub fn calculate_pi(commodity: &str, units: u64, poco_tax_pct: f64) -> PiCalculation {
    let pi = pi_data();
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

    // Recursively accumulate exact per-product unit ratios down to P0:
    // EVE PI ratios: P4<-P3 (6:1), P3<-P2 (10:3 ≈ 3.333 or 2:1 simplified), P2<-P1 (40:5 = 8), P1<-P0 (3000:20 = 150)
    // Match Python `pi_calculator.py` ratios (P2-P4 = 2 units per input; P1 = 3000 P0 per 20 P1 = 150 P0/unit).
    let mut inter_map: BTreeMap<(String, String), f64> = BTreeMap::new();
    let mut raw_map: BTreeMap<String, f64> = BTreeMap::new();

    fn walk_pi(
        pi: &PiDataset,
        name: &str,
        mult: f64,
        depth: usize,
        inter: &mut BTreeMap<(String, String), f64>,
        raw: &mut BTreeMap<String, f64>,
    ) {
        if depth > 16 {
            *raw.entry(name.to_string()).or_insert(0.0) += mult;
            return;
        }
        let is_root = depth == 0;
        if let Some(ins) = pi.p4_recipes.get(name) {
            if !is_root {
                *inter
                    .entry((name.to_string(), "P4".to_string()))
                    .or_insert(0.0) += mult;
            }
            for child in ins {
                walk_pi(pi, child, mult * 2.0, depth + 1, inter, raw);
            }
        } else if let Some(ins) = pi.p3_recipes.get(name) {
            if !is_root {
                *inter
                    .entry((name.to_string(), "P3".to_string()))
                    .or_insert(0.0) += mult;
            }
            for child in ins {
                walk_pi(pi, child, mult * 2.0, depth + 1, inter, raw);
            }
        } else if let Some(ins) = pi.p2_recipes.get(name) {
            if !is_root {
                *inter
                    .entry((name.to_string(), "P2".to_string()))
                    .or_insert(0.0) += mult;
            }
            for child in ins {
                walk_pi(pi, child, mult * 2.0, depth + 1, inter, raw);
            }
        } else if let Some(p0) = pi.p1_to_p0_map.get(name) {
            if !is_root {
                *inter
                    .entry((name.to_string(), "P1".to_string()))
                    .or_insert(0.0) += mult;
            }
            *raw.entry(p0.clone()).or_insert(0.0) += mult * 150.0;
        } else {
            *raw.entry(name.to_string()).or_insert(0.0) += mult;
        }
    }
    walk_pi(pi, commodity, 1.0, 0, &mut inter_map, &mut raw_map);

    let safe_daily = |per_prod: f64| -> u64 {
        let v = (per_prod * units as f64).ceil();
        if v.is_finite() && v >= 0.0 {
            v as u64
        } else {
            0
        }
    };

    let intermediate_demands: Vec<PiDemandRow> = inter_map
        .into_iter()
        .map(|((name, t), per_prod)| {
            let daily = safe_daily(per_prod);
            let vol = *pi.tier_volumes_m3.get(t.as_str()).unwrap_or(&1.0);
            PiDemandRow {
                commodity: name,
                tier: t,
                units_per_product: per_prod,
                daily_units_needed: daily,
                daily_volume_m3: daily as f64 * vol,
            }
        })
        .collect();

    let p0_vol = *pi.tier_volumes_m3.get("P0").unwrap_or(&0.01);
    let raw_p0_inputs: Vec<String> = raw_map.keys().cloned().collect();
    let raw_p0_demands: Vec<PiDemandRow> = raw_map
        .into_iter()
        .map(|(name, per_prod)| {
            let daily = safe_daily(per_prod);
            PiDemandRow {
                commodity: name,
                tier: "P0".to_string(),
                units_per_product: per_prod,
                daily_units_needed: daily,
                daily_volume_m3: daily as f64 * p0_vol,
            }
        })
        .collect();

    let unit_vol = *pi.tier_volumes_m3.get(tier).unwrap_or(&1.0);
    let base_price = *pi.export_base_prices.get(tier).unwrap_or(&0.0);
    let clean_tax = if poco_tax_pct.is_finite() {
        poco_tax_pct
    } else {
        0.0
    };
    let tax_rate = (clean_tax / 100.0).clamp(0.0, 1.0);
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
        raw_p0_inputs,
        intermediate_demands,
        raw_p0_demands,
    }
}
