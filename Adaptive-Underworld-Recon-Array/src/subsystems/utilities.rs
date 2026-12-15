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

use crate::core::eve_data::{
    EveData, MarketIndex, ModulesIndex, PiDataset, eve_data, market_data, modules_data, pi_data,
};
use crate::core::input_safety::{parse_float_safe, parse_u64_safe};
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Maximum clipboard input size (2 MiB) accepted by utility parsers.
const MAX_UTIL_INPUT_BYTES: usize = 2 * 1024 * 1024;

/// Truncates `s` to at most `max_bytes` on a valid UTF-8 character boundary.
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

/// Returns `true` if `haystack` contains `needle_lower` using ASCII case-insensitive matching.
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

/// Returns `true` if `haystack` starts with `prefix_lower` using ASCII case-insensitive matching.
#[inline]
fn starts_with_ascii_ci(haystack: &str, prefix_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let pb = prefix_lower.as_bytes();
    hb.len() >= pb.len() && hb[..pb.len()].eq_ignore_ascii_case(pb)
}

/// Strips a trailing `m3` / `M3` / `m³` / `M³` unit suffix and trims surrounding whitespace.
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

/// Valuation result for a single parsed cargo or loot line item.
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

/// Aggregated cargo valuation report with total ISK, volume, and hauler recommendation.
#[derive(Debug, Clone, Default)]
pub struct ValuationReport {
    pub items: Vec<AppraisedItem>,
    pub total_isk: f64,
    pub total_m3: f64,
    pub recommended_hauler: String,
    pub unpriced_count: usize,
}

/// Intermediate representation of a single parsed cargo clipboard line before pricing.
struct ParsedCargoLine {
    name: String,
    quantity: u64,
    explicit_m3: Option<f64>,
    category: String,
}

/// Compiled regular expressions used for unstructured cargo line parsing.
struct CargoLineRegexes {
    lead_x: Regex,
    lead_bare: Regex,
    caliber: Regex,
    qty_suffix: Regex,
}

/// Returns lazily compiled regular expressions for parsing unstructured cargo lines.
fn cargo_line_regexes() -> &'static CargoLineRegexes {
    static REGEXES: OnceLock<CargoLineRegexes> = OnceLock::new();
    REGEXES.get_or_init(|| CargoLineRegexes {
        lead_x: Regex::new(r"^([\d,.\s]+?)\s*[xX*]\s+(.+)$").expect("valid static regex"),
        lead_bare: Regex::new(r"^([\d,.]+)\s+(.+)$").expect("valid static regex"),
        caliber: Regex::new(r"(?i)^(?:mm|mn|gj|km|m3|w|kw|mw)\b").expect("valid static regex"),
        qty_suffix: Regex::new(r"(?i)^(.+?),\s*qty:\s*([\d,.]+)(?:\s*\([^)]*\))*\s*$")
            .expect("valid static regex"),
    })
}

/// First-column labels indicating a non-item header or summary row in cargo tables.
const VALUATION_HEADER_COL0: &[&str] = &["name", "item", "type", "total", "subtotal"];

/// Second-column labels indicating a non-item header row in cargo tables.
const VALUATION_HEADER_COL1: &[&str] = &["quantity", "qty", "count"];

/// Returns `true` if a cargo table line is a comment, header, or summary row.
fn is_valuation_header(cols: &[&str], trimmed: &str) -> bool {
    if trimmed.starts_with('#') {
        return true;
    }
    let c0 = cols.first().copied().unwrap_or("");
    let c1 = cols.get(1).copied().unwrap_or("");
    VALUATION_HEADER_COL0
        .iter()
        .any(|h| c0.eq_ignore_ascii_case(h))
        || VALUATION_HEADER_COL1
            .iter()
            .any(|h| c1.eq_ignore_ascii_case(h))
}

/// Returns bulk-cargo haulers sorted ascending by capacity, excluding the Bowhead SMA hull.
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

/// Parses a tab-delimited cargo row (`cols.len() >= 2`) into a [`ParsedCargoLine`].
fn parse_tabbed_cargo_line(cols: &[&str]) -> ParsedCargoLine {
    let name = cols[0].to_string();
    let quantity = parse_u64_safe(cols[1]).unwrap_or(1).max(1);
    let mut category = String::new();
    let mut explicit_m3 = None;

    for (idx, &col) in cols.iter().enumerate().skip(2) {
        if contains_ascii_ci(col, "m3") || col.contains("m³") {
            let stripped = strip_volume_suffix(col);
            if let Some(v) = parse_float_safe(stripped)
                && v.is_finite()
                && v >= 0.0
            {
                explicit_m3 = Some(v);
            }
        } else if idx == 2 && !col.is_empty() && !contains_ascii_ci(col, "isk") {
            category = col.to_string();
        }
    }

    ParsedCargoLine {
        name,
        quantity,
        explicit_m3,
        category,
    }
}

/// Parses a non-tabbed cargo line supporting leading (`10x Item`, `10 Item`) and trailing (`Item x10`, `Item 10`) quantities.
fn parse_unstructured_cargo_line(trimmed: &str) -> ParsedCargoLine {
    let rx = cargo_line_regexes();
    if let Some(cap) = rx.qty_suffix.captures(trimmed) {
        let name = cap[1].trim();
        if !name.is_empty()
            && let Some(q) = parse_u64_safe(&cap[2])
        {
            return ParsedCargoLine {
                name: name.to_string(),
                quantity: q.max(1),
                explicit_m3: None,
                category: String::new(),
            };
        }
    }
    let (name, quantity) = if let Some(cap) = rx.lead_x.captures(trimmed) {
        let q = parse_u64_safe(&cap[1]).unwrap_or(1).max(1);
        (cap[2].trim().to_string(), q)
    } else if let Some(cap) = rx.lead_bare.captures(trimmed) {
        let rest = cap[2].trim();
        if rx.caliber.is_match(rest) {
            (trimmed.to_string(), 1)
        } else {
            let q = parse_u64_safe(&cap[1]).unwrap_or(1).max(1);
            (rest.to_string(), q)
        }
    } else {
        // Trailing quantity ("Item Name x10" or "Item Name 10")
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if let Some((&last, init)) = parts.split_last()
            && !init.is_empty()
            && let Some(q) = parse_u64_safe(last.trim_start_matches(['x', 'X', '*']))
        {
            (init.join(" "), q.max(1))
        } else {
            (trimmed.to_string(), 1)
        }
    };

    ParsedCargoLine {
        name,
        quantity,
        explicit_m3: None,
        category: String::new(),
    }
}

/// Parses a single clipboard line into a [`ParsedCargoLine`], returning `None` for comments, blanks, and headers.
fn parse_cargo_line<'a>(line: &'a str, cols: &mut Vec<&'a str>) -> Option<ParsedCargoLine> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    cols.clear();
    if trimmed.contains('\t') {
        cols.extend(trimmed.split('\t').map(str::trim));
    } else {
        cols.push(trimmed);
    }
    if is_valuation_header(cols, trimmed) {
        return None;
    }

    if cols.len() >= 2 {
        Some(parse_tabbed_cargo_line(cols))
    } else {
        Some(parse_unstructured_cargo_line(trimmed))
    }
}

/// Returns `category` if non-empty, otherwise allocates `fallback`.
#[inline]
fn category_or_default(category: String, fallback: &str) -> String {
    if category.is_empty() {
        fallback.to_string()
    } else {
        category
    }
}

/// Looks up pricing and volume for a single [`ParsedCargoLine`] and produces an [`AppraisedItem`].
fn appraise_single_item(
    item: ParsedCargoLine,
    data: &EveData,
    market: &MarketIndex,
    use_tier_fallback: bool,
) -> AppraisedItem {
    let cat_hint = (!item.category.is_empty()).then_some(item.category.as_str());
    let qty_f64 = item.quantity as f64;

    if let Some((canon, price, indexed_m3)) = market.lookup_item_price(&item.name) {
        let total_isk = price * qty_f64;
        let total_m3 = item.explicit_m3.unwrap_or_else(|| {
            // Prefer heuristic volume over placeholder 1.0 m³ from flat JSON prices
            let unit_m3 = if (indexed_m3 - 1.0).abs() < 1e-6 {
                data.estimate_item_volume_m3(&item.name, cat_hint)
            } else {
                indexed_m3
            };
            unit_m3 * qty_f64
        });
        return AppraisedItem {
            name: canon.to_string(),
            category: category_or_default(item.category, "SDE Market"),
            quantity: item.quantity,
            unit_price_isk: price,
            total_isk,
            total_m3,
            priced: true,
            estimated_tier: false,
        };
    }

    let total_m3 = item
        .explicit_m3
        .unwrap_or_else(|| data.estimate_item_volume_m3(&item.name, cat_hint) * qty_f64);
    if use_tier_fallback {
        let est_price = EveData::estimate_tier_fallback_price(&item.name);
        AppraisedItem {
            name: item.name,
            category: category_or_default(item.category, "Tier Estimate"),
            quantity: item.quantity,
            unit_price_isk: est_price,
            total_isk: est_price * qty_f64,
            total_m3,
            priced: true,
            estimated_tier: true,
        }
    } else {
        AppraisedItem {
            name: item.name,
            category: category_or_default(item.category, "Unknown"),
            quantity: item.quantity,
            unit_price_isk: 0.0,
            total_isk: 0.0,
            total_m3,
            priced: false,
            estimated_tier: false,
        }
    }
}

/// Recommends the smallest bulk-cargo hauler fitting `total_m3`, or multi-trip freighter sizing.
fn recommend_hauler(total_m3: f64) -> String {
    let haulers = sorted_haulers();
    haulers
        .iter()
        .find(|(_, cap)| *cap >= total_m3)
        .map(|(name, cap)| format!("{} ({:.0} m³)", name, cap))
        .unwrap_or_else(|| {
            let max_cap = haulers
                .last()
                .map(|(_, c)| *c)
                .unwrap_or(880_000.0)
                .max(1.0);
            let trips = (total_m3 / max_cap).ceil() as u64;
            format!(
                "Standard Freighter ({:.0} m³) — {} trips needed",
                max_cap, trips
            )
        })
}

/// Appraises pasted cargo or loot text using strict offline SDE market prices without tier fallback.
pub fn appraise_cargo(raw_text: &str) -> ValuationReport {
    appraise_cargo_with_options(raw_text, false)
}

/// Appraises pasted cargo or loot text, optionally estimating unknown items via tier fallback pricing.
pub fn appraise_cargo_with_options(raw_text: &str, use_tier_fallback: bool) -> ValuationReport {
    let raw_text = cap_utf8(raw_text, MAX_UTIL_INPUT_BYTES);
    let data = eve_data();
    let market = market_data();
    let mut report = ValuationReport::default();
    let mut cols: Vec<&str> = Vec::with_capacity(8);

    for line in raw_text.lines() {
        let Some(parsed) = parse_cargo_line(line, &mut cols) else {
            continue;
        };
        let appraised = appraise_single_item(parsed, data, market, use_tier_fallback);
        report.total_isk += appraised.total_isk;
        report.total_m3 += appraised.total_m3;
        if !appraised.priced {
            report.unpriced_count += 1;
        }
        report.items.push(appraised);
    }

    report.recommended_hauler = recommend_hauler(report.total_m3);
    report
}

// ============================================================================
// 2. Reprocessing & Refining
// ============================================================================

/// Detailed ore reprocessing breakdown comparing refined mineral value against raw ore cost.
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

/// Resolves the unit market price for raw or compressed ore without double-scaling compressed entries.
fn resolve_raw_ore_unit_price(
    market: &MarketIndex,
    ore_name: &str,
    canon: &str,
    is_compressed: bool,
) -> f64 {
    if let Some((matched, price, _)) = market.lookup_item_price(ore_name) {
        let trimmed_m = matched.trim_start();
        if is_compressed
            && !starts_with_ascii_ci(trimmed_m, "compressed ")
            && !starts_with_ascii_ci(trimmed_m, "batch compressed ")
        {
            price * 100.0
        } else {
            price
        }
    } else if let Some((_, price, _)) = market.lookup_item_price(canon) {
        if is_compressed { price * 100.0 } else { price }
    } else {
        0.0
    }
}

/// Calculates mineral yields, taxes, and profit margin for reprocessing `units` of `ore_name`.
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
    let raw_unit_price = resolve_raw_ore_unit_price(market, ore_name, canon, is_compressed);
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

/// Parsed asteroid entry from an EVE Online survey scanner paste.
#[derive(Debug, Clone)]
pub struct SurveyRock {
    pub ore_name: String,
    pub units: u64,
    pub volume_m3: f64,
    pub distance: String,
    pub cycles_needed: f64,
    pub cycles_ceil: u64,
}

/// Aggregated survey scanner report with belt volume, mining throughput, and clear time.
#[derive(Debug, Clone, Default)]
pub struct SurveyScanReport {
    pub rocks: Vec<SurveyRock>,
    pub total_m3: f64,
    pub estimated_minutes: f64,
    pub clear_time_formatted: String,
    pub m3_per_hour: f64,
}

/// Strips an `Asteroid (...)` wrapper from an ore name when present.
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

/// Converts meter distances (`"12500 m"`) into kilometer strings (`"12.50 km"`), leaving other formats unchanged.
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

/// Strips a trailing case-insensitive `"units"` suffix from a survey quantity column.
fn strip_units_suffix(raw: &str) -> &str {
    let t = raw.trim();
    if t.len() >= 5 && t.as_bytes()[t.len() - 5..].eq_ignore_ascii_case(b"units") {
        t[..t.len() - 5].trim()
    } else {
        t
    }
}

/// Returns `true` if a survey scan line is a tab-delimited column header.
fn is_survey_header(trimmed: &str) -> bool {
    starts_with_ascii_ci(trimmed, "ore\t")
        || starts_with_ascii_ci(trimmed, "name\t")
        || starts_with_ascii_ci(trimmed, "type\t")
}

/// Parses a tab-delimited survey scanner line into `(ore_name, units, volume_m3, distance)`.
fn parse_survey_tab_line<'a>(
    trimmed: &'a str,
    cols: &mut Vec<&'a str>,
) -> Option<(String, u64, f64, String)> {
    cols.clear();
    cols.extend(trimmed.split('\t').map(str::trim));
    if cols.len() < 3 {
        return None;
    }

    let ore_name = clean_asteroid_name(cols[0]);
    let units = parse_u64_safe(strip_units_suffix(cols[1])).unwrap_or(0);
    let vol_str = strip_volume_suffix(cols[2]);
    let volume_m3 = match parse_float_safe(vol_str) {
        Some(v) if v.is_finite() && v >= 0.0 => v,
        Some(_) => return None,
        None if vol_str.is_empty() || vol_str == "-" => units as f64 * 0.1,
        None => return None,
    };
    let distance = normalize_survey_distance(cols.get(3).copied().unwrap_or(""));
    Some((ore_name, units, volume_m3, distance))
}

/// Parses a whitespace-delimited survey scanner line into `(ore_name, units, volume_m3, distance)`.
fn parse_survey_ws_line(trimmed: &str) -> Option<(String, u64, f64, String)> {
    static RE_WS_ROW: OnceLock<Regex> = OnceLock::new();
    let re_ws = RE_WS_ROW.get_or_init(|| {
        Regex::new(r"(?i)^(.+?)\s+([\d,.]+)\s*(?:units)?\s+([\d,.]+)\s*m[3³](?:\s+(.+))?$")
            .expect("valid static regex")
    });

    let cap = re_ws.captures(trimmed)?;
    let ore_name = clean_asteroid_name(&cap[1]);
    let units = parse_u64_safe(&cap[2]).unwrap_or(0);
    let volume_m3 = match parse_float_safe(&cap[3]) {
        Some(v) if v.is_finite() && v >= 0.0 => v,
        Some(_) => return None,
        None => units as f64 * 0.1,
    };
    let distance = normalize_survey_distance(cap.get(4).map(|m| m.as_str()).unwrap_or(""));
    Some((ore_name, units, volume_m3, distance))
}

/// Computes estimated clear minutes and a formatted `"Xm Ys"` string from total volume and hourly rate.
fn format_clear_time(total_m3: f64, m3_per_hour: f64) -> (f64, String) {
    let total_secs = if m3_per_hour > 0.0 {
        (total_m3 / m3_per_hour) * 3600.0
    } else {
        0.0
    };
    let clean_secs = if total_secs.is_finite() && total_secs >= 0.0 {
        total_secs
    } else {
        0.0
    };
    let total_rounded = clean_secs.round() as u64;
    let formatted = format!("{}m {}s", total_rounded / 60, total_rounded % 60);
    (clean_secs / 60.0, formatted)
}

/// Parses an EVE Online survey scanner paste and computes per-rock cycle counts and total clear time.
pub fn parse_survey_scan(
    raw_text: &str,
    laser_m3_per_cycle: f64,
    cycle_seconds: f64,
    laser_count: usize,
) -> SurveyScanReport {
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
        if trimmed.is_empty() || trimmed.starts_with('#') || is_survey_header(trimmed) {
            continue;
        }
        let parsed = if trimmed.contains('\t') {
            parse_survey_tab_line(trimmed, &mut cols)
        } else {
            parse_survey_ws_line(trimmed)
        };
        if let Some((ore_name, units, volume_m3, distance)) = parsed
            && volume_m3.is_finite()
            && volume_m3 >= 0.0
        {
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

    let (estimated_minutes, clear_time_formatted) =
        format_clear_time(report.total_m3, report.m3_per_hour);
    report.estimated_minutes = estimated_minutes;
    report.clear_time_formatted = clear_time_formatted;
    report
}

// ============================================================================
// 4. Killmail Importer & EFT Exporter
// ============================================================================

/// Structured killmail report with extracted metadata, slot lists, and EFT fit export.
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

/// Active item section while scanning a standard EVE killmail or zKillboard paste.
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

/// Normalized item extracted from a single killmail item line.
struct ParsedKmItem {
    qty: usize,
    name: String,
    is_cargo: bool,
    is_drone: bool,
}

/// Prefix rules mapping killmail and zKillboard section headers to [`KmSection`].
const KM_SECTION_PREFIXES: &[(&str, KmSection)] = &[
    ("destroyed items:", KmSection::Auto),
    ("dropped items:", KmSection::Auto),
    ("high power", KmSection::High),
    ("[high", KmSection::High),
    ("medium power", KmSection::Med),
    ("[med", KmSection::Med),
    ("low power", KmSection::Low),
    ("[low", KmSection::Low),
    ("rig slot", KmSection::Rig),
    ("[rig", KmSection::Rig),
    ("subsystem", KmSection::Subsystem),
    ("[subsystem", KmSection::Subsystem),
    ("drone bay", KmSection::Drone),
    ("[drone", KmSection::Drone),
    ("cargo", KmSection::Cargo),
    ("[cargo", KmSection::Cargo),
    ("fleet hangar", KmSection::Cargo),
];

/// Exact-match rules mapping short zKillboard section labels to [`KmSection`].
const KM_SECTION_EXACT: &[(&str, KmSection)] = &[
    ("high slots", KmSection::High),
    ("medium slots", KmSection::Med),
    ("low slots", KmSection::Low),
    ("rigs", KmSection::Rig),
    ("drones", KmSection::Drone),
];

/// Parses a killmail metadata header line into `km`, returning `true` if the line matched a header.
fn try_parse_km_header(line: &str, km: &mut KillmailReport) -> bool {
    if let Some(rest) = line
        .strip_prefix("Victim:")
        .or_else(|| line.strip_prefix("Character:"))
    {
        km.victim = rest.trim().to_string();
        return true;
    }
    if let Some(rest) = line
        .strip_prefix("Destroyed:")
        .or_else(|| line.strip_prefix("Ship:"))
    {
        km.ship_hull = rest.trim().to_string();
        return true;
    }
    if let Some(rest) = line.strip_prefix("System:") {
        km.system = rest.trim().to_string();
        return true;
    }
    if let Some(rest) = line.strip_prefix("Damage Taken:") {
        km.total_damage = rest.trim().to_string();
        return true;
    }
    if let Some(rest) = line
        .strip_prefix("Total Value:")
        .or_else(|| line.strip_prefix("Value:"))
    {
        km.total_value_isk = rest.trim().to_string();
        return true;
    }
    false
}

/// Classifies a killmail or zKillboard section header line into its corresponding [`KmSection`].
fn classify_km_section(line: &str) -> Option<KmSection> {
    if let Some(&(_, section)) = KM_SECTION_PREFIXES
        .iter()
        .find(|&&(prefix, _)| starts_with_ascii_ci(line, prefix))
    {
        return Some(section);
    }
    KM_SECTION_EXACT
        .iter()
        .find(|&&(exact, _)| line.eq_ignore_ascii_case(exact))
        .map(|&(_, section)| section)
}

/// Parses a killmail item line, stripping quantities, tab columns, and `(Cargo)`/`(Drone Bay)` tags.
fn parse_km_item_line(line: &str) -> Option<ParsedKmItem> {
    let is_cargo = line.contains("(Cargo)");
    let is_drone = line.contains("(Drone Bay)");
    let (base, count) = line
        .split_once(", Qty:")
        .or_else(|| line.split_once('\t'))
        .or_else(|| {
            line.rsplit_once("  ")
                .filter(|(_, q)| q.trim().parse::<usize>().is_ok())
        })
        .unwrap_or((line, ""));
    let qty = count
        .split_whitespace()
        .next()
        .and_then(|q| q.replace(',', "").parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let name = if is_cargo || is_drone {
        base.replace("(Cargo)", "")
            .replace("(Drone Bay)", "")
            .trim()
            .to_string()
    } else {
        base.trim().to_string()
    };
    if name.is_empty() {
        return None;
    }
    Some(ParsedKmItem {
        qty,
        name,
        is_cargo,
        is_drone,
    })
}

/// Routes an auto-classified killmail item to its slot list via exact SDE module lookup.
fn assign_auto_km_slot(name: String, qty: usize, mods: &ModulesIndex, km: &mut KillmailReport) {
    let Some((canon, mod_info)) = mods.lookup_module_exact(&name) else {
        km.cargo.push(name);
        return;
    };
    let canon_name = canon.to_string();
    if mod_info.slot.eq_ignore_ascii_case("high") {
        push_km_modules(&mut km.high_slots, canon_name, qty);
    } else if mod_info.slot.eq_ignore_ascii_case("med")
        || mod_info.slot.eq_ignore_ascii_case("medium")
        || mod_info.slot.eq_ignore_ascii_case("mid")
    {
        push_km_modules(&mut km.med_slots, canon_name, qty);
    } else if mod_info.slot.eq_ignore_ascii_case("low") {
        push_km_modules(&mut km.low_slots, canon_name, qty);
    } else if mod_info.slot.eq_ignore_ascii_case("rig") {
        push_km_modules(&mut km.rig_slots, canon_name, qty);
    } else if mod_info.slot.eq_ignore_ascii_case("subsystem") {
        push_km_modules(&mut km.subsystems, canon_name, qty);
    } else {
        km.cargo.push(canon_name);
    }
}

/// EFT uses one line per fitted module. Bound expansion of untrusted clipboard counts.
fn push_km_modules(slots: &mut Vec<String>, name: String, qty: usize) {
    let copies = if qty <= 8 { qty } else { 1 };
    slots.extend(std::iter::repeat_n(name, copies));
}

/// Assigns a parsed killmail item to the appropriate slot, drone, or cargo vector on `km`.
fn assign_km_item_slot(
    item: ParsedKmItem,
    section: KmSection,
    mods: &ModulesIndex,
    km: &mut KillmailReport,
) {
    if item.is_cargo || section == KmSection::Cargo {
        km.cargo.push(item.name);
        return;
    }
    if item.is_drone || section == KmSection::Drone {
        km.drones.push(if item.qty > 1 {
            format!("{} x{}", item.name, item.qty)
        } else {
            item.name
        });
        return;
    }
    match section {
        KmSection::High => push_km_modules(&mut km.high_slots, item.name, item.qty),
        KmSection::Med => push_km_modules(&mut km.med_slots, item.name, item.qty),
        KmSection::Low => push_km_modules(&mut km.low_slots, item.name, item.qty),
        KmSection::Rig => push_km_modules(&mut km.rig_slots, item.name, item.qty),
        KmSection::Subsystem => push_km_modules(&mut km.subsystems, item.name, item.qty),
        KmSection::Auto => assign_auto_km_slot(item.name, item.qty, mods, km),
        KmSection::None | KmSection::Drone | KmSection::Cargo => {}
    }
}

/// Appends an EFT slot section (or its `[Empty ... slot]` placeholder when empty) to `out`.
fn push_eft_slot_block(out: &mut String, slots: &[String], empty_placeholder: &str) {
    if slots.is_empty() {
        out.push_str(empty_placeholder);
        out.push('\n');
    } else {
        for item in slots {
            out.push_str(item);
            out.push('\n');
        }
    }
}

/// Formats a parsed [`KillmailReport`] into an EFT-compatible fitting block, or `""` if no ship hull was found.
fn build_km_eft_export(km: &KillmailReport) -> String {
    if km.ship_hull.is_empty() {
        return String::new();
    }
    let mut eft = format!("[{}, {}'s Killmail Fit]\n\n", km.ship_hull, km.victim);
    push_eft_slot_block(&mut eft, &km.low_slots, "[Empty Low slot]");
    eft.push('\n');
    push_eft_slot_block(&mut eft, &km.med_slots, "[Empty Med slot]");
    eft.push('\n');
    push_eft_slot_block(&mut eft, &km.high_slots, "[Empty High slot]");
    eft.push('\n');
    push_eft_slot_block(&mut eft, &km.rig_slots, "[Empty Rig slot]");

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
    eft
}

/// Parses a standard EVE killmail or zKillboard text paste and generates an EFT fitting export.
pub fn parse_killmail(raw_text: &str) -> KillmailReport {
    let raw_text = cap_utf8(raw_text, MAX_UTIL_INPUT_BYTES);
    let mods = modules_data();
    let mut km = KillmailReport::default();
    let mut section = KmSection::None;

    for line in raw_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || try_parse_km_header(trimmed, &mut km) {
            continue;
        }
        if let Some(next_section) = classify_km_section(trimmed) {
            section = next_section;
            continue;
        }
        if section == KmSection::None {
            continue;
        }
        if let Some(item) = parse_km_item_line(trimmed) {
            assign_km_item_slot(item, section, mods, &mut km);
        }
    }

    km.eft_export = build_km_eft_export(&km);
    km
}

// ============================================================================
// 5. Planetary Industry (PI) Recursive Calculator
// ============================================================================

/// Single intermediate or raw P0 demand entry in a Planetary Industry supply tree.
#[derive(Debug, Clone)]
pub struct PiDemandRow {
    pub commodity: String,
    pub tier: String,
    pub units_per_product: f64,
    pub daily_units_needed: u64,
    pub daily_volume_m3: f64,
}

/// Complete Planetary Industry calculation result including POCO taxes and recursive input demands.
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

/// Accumulator maps for recursive Planetary Industry dependency tree traversal.
#[derive(Default)]
struct PiWalkAcc {
    inter: BTreeMap<(String, String), f64>,
    raw: BTreeMap<String, f64>,
}

/// Returns a cached, tier-then-name sorted slice of all P1–P4 PI commodities as `(name, tier)`.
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

/// Returns an owned list of all P1–P4 PI commodities as `(name, tier)`.
pub fn list_pi_commodities() -> Vec<(String, String)> {
    list_pi_commodities_slice().to_vec()
}

/// Resolves the PI tier (`"P0"`–`"P4"`) and direct recipe inputs for `commodity`.
fn lookup_pi_recipe(pi: &PiDataset, commodity: &str) -> (&'static str, Vec<String>) {
    if let Some(ins) = pi.p4_recipes.get(commodity) {
        ("P4", ins.clone())
    } else if let Some(ins) = pi.p3_recipes.get(commodity) {
        ("P3", ins.clone())
    } else if let Some(ins) = pi.p2_recipes.get(commodity) {
        ("P2", ins.clone())
    } else if let Some(p0) = pi.p1_to_p0_map.get(commodity) {
        ("P1", vec![p0.clone()])
    } else {
        ("P0", Vec::new())
    }
}

/// Recursively accumulates per-product intermediate and raw P0 unit ratios down the PI schematic tree.
fn walk_pi_tree(pi: &PiDataset, name: &str, mult: f64, depth: usize, acc: &mut PiWalkAcc) {
    if depth > 16 {
        *acc.raw.entry(name.to_string()).or_insert(0.0) += mult;
        return;
    }

    let is_root = depth == 0;
    let compound_recipe = pi
        .p4_recipes
        .get(name)
        .map(|ins| ("P4", ins))
        .or_else(|| pi.p3_recipes.get(name).map(|ins| ("P3", ins)))
        .or_else(|| pi.p2_recipes.get(name).map(|ins| ("P2", ins)));

    if let Some((tier, ins)) = compound_recipe {
        if !is_root {
            *acc.inter
                .entry((name.to_string(), tier.to_string()))
                .or_insert(0.0) += mult;
        }
        // Match Python `pi_calculator.py` ratios (P2-P4 = 2 units per input).
        for child in ins {
            walk_pi_tree(pi, child, mult * 2.0, depth + 1, acc);
        }
    } else if let Some(p0) = pi.p1_to_p0_map.get(name) {
        if !is_root {
            *acc.inter
                .entry((name.to_string(), "P1".to_string()))
                .or_insert(0.0) += mult;
        }
        // P1 = 3000 P0 per 20 P1 = 150 P0/unit.
        *acc.raw.entry(p0.clone()).or_insert(0.0) += mult * 150.0;
    } else {
        *acc.raw.entry(name.to_string()).or_insert(0.0) += mult;
    }
}

/// Computes `ceil(per_prod * units)` safely, returning `0` on non-finite or negative values.
#[inline]
fn safe_daily_units(per_prod: f64, units: u64) -> u64 {
    let v = (per_prod * units as f64).ceil();
    if v.is_finite() && v >= 0.0 {
        v as u64
    } else {
        0
    }
}

/// Converts accumulated PI tree maps into sorted intermediate and raw P0 [`PiDemandRow`] vectors.
fn build_pi_demand_rows(
    pi: &PiDataset,
    acc: PiWalkAcc,
    units: u64,
) -> (Vec<PiDemandRow>, Vec<String>, Vec<PiDemandRow>) {
    let intermediate_demands: Vec<PiDemandRow> = acc
        .inter
        .into_iter()
        .map(|((name, tier), per_prod)| {
            let daily = safe_daily_units(per_prod, units);
            let vol = *pi.tier_volumes_m3.get(tier.as_str()).unwrap_or(&1.0);
            PiDemandRow {
                commodity: name,
                tier,
                units_per_product: per_prod,
                daily_units_needed: daily,
                daily_volume_m3: daily as f64 * vol,
            }
        })
        .collect();

    let p0_vol = *pi.tier_volumes_m3.get("P0").unwrap_or(&0.01);
    let raw_p0_inputs: Vec<String> = acc.raw.keys().cloned().collect();
    let raw_p0_demands: Vec<PiDemandRow> = acc
        .raw
        .into_iter()
        .map(|(name, per_prod)| {
            let daily = safe_daily_units(per_prod, units);
            PiDemandRow {
                commodity: name,
                tier: "P0".to_string(),
                units_per_product: per_prod,
                daily_units_needed: daily,
                daily_volume_m3: daily as f64 * p0_vol,
            }
        })
        .collect();

    (intermediate_demands, raw_p0_inputs, raw_p0_demands)
}

/// Calculates recursive P0–P4 input demands, volumes, and POCO import/export taxes for `units` of `commodity`.
pub fn calculate_pi(commodity: &str, units: u64, poco_tax_pct: f64) -> PiCalculation {
    let pi = pi_data();
    let (tier, direct_inputs) = lookup_pi_recipe(pi, commodity);

    let mut acc = PiWalkAcc::default();
    walk_pi_tree(pi, commodity, 1.0, 0, &mut acc);
    let (intermediate_demands, raw_p0_inputs, raw_p0_demands) =
        build_pi_demand_rows(pi, acc, units);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_killmail_standard_eve_format() {
        let raw = "\
Victim: Capsuleer Alpha
Destroyed: Caracal
System: Jita
Damage Taken: 12,345
Total Value: 45,000,000 ISK

Destroyed items:
Damage Control II
Medium Shield Extender II
Hobgoblin II, Qty: 5 (Drone Bay)
Nanite Repair Paste, Qty: 50 (Cargo)

Dropped items:
Scourge Heavy Missile, Qty: 1000 (Cargo)
";
        let km = parse_killmail(raw);
        assert_eq!(
            (
                km.victim.as_str(),
                km.ship_hull.as_str(),
                km.system.as_str(),
                km.total_damage.as_str(),
                km.total_value_isk.as_str(),
            ),
            (
                "Capsuleer Alpha",
                "Caracal",
                "Jita",
                "12,345",
                "45,000,000 ISK",
            )
        );
        assert_eq!(km.low_slots, vec!["Damage Control II"]);
        assert_eq!(km.med_slots, vec!["Medium Shield Extender II"]);
        assert_eq!(km.drones, vec!["Hobgoblin II x5"]);
        assert_eq!(
            km.cargo,
            vec!["Nanite Repair Paste", "Scourge Heavy Missile"]
        );
        assert!(
            km.eft_export
                .starts_with("[Caracal, Capsuleer Alpha's Killmail Fit]\n\n")
        );
        for expected in [
            "Damage Control II\n",
            "Medium Shield Extender II\n",
            "[Empty High slot]\n",
            "[Empty Rig slot]\n",
            "Hobgoblin II x5\n",
        ] {
            assert!(km.eft_export.contains(expected), "missing {expected:?}");
        }
    }

    #[test]
    fn parse_killmail_zkillboard_sections_and_subsystems() {
        let raw = "\
Character: Tengu Pilot
Ship: Tengu
System: Tama
Value: 650,000,000 ISK

High Power
Heavy Assault Missile Launcher II\t6
Medium Power
10MN Afterburner II
Low Power
Ballistic Control System II
Rig Slot
Medium Hydraulic Bay Thrusters II
Subsystem
Tengu Core - Augmented Graviton Reactor
Drone Bay
Hornet EC-300
Cargo
Scourge Rage Heavy Assault Missile, Qty: 2000
";
        let km = parse_killmail(raw);
        assert_eq!(km.victim, "Tengu Pilot");
        assert_eq!(km.ship_hull, "Tengu");
        assert_eq!(km.high_slots, vec!["Heavy Assault Missile Launcher II"; 6]);
        assert_eq!(km.med_slots, vec!["10MN Afterburner II"]);
        assert_eq!(km.low_slots, vec!["Ballistic Control System II"]);
        assert_eq!(km.rig_slots, vec!["Medium Hydraulic Bay Thrusters II"]);
        assert_eq!(
            km.subsystems,
            vec!["Tengu Core - Augmented Graviton Reactor"]
        );
        assert_eq!(km.drones, vec!["Hornet EC-300"]);
        assert_eq!(km.cargo, vec!["Scourge Rage Heavy Assault Missile"]);
        assert!(
            km.eft_export
                .contains("[Tengu, Tengu Pilot's Killmail Fit]")
        );
        assert!(
            km.eft_export
                .contains("Tengu Core - Augmented Graviton Reactor\n")
        );
        assert!(km.eft_export.contains("Hornet EC-300\n"));
        assert!(!km.eft_export.contains("[Empty "));
    }

    #[test]
    fn killmail_counts_survive_eft_import() {
        let km = parse_killmail(
            "Ship: Caracal\nHigh Power\nRapid Light Missile Launcher II\t5\nMedium Power\nLarge Shield Extender II   2\nDestroyed items:\nBallistic Control System II, Qty: 2\nDrone Bay\nHobgoblin II\t2\nCargo\nTritanium\t500000",
        );
        let fit = crate::subsystems::fitting::parse_eft(&km.eft_export);
        assert_eq!(fit.high_slots.len(), 5);
        assert_eq!(fit.med_slots.len(), 2);
        assert_eq!(fit.low_slots.len(), 2);
        assert_eq!(fit.drones[0].qty, 2);
        assert!(!km.eft_export.contains("Tritanium"));
    }
    #[test]
    fn parse_killmail_without_ship_hull_leaves_eft_empty() {
        let km = parse_killmail("Victim: Nobody\nDestroyed items:\nTritanium (Cargo)\n");
        assert_eq!(km.victim, "Nobody");
        assert!(km.ship_hull.is_empty());
        assert_eq!(km.cargo, vec!["Tritanium"]);
        assert!(km.eft_export.is_empty());
    }

    #[test]
    fn appraise_cargo_tab_delimited_skips_headers_and_reads_explicit_volume() {
        let raw = "\
# Comment line
Name\tQuantity\tGroup\tVolume
Tritanium\t1,000\tMineral\t10 m3
Pyerite\t500\tMineral\t5 m³
";
        let report = appraise_cargo_with_options(raw, false);
        assert_eq!(report.items.len(), 2);
        assert_eq!(report.unpriced_count, 0);
        assert_eq!(report.items[0].quantity, 1000);
        assert!((report.items[0].total_m3 - 10.0).abs() < 1e-6);
        assert_eq!(report.items[0].category, "Mineral");
        assert!(report.items[0].priced);
        assert!(!report.items[0].estimated_tier);
        assert!((report.total_m3 - 15.0).abs() < 1e-6);
        assert!(report.total_isk > 0.0);
        assert!(!report.recommended_hauler.is_empty());
        assert!(!contains_ascii_ci(&report.recommended_hauler, "bowhead"));
    }

    #[test]
    fn appraise_cargo_unstructured_formats_and_caliber_guard() {
        let raw = "\
5x Tritanium
10 Tritanium
Tritanium x20
Tritanium 25
200 mm AutoCannon II
";
        let report = appraise_cargo_with_options(raw, true);
        assert_eq!(report.items.len(), 5);
        assert_eq!(report.items[0].quantity, 5);
        assert_eq!(report.items[1].quantity, 10);
        assert_eq!(report.items[2].quantity, 20);
        assert_eq!(report.items[3].quantity, 25);
        assert_eq!(report.items[4].quantity, 1);
        assert!(report.items[4].name.contains("200 mm"));
    }

    #[test]
    fn appraise_cargo_tier_fallback_vs_strict_unpriced() {
        let raw = "Caldari Navy Nonexistent Prototype Widget\t2\n";

        let strict = appraise_cargo_with_options(raw, false);
        assert_eq!(strict.items.len(), 1);
        assert_eq!(strict.unpriced_count, 1);
        assert!(!strict.items[0].priced);
        assert!(!strict.items[0].estimated_tier);
        assert_eq!(strict.items[0].category, "Unknown");
        assert!((strict.total_isk - 0.0).abs() < 1e-9);

        let fallback = appraise_cargo_with_options(raw, true);
        assert_eq!(fallback.items.len(), 1);
        assert_eq!(fallback.unpriced_count, 0);
        assert!(fallback.items[0].priced);
        assert!(fallback.items[0].estimated_tier);
        assert_eq!(fallback.items[0].category, "Tier Estimate");
        assert!(fallback.total_isk > 0.0);
    }

    #[test]
    fn appraise_cargo_prices_common_snapshot_items() {
        let raw = "\
Scourge Heavy Missile\t100
Hobgoblin II\t5
Mobile Depot\t1
Contaminated Nanite Compound\t100
";
        let report = appraise_cargo_with_options(raw, false);
        assert_eq!(report.items.len(), 4);
        assert_eq!(report.unpriced_count, 0);
        for item in &report.items {
            assert!(item.priced, "expected priced item: {}", item.name);
            assert!(item.unit_price_isk > 0.0, "unit price for {}", item.name);
            assert!(item.total_isk > 0.0, "total isk for {}", item.name);
        }
        assert!(report.total_isk > 0.0);
    }

    #[test]
    fn appraise_cargo_prices_unstructured_snapshot_items() {
        let raw = "\
100x Scourge Heavy Missile
Hobgoblin II x5
10 Mobile Depot
";
        let report = appraise_cargo_with_options(raw, false);
        assert_eq!(report.items.len(), 3);
        assert_eq!(report.items[0].quantity, 100);
        assert_eq!(report.items[1].quantity, 5);
        assert_eq!(report.items[2].quantity, 10);
        assert_eq!(report.unpriced_count, 0);
        for item in &report.items {
            assert!(item.priced, "expected priced item: {}", item.name);
        }
    }

    #[test]
    fn appraise_cargo_keeps_curated_mineral_prices() {
        let raw = "Tritanium\t1000\n";
        let report = appraise_cargo_with_options(raw, false);
        assert_eq!(report.items.len(), 1);
        assert!(report.items[0].priced);
        assert!((report.items[0].unit_price_isk - 3.88).abs() < 1e-9);
        assert!((report.items[0].total_isk - 3880.0).abs() < 1e-6);
    }

    #[test]
    fn appraise_cargo_loot_qty_suffix_lines() {
        let raw = "\
Scourge Heavy Missile, Qty: 1,000 (Cargo)
Hobgoblin II, Qty: 5 (Drone Bay)
";
        let report = appraise_cargo_with_options(raw, false);
        assert_eq!(report.items.len(), 2);
        assert_eq!(report.items[0].quantity, 1000);
        assert_eq!(report.items[1].quantity, 5);
        assert_eq!(report.items[0].name, "Scourge Heavy Missile");
        assert_eq!(report.items[1].name, "Hobgoblin II");
        assert_eq!(report.unpriced_count, 0);
        assert!(report.items[0].priced);
        assert!(report.items[1].priced);
    }

    #[test]
    fn appraise_cargo_snapshot_respects_explicit_volume() {
        let raw = "Scourge Heavy Missile\t10\tAmmo\t1 m3\n";
        let report = appraise_cargo_with_options(raw, false);
        assert_eq!(report.items.len(), 1);
        assert!(report.items[0].priced);
        assert!((report.total_m3 - 1.0).abs() < 1e-6);
        assert!((report.items[0].total_m3 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn appraise_cargo_multi_trip_freighter_recommendation() {
        let raw = "Tritanium\t10\tMineral\t2,000,000 m3\n";
        let report = appraise_cargo_with_options(raw, false);
        assert!(report.recommended_hauler.contains("trips needed"));
    }
}
