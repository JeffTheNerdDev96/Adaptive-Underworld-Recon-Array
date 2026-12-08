// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Offline Static Data Export (SDE) loader for the 6 core bundled JSON datasets:
//   - data/eve_map.json
//   - data/ships.json
//   - data/modules.json
//   - data/market.json
//   - data/pi.json
//   - data/wormhole.json
//
// Embedded at compile time via `include_str!` so the compiled binary is 100%
// self-contained and works from any working directory without external files.

//! Embedded offline EVE Online static data (ships, modules, wormholes, market baselines, and PI schemas) with fast case-insensitive lookup indexes.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

// ============================================================================
// Map Dataset
// ============================================================================

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SolarSystem {
    pub name: String,
    pub region: String,
    pub security: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EveMapRaw {
    pub systems: HashMap<String, SolarSystem>,
    pub jumps: Vec<[i64; 2]>,
}

// ============================================================================
// Ships Dataset
// ============================================================================

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ShipInfo {
    #[serde(rename = "class", default)]
    pub ship_class: String,
    #[serde(default)]
    pub faction: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub threat: String,
    #[serde(default)]
    pub tank: String,
    #[serde(default)]
    pub speed: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub dps_profile: String,
    #[serde(default)]
    pub ewar: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ResistProfile {
    #[serde(default)]
    pub em: f64,
    #[serde(default)]
    pub thermal: f64,
    #[serde(default)]
    pub kinetic: f64,
    #[serde(default)]
    pub explosive: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ExactShipProfile {
    #[serde(default)]
    pub cpu: f64,
    #[serde(default)]
    pub powergrid: f64,
    #[serde(default)]
    pub capacitor: f64,
    #[serde(default)]
    pub cap_recharge: f64,
    #[serde(default)]
    pub shield_hp: f64,
    #[serde(default)]
    pub armor_hp: f64,
    #[serde(default)]
    pub hull_hp: f64,
    #[serde(default)]
    pub shield_resists: ResistProfile,
    #[serde(default)]
    pub armor_resists: ResistProfile,
    #[serde(default)]
    pub hull_resists: ResistProfile,
    #[serde(default)]
    pub max_velocity: f64,
    #[serde(default)]
    pub mass: f64,
    #[serde(default)]
    pub inertia: f64,
    #[serde(default)]
    pub sig_radius: f64,
    #[serde(default)]
    pub high_slots: usize,
    #[serde(default)]
    pub med_slots: usize,
    #[serde(default)]
    pub low_slots: usize,
    #[serde(default)]
    pub rig_slots: usize,
    #[serde(default)]
    pub calibration: f64,
    #[serde(default)]
    pub turret_hardpoints: usize,
    #[serde(default)]
    pub launcher_hardpoints: usize,
    #[serde(default)]
    pub drone_bandwidth: f64,
    #[serde(default)]
    pub drone_bay: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ShipsDataset {
    pub ship_database: HashMap<String, ShipInfo>,
    pub exact_ship_profiles: HashMap<String, ExactShipProfile>,
    #[serde(default)]
    pub role_doctrines: Value,
}

// ============================================================================
// Modules Dataset
// ============================================================================

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CanonicalModule {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slot: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub size: String,
    #[serde(default)]
    pub cpu: f64,
    #[serde(default)]
    pub powergrid: f64,
    #[serde(default)]
    pub cap_need: f64,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub calibration: f64,
    #[serde(default)]
    pub hp_bonus: f64,
    #[serde(default)]
    pub hp_mult: f64,
    #[serde(default)]
    pub shield_hp_pct: f64,
    #[serde(default)]
    pub armor_hp_pct: f64,
    #[serde(default)]
    pub cpu_bonus_pct: f64,
    #[serde(default)]
    pub pg_bonus_pct: f64,
    #[serde(default)]
    pub dps: f64,
    #[serde(default)]
    pub volley: f64,
    #[serde(default)]
    pub rep_amount: f64,
    #[serde(alias = "resists", default)]
    pub resist_bonus: HashMap<String, Value>,
    #[serde(default)]
    pub bonuses: HashMap<String, Value>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModulesDataset {
    pub canonical_modules: HashMap<String, CanonicalModule>,
    #[serde(default)]
    pub module_database: HashMap<String, Value>,
}

// ============================================================================
// Market Dataset
// ============================================================================

#[derive(Debug, Clone, Deserialize)]
pub struct MarketDataset {
    #[serde(rename = "MINERAL_PRICES")]
    pub mineral_prices: HashMap<String, f64>,
    #[serde(rename = "ORE_REPROCESSING_TABLE")]
    pub ore_reprocessing_table: HashMap<String, HashMap<String, f64>>,
    #[serde(rename = "BASELINE_ITEM_PRICES")]
    pub baseline_item_prices: HashMap<String, Value>,
    #[serde(rename = "HAULER_CAPACITIES")]
    pub hauler_capacities: Vec<(String, f64)>,
}

// ============================================================================
// Planetary Industry (PI) Dataset
// ============================================================================

#[derive(Debug, Clone, Deserialize)]
pub struct PiDataset {
    #[serde(rename = "TIER_VOLUMES_M3")]
    pub tier_volumes_m3: HashMap<String, f64>,
    #[serde(rename = "EXPORT_BASE_PRICES")]
    pub export_base_prices: HashMap<String, f64>,
    #[serde(rename = "P0_TO_P1_MAP")]
    pub p0_to_p1_map: HashMap<String, String>,
    #[serde(rename = "P1_TO_P0_MAP")]
    pub p1_to_p0_map: HashMap<String, String>,
    #[serde(rename = "P2_RECIPES")]
    pub p2_recipes: HashMap<String, Vec<String>>,
    #[serde(rename = "P3_RECIPES", default)]
    pub p3_recipes: HashMap<String, Vec<String>>,
    #[serde(rename = "P4_RECIPES", default)]
    pub p4_recipes: HashMap<String, Vec<String>>,
}

// ============================================================================
// Wormhole Dataset
// ============================================================================

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WormholeTypeInfo {
    pub dest: String,
    pub source_class: String,
    pub max_mass_kg: u64,
    pub jump_mass_kg: u64,
    pub lifetime_hours: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WeatherPhenomenon {
    pub description: String,
    pub effects: HashMap<String, HashMap<String, f64>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CanonicalWhSystem {
    #[serde(rename = "class")]
    pub wh_class: Value,
    #[serde(default)]
    pub statics: Vec<String>,
    #[serde(alias = "weather", default)]
    pub effect: Option<String>,
    #[serde(default)]
    pub region: String,
}

impl CanonicalWhSystem {
    pub fn class_label(&self) -> String {
        match &self.wh_class {
            Value::Number(n) => format!("C{}", n),
            Value::String(s) => s.clone(),
            _ => "J-Space".to_string(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct WormholeDataset {
    #[serde(rename = "WORMHOLE_TYPES")]
    pub wormhole_types: HashMap<String, WormholeTypeInfo>,
    #[serde(rename = "WEATHER_PHENOMENA")]
    pub weather_phenomena: HashMap<String, WeatherPhenomenon>,
    #[serde(rename = "CANONICAL_WH_SYSTEMS")]
    pub canonical_wh_systems: HashMap<String, CanonicalWhSystem>,
}

// ============================================================================
// Unified Offline SDE Registry
// ============================================================================

pub struct EveData {
    pub ships: ShipsDataset,
    pub modules: ModulesDataset,
    pub market: MarketDataset,
    pub pi: PiDataset,
    pub wormhole: WormholeDataset,
    pub map_raw: EveMapRaw,
    // Fast lowercase indices
    ship_lower_index: HashMap<String, String>,
    ship_profile_lower_index: HashMap<String, String>,
    module_lower_index: HashMap<String, String>,
    ore_lower_index: HashMap<String, String>,
    item_price_lower_index: HashMap<String, (String, f64, f64)>, // (canonical_name, price_isk, volume_m3)
    sorted_ship_names_desc: Vec<String>,
}

static EVE_DATA: OnceLock<EveData> = OnceLock::new();

pub fn eve_data() -> &'static EveData {
    EVE_DATA.get_or_init(EveData::load_embedded)
}

impl EveData {
    fn load_embedded() -> Self {
        fn parse<T: serde::de::DeserializeOwned>(name: &str, raw: &str) -> T {
            serde_json::from_str(raw).unwrap_or_else(|e| {
                crate::core::error_handler::log_diagnostic_error(
                    crate::core::error_handler::AuraErrorCode::SdeIntegrityError,
                    name,
                    &e.to_string(),
                );
                panic!("Failed to parse embedded {}: {}", name, e);
            })
        }
        let ships: ShipsDataset = parse("data/ships.json", include_str!("../../data/ships.json"));
        let modules: ModulesDataset =
            parse("data/modules.json", include_str!("../../data/modules.json"));
        let market: MarketDataset =
            parse("data/market.json", include_str!("../../data/market.json"));
        let pi: PiDataset = parse("data/pi.json", include_str!("../../data/pi.json"));
        let wormhole: WormholeDataset = parse(
            "data/wormhole.json",
            include_str!("../../data/wormhole.json"),
        );
        let map_raw: EveMapRaw =
            parse("data/eve_map.json", include_str!("../../data/eve_map.json"));

        let mut ship_lower_index = HashMap::with_capacity(ships.ship_database.len());
        let mut sorted_ship_names_desc: Vec<String> = Vec::with_capacity(ships.ship_database.len());
        for name in ships.ship_database.keys() {
            ship_lower_index.insert(name.to_lowercase(), name.clone());
            sorted_ship_names_desc.push(name.clone());
        }
        sorted_ship_names_desc.sort_by_key(|a| std::cmp::Reverse(a.len()));

        let mut ship_profile_lower_index = HashMap::with_capacity(ships.exact_ship_profiles.len());
        for name in ships.exact_ship_profiles.keys() {
            ship_profile_lower_index.insert(name.to_lowercase(), name.clone());
        }

        let mut module_lower_index = HashMap::with_capacity(modules.canonical_modules.len());
        for name in modules.canonical_modules.keys() {
            module_lower_index.insert(name.to_lowercase(), name.clone());
        }

        let mut ore_lower_index = HashMap::with_capacity(market.ore_reprocessing_table.len());
        for name in market.ore_reprocessing_table.keys() {
            ore_lower_index.insert(name.to_lowercase(), name.clone());
        }

        let mut item_price_lower_index = HashMap::with_capacity(market.baseline_item_prices.len());
        for (name, val) in &market.baseline_item_prices {
            let (price, vol) = match val {
                Value::Number(n) => (n.as_f64().unwrap_or(0.0), 1.0),
                Value::Object(obj) => {
                    let p = obj
                        .get("price")
                        .or_else(|| obj.get("isk"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                    let v = obj
                        .get("volume")
                        .or_else(|| obj.get("m3"))
                        .and_then(|v| v.as_f64())
                        .unwrap_or(1.0);
                    (p, v)
                }
                Value::Array(arr) if arr.len() >= 2 => (
                    arr[0].as_f64().unwrap_or(0.0),
                    arr[1].as_f64().unwrap_or(1.0),
                ),
                _ => (0.0, 1.0),
            };
            item_price_lower_index.insert(name.to_lowercase(), (name.clone(), price, vol));
        }
        // Also index mineral prices so appraisals value minerals
        for (name, &price) in &market.mineral_prices {
            item_price_lower_index
                .entry(name.to_lowercase())
                .or_insert_with(|| (name.clone(), price, 0.01));
        }

        Self {
            ships,
            modules,
            market,
            pi,
            wormhole,
            map_raw,
            ship_lower_index,
            ship_profile_lower_index,
            module_lower_index,
            ore_lower_index,
            item_price_lower_index,
            sorted_ship_names_desc,
        }
    }

    pub fn lookup_ship(&self, query: &str) -> Option<(&str, &ShipInfo)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        let lower = q.to_lowercase();
        if let Some(canon) = self.ship_lower_index.get(&lower) {
            return self
                .ships
                .ship_database
                .get(canon)
                .map(|info| (canon.as_str(), info));
        }
        None
    }

    pub fn lookup_ship_profile(&self, query: &str) -> Option<(&str, &ExactShipProfile)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        let lower = q.to_lowercase();
        if let Some(canon) = self.ship_profile_lower_index.get(&lower) {
            return self
                .ships
                .exact_ship_profiles
                .get(canon)
                .map(|p| (canon.as_str(), p));
        }
        None
    }

    /// Exact-first module lookup, falling back to substring match for queries >= 3 chars.
    pub fn lookup_module(&self, query: &str) -> Option<(&str, &CanonicalModule)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        let lower = q.to_lowercase();
        if let Some(canon) = self.module_lower_index.get(&lower) {
            return self
                .modules
                .canonical_modules
                .get(canon)
                .map(|m| (canon.as_str(), m));
        }
        // Fallback: substring match on non-empty query of length >= 3
        if lower.len() >= 3 {
            for (k_low, canon) in &self.module_lower_index {
                if k_low.contains(&lower) {
                    return self
                        .modules
                        .canonical_modules
                        .get(canon)
                        .map(|m| (canon.as_str(), m));
                }
            }
        }
        None
    }

    /// Exact-before-substring ore lookup so variants (e.g. Compressed Concentrated
    /// Veldspar or Batch Compressed Veldspar) are never shadowed by base ore names.
    pub fn lookup_ore(&self, query: &str) -> Option<(&str, &HashMap<String, f64>, bool)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        let lower = q.to_lowercase();
        let (is_compressed, base_query) =
            if let Some(rest) = lower.strip_prefix("batch compressed ") {
                (true, rest.trim())
            } else if let Some(rest) = lower.strip_prefix("compressed ") {
                (true, rest.trim())
            } else {
                (false, lower.as_str())
            };

        // 1. Exact match on full name (e.g. if compressed variant is explicitly in table)
        if let Some(canon) = self.ore_lower_index.get(&lower)
            && let Some(yields) = self.market.ore_reprocessing_table.get(canon)
        {
            return Some((canon.as_str(), yields, is_compressed));
        }
        // 2. Exact match on stripped base name (e.g. "Concentrated Veldspar")
        if let Some(canon) = self.ore_lower_index.get(base_query)
            && let Some(yields) = self.market.ore_reprocessing_table.get(canon)
        {
            return Some((canon.as_str(), yields, is_compressed));
        }
        // 3. Longest substring match (longest ore name first so variants beat base ore)
        let mut candidates: Vec<&String> = self
            .ore_lower_index
            .iter()
            .filter(|(k, _)| base_query.contains(k.as_str()) || k.contains(base_query))
            .map(|(_, canon)| canon)
            .collect();
        candidates.sort_by_key(|a| std::cmp::Reverse(a.len()));
        if let Some(canon) = candidates.first()
            && let Some(yields) = self.market.ore_reprocessing_table.get(*canon)
        {
            return Some((canon.as_str(), yields, is_compressed));
        }
        None
    }

    pub fn lookup_item_price(&self, query: &str) -> Option<(&str, f64, f64)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        let lower = q.to_lowercase();
        if let Some((canon, price, vol)) = self.item_price_lower_index.get(&lower) {
            return Some((canon.as_str(), *price, *vol));
        }
        // Substring fallback requiring >= 4 chars and at least half the canonical name length
        if lower.len() >= 4 {
            for (k_low, (canon, price, vol)) in &self.item_price_lower_index {
                if k_low == &lower || (k_low.contains(&lower) && lower.len() * 2 >= k_low.len()) {
                    return Some((canon.as_str(), *price, *vol));
                }
            }
        }
        None
    }

    pub fn sorted_ship_names_desc(&self) -> &[String] {
        &self.sorted_ship_names_desc
    }

    /// Return all 51 offline SDE ore names sorted alphabetically (for Reprocessing selector).
    pub fn all_ore_names_sorted(&self) -> Vec<String> {
        let mut names: Vec<String> = self.market.ore_reprocessing_table.keys().cloned().collect();
        names.sort();
        names
    }

    /// Estimate per-unit packaged/unpacked volume (m³) using ore tables, ship hull classes,
    /// and EVE category heuristics (replaces flat `1.0 m³` fallback).
    pub fn estimate_item_volume_m3(&self, name: &str, category_hint: Option<&str>) -> f64 {
        let low = name.trim().to_ascii_lowercase();
        let cat = category_hint.unwrap_or("").to_ascii_lowercase();

        // 1. Minerals (0.01 m³)
        if self
            .market
            .mineral_prices
            .keys()
            .any(|m| m.eq_ignore_ascii_case(name.trim()))
            || cat.contains("mineral")
        {
            return 0.01;
        }

        // 2. Ores (17 base ore volume classes; compressed is 1/100th volume)
        let is_comp = low.starts_with("compressed ") || low.starts_with("batch compressed ");
        let ore_vols: &[(&str, f64)] = &[
            ("dark ochre", 8.0),
            ("veldspar", 0.1),
            ("scordite", 0.15),
            ("pyroxeres", 0.3),
            ("plagioclase", 0.35),
            ("omber", 0.6),
            ("kernite", 1.2),
            ("jaspet", 2.0),
            ("hemorphite", 3.0),
            ("hedbergite", 3.0),
            ("gneiss", 5.0),
            ("ochre", 8.0),
            ("spodumain", 16.0),
            ("crokite", 16.0),
            ("bistot", 16.0),
            ("arkonor", 16.0),
            ("mercoxit", 40.0),
        ];
        for &(k, v) in ore_vols {
            if low.contains(k) {
                return if is_comp { (v / 100.0).max(0.01) } else { v };
            }
        }

        // 3. Ship hulls (packaged m³ by ship class)
        if let Some((_, ship)) = self.lookup_ship(name) {
            let cls = ship.ship_class.to_ascii_lowercase();
            return if cls.contains("titan")
                || cls.contains("supercarrier")
                || cls.contains("dreadnought")
                || cls.contains("carrier")
                || cls.contains("force auxiliary")
                || cls.contains("freighter")
            {
                1_000_000.0
            } else if cls.contains("battleship")
                || cls.contains("marauder")
                || cls.contains("black ops")
            {
                50_000.0
            } else if cls.contains("industrial")
                || cls.contains("transport")
                || cls.contains("barge")
                || cls.contains("exhumer")
            {
                20_000.0
            } else if cls.contains("battlecruiser") || cls.contains("command ship") {
                15_000.0
            } else if cls.contains("cruiser") || cls.contains("recon") || cls.contains("logistics")
            {
                10_000.0
            } else if cls.contains("destroyer") || cls.contains("interdictor") {
                5_000.0
            } else {
                2_500.0
            };
        }

        // 4. Planetary Industry commodities
        if self.pi.p4_recipes.contains_key(name.trim()) {
            return *self.pi.tier_volumes_m3.get("P4").unwrap_or(&100.0);
        }
        if self.pi.p3_recipes.contains_key(name.trim()) {
            return *self.pi.tier_volumes_m3.get("P3").unwrap_or(&6.0);
        }
        if self.pi.p2_recipes.contains_key(name.trim()) {
            return *self.pi.tier_volumes_m3.get("P2").unwrap_or(&1.5);
        }
        if self.pi.p1_to_p0_map.contains_key(name.trim()) {
            return *self.pi.tier_volumes_m3.get("P1").unwrap_or(&0.38);
        }

        // 5. Category / keyword heuristics (salvage, ammo, missiles, drones, modules)
        if cat.contains("salvage")
            || low.contains("salvage")
            || low.contains("wrecked")
            || low.contains("melted")
            || low.contains("burned")
        {
            return 0.01;
        }
        if cat.contains("missile")
            || low.contains("missile")
            || low.contains("torpedo")
            || low.contains("rocket")
        {
            return 0.1;
        }
        if cat.contains("charge")
            || cat.contains("ammo")
            || low.contains("ammo")
            || low.contains("charge")
            || low.contains("crystal")
            || low.contains("script")
        {
            return 0.05;
        }
        if cat.contains("drone")
            || self.lookup_module(name).is_some()
            || low.contains(" ii")
            || low.contains(" i")
        {
            return 5.0;
        }
        1.0
    }

    /// Optional tier-based fallback price estimate for items absent from the offline SDE price index.
    pub fn estimate_tier_fallback_price(name: &str) -> f64 {
        let low = name.to_ascii_lowercase();
        if low.contains("estamel")
            || low.contains("tobias")
            || low.contains("chelm")
            || low.contains("cormack")
            || low.contains("hakim")
            || low.contains("setele")
            || low.contains("draclira")
            || low.contains("ahremen")
            || low.contains("officer")
        {
            2_500_000_000.0
        } else if low.contains("a-type")
            || low.contains("b-type")
            || low.contains("c-type")
            || low.contains("x-type")
            || low.contains("gisti")
            || low.contains("pithi")
            || low.contains("corpi")
            || low.contains("centi")
            || low.contains("coreli")
        {
            180_000_000.0
        } else if low.contains("federation navy")
            || low.contains("caldari navy")
            || low.contains("imperial navy")
            || low.contains("republic fleet")
            || low.contains("domination")
            || low.contains("dread guristas")
            || low.contains("dark blood")
            || low.contains("shadow serpentis")
            || low.contains("true sansha")
        {
            45_000_000.0
        } else if low.ends_with(" ii") {
            2_500_000.0
        } else {
            100_000.0
        }
    }
}
