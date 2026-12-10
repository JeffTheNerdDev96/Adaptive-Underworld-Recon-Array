// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Offline Static Data Export (SDE) loader backed by build-time compiled binary
// datasets (`ships.bin`, `modules.bin`, `module_descriptions.bin`) and compact
// JSON tables (`market.json`, `pi.json`, `wormhole.json`) in independent lazy
// `OnceLock` registries.

//! Embedded offline EVE Online static data (ships, modules, wormholes, market baselines, and PI schemas) with fast case-insensitive lookup indexes.

use crate::core::error_handler::{AuraErrorCode, log_diagnostic_error};
use crate::core::fast_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

// ============================================================================
// Binary Reader Helper
// ============================================================================

struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(data: &'a [u8], magic: &[u8; 8]) -> Result<Self, &'static str> {
        if data.len() < 8 || &data[..8] != magic {
            return Err("invalid binary magic header");
        }
        Ok(Self { data, pos: 8 })
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], &'static str> {
        let end = self.pos.checked_add(len).ok_or("binary offset overflow")?;
        if end > self.data.len() {
            return Err("unexpected end of binary dataset");
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u16(&mut self) -> Result<u16, &'static str> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, &'static str> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f64(&mut self) -> Result<f64, &'static str> {
        let b = self.read_exact(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_str_u16(&mut self) -> Result<String, &'static str> {
        let len = usize::from(self.read_u16()?);
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "invalid UTF-8 string in binary dataset")
    }

    fn read_str_u32(&mut self) -> Result<String, &'static str> {
        let len = usize::try_from(self.read_u32()?).map_err(|_| "string length overflow")?;
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "invalid UTF-8 string in binary dataset")
    }
}

#[inline]
fn with_lower_ascii<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    let bytes = s.as_bytes();
    if bytes.len() <= 128 && bytes.is_ascii() {
        let mut buf = [0u8; 128];
        for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(lower) = std::str::from_utf8(&buf[..bytes.len()]) {
            return f(lower);
        }
    }
    let lower = s.to_lowercase();
    f(&lower)
}

fn parse_json_sde<T: serde::de::DeserializeOwned>(name: &str, raw: &str) -> T {
    serde_json::from_str(raw).unwrap_or_else(|e| {
        log_diagnostic_error(AuraErrorCode::SdeIntegrityError, name, &e.to_string());
        panic!("Failed to parse embedded {}: {}", name, e);
    })
}

fn sde_bin_panic(name: &str, err: &str) -> ! {
    log_diagnostic_error(AuraErrorCode::SdeIntegrityError, name, err);
    panic!("Failed to decode embedded {}: {}", name, err);
}

// ============================================================================
// Map Dataset (kept for EveMapRaw compatibility in aura-bench)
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
    #[serde(default)]
    pub exact_ship_profiles: HashMap<String, ExactShipProfile>,
    #[serde(default)]
    pub role_doctrines: Value,
}

pub struct ShipsIndex {
    pub dataset: ShipsDataset,
    ship_lower_index: FxHashMap<String, String>,
    sorted_ship_names_desc: Vec<String>,
}

static SHIPS_DATA: OnceLock<ShipsIndex> = OnceLock::new();

pub fn ships_data() -> &'static ShipsIndex {
    SHIPS_DATA.get_or_init(ShipsIndex::load_embedded)
}

impl ShipsIndex {
    fn load_embedded() -> Self {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/ships.bin"));
        let mut r =
            BinReader::new(bytes, b"AURASHP1").unwrap_or_else(|e| sde_bin_panic("ships.bin", e));
        let count = usize::try_from(
            r.read_u32()
                .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
        )
        .unwrap_or_else(|_| sde_bin_panic("ships.bin", "ship count overflow"));

        let mut ship_database = HashMap::with_capacity(count);
        let mut ship_lower_index = FxHashMap::with_capacity_and_hasher(count, Default::default());
        let mut sorted_ship_names_desc = Vec::with_capacity(count);

        for _ in 0..count {
            let name = r
                .read_str_u16()
                .unwrap_or_else(|e| sde_bin_panic("ships.bin", e));
            let info = ShipInfo {
                ship_class: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                faction: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                role: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                threat: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                tank: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                speed: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                notes: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                dps_profile: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
                ewar: r
                    .read_str_u16()
                    .unwrap_or_else(|e| sde_bin_panic("ships.bin", e)),
            };
            ship_lower_index.insert(name.to_lowercase(), name.clone());
            sorted_ship_names_desc.push(name.clone());
            ship_database.insert(name, info);
        }

        sorted_ship_names_desc.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        ship_database.shrink_to_fit();
        ship_lower_index.shrink_to_fit();
        sorted_ship_names_desc.shrink_to_fit();

        Self {
            dataset: ShipsDataset {
                ship_database,
                exact_ship_profiles: HashMap::new(),
                role_doctrines: Value::Null,
            },
            ship_lower_index,
            sorted_ship_names_desc,
        }
    }

    pub fn ship_count(&self) -> usize {
        self.dataset.ship_database.len()
    }

    pub fn lookup_ship(&self, query: &str) -> Option<(&str, &ShipInfo)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        with_lower_ascii(q, |lower| {
            let canon = self.ship_lower_index.get(lower)?;
            self.dataset
                .ship_database
                .get(canon)
                .map(|info| (canon.as_str(), info))
        })
    }

    pub fn sorted_ship_names_desc(&self) -> &[String] {
        &self.sorted_ship_names_desc
    }
}

// ============================================================================
// Modules Dataset & Lazy Descriptions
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

pub struct ModulesIndex {
    pub dataset: ModulesDataset,
    mod_names_sorted: Vec<String>,
    mod_lower_sorted: Vec<(String, usize)>,
    module_lower_index: FxHashMap<String, usize>,
}

pub struct ModuleDescriptionsIndex {
    descriptions: Vec<String>,
}

static MODULES_DATA: OnceLock<ModulesIndex> = OnceLock::new();
static MODULE_DESCRIPTIONS: OnceLock<ModuleDescriptionsIndex> = OnceLock::new();

pub fn modules_data() -> &'static ModulesIndex {
    MODULES_DATA.get_or_init(ModulesIndex::load_embedded)
}

pub fn module_descriptions() -> &'static ModuleDescriptionsIndex {
    MODULE_DESCRIPTIONS.get_or_init(ModuleDescriptionsIndex::load_embedded)
}

pub fn module_description(name: &str) -> &'static str {
    let Some(idx) = modules_data().index_of(name) else {
        return "";
    };
    module_descriptions().get_by_index(idx)
}

impl ModulesIndex {
    fn load_embedded() -> Self {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/modules.bin"));
        let mut r =
            BinReader::new(bytes, b"AURAMOD1").unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
        let count = usize::try_from(
            r.read_u32()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e)),
        )
        .unwrap_or_else(|_| sde_bin_panic("modules.bin", "module count overflow"));

        let mut canonical_modules = HashMap::with_capacity(count);
        let mut mod_names_sorted = Vec::with_capacity(count);
        let mut mod_lower_sorted = Vec::with_capacity(count);
        let mut module_lower_index = FxHashMap::with_capacity_and_hasher(count, Default::default());

        for idx in 0..count {
            let name = r
                .read_str_u16()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let slot = r
                .read_str_u16()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let category = r
                .read_str_u16()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let size = r
                .read_str_u16()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let cpu = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let powergrid = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let cap_need = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let duration = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let calibration = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let hp_bonus = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let hp_mult = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let shield_hp_pct = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let armor_hp_pct = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let cpu_bonus_pct = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let pg_bonus_pct = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let dps = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let volley = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let rep_amount = r
                .read_f64()
                .unwrap_or_else(|e| sde_bin_panic("modules.bin", e));

            let lower = name.to_lowercase();
            module_lower_index.insert(lower.clone(), idx);
            mod_lower_sorted.push((lower, idx));
            mod_names_sorted.push(name.clone());
            canonical_modules.insert(
                name,
                CanonicalModule {
                    name: String::new(),
                    slot,
                    category,
                    size,
                    cpu,
                    powergrid,
                    cap_need,
                    duration,
                    calibration,
                    hp_bonus,
                    hp_mult,
                    shield_hp_pct,
                    armor_hp_pct,
                    cpu_bonus_pct,
                    pg_bonus_pct,
                    dps,
                    volley,
                    rep_amount,
                    resist_bonus: HashMap::new(),
                    bonuses: HashMap::new(),
                    description: String::new(),
                },
            );
        }

        canonical_modules.shrink_to_fit();
        mod_names_sorted.shrink_to_fit();
        mod_lower_sorted.shrink_to_fit();
        module_lower_index.shrink_to_fit();

        Self {
            dataset: ModulesDataset {
                canonical_modules,
                module_database: HashMap::new(),
            },
            mod_names_sorted,
            mod_lower_sorted,
            module_lower_index,
        }
    }

    pub fn module_count(&self) -> usize {
        self.dataset.canonical_modules.len()
    }

    #[inline]
    pub fn index_of(&self, query: &str) -> Option<usize> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        with_lower_ascii(q, |lower| self.module_lower_index.get(lower).copied())
    }

    pub fn lookup_module_exact(&self, query: &str) -> Option<(&str, &CanonicalModule)> {
        let idx = self.index_of(query)?;
        let canon = self.mod_names_sorted.get(idx)?;
        self.dataset
            .canonical_modules
            .get(canon)
            .map(|m| (canon.as_str(), m))
    }

    /// Exact-first module lookup, falling back to deterministic sorted substring match for queries >= 3 chars.
    pub fn lookup_module(&self, query: &str) -> Option<(&str, &CanonicalModule)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        with_lower_ascii(q, |lower| {
            if let Some(&idx) = self.module_lower_index.get(lower)
                && let Some(canon) = self.mod_names_sorted.get(idx)
            {
                return self
                    .dataset
                    .canonical_modules
                    .get(canon)
                    .map(|m| (canon.as_str(), m));
            }
            if lower.len() >= 3 {
                for (k_low, idx) in &self.mod_lower_sorted {
                    if k_low.contains(lower)
                        && let Some(canon) = self.mod_names_sorted.get(*idx)
                    {
                        return self
                            .dataset
                            .canonical_modules
                            .get(canon)
                            .map(|m| (canon.as_str(), m));
                    }
                }
            }
            None
        })
    }
}

impl ModuleDescriptionsIndex {
    fn load_embedded() -> Self {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/module_descriptions.bin"));
        let mut r = BinReader::new(bytes, b"AURAMDS1")
            .unwrap_or_else(|e| sde_bin_panic("module_descriptions.bin", e));
        let count = usize::try_from(
            r.read_u32()
                .unwrap_or_else(|e| sde_bin_panic("module_descriptions.bin", e)),
        )
        .unwrap_or_else(|_| sde_bin_panic("module_descriptions.bin", "count overflow"));

        let mut descriptions = Vec::with_capacity(count);
        for _ in 0..count {
            descriptions.push(
                r.read_str_u32()
                    .unwrap_or_else(|e| sde_bin_panic("module_descriptions.bin", e)),
            );
        }
        descriptions.shrink_to_fit();
        Self { descriptions }
    }

    pub fn get_by_index(&self, idx: usize) -> &str {
        self.descriptions.get(idx).map(String::as_str).unwrap_or("")
    }

    pub fn len(&self) -> usize {
        self.descriptions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.descriptions.is_empty()
    }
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
    pub baseline_item_prices: HashMap<String, f64>,
    #[serde(rename = "HAULER_CAPACITIES")]
    pub hauler_capacities: Vec<(String, f64)>,
}

pub struct MarketIndex {
    pub dataset: MarketDataset,
    ore_lower_index: FxHashMap<String, String>,
    ore_names_sorted: Vec<String>,
    ore_names_desc: Vec<(String, String)>, // (lower, canonical), sorted by len desc then canonical asc
    item_price_lower_index: FxHashMap<String, (String, f64, f64)>,
    item_price_sorted: Vec<(String, String, f64, f64)>, // (lower, canonical, price, vol), sorted by canonical asc
}

static MARKET_DATA: OnceLock<MarketIndex> = OnceLock::new();

pub fn market_data() -> &'static MarketIndex {
    MARKET_DATA.get_or_init(MarketIndex::load_embedded)
}

impl MarketIndex {
    fn load_embedded() -> Self {
        let mut market: MarketDataset =
            parse_json_sde("data/market.json", include_str!("../../data/market.json"));
        market.mineral_prices.shrink_to_fit();
        market.ore_reprocessing_table.shrink_to_fit();
        market.baseline_item_prices.shrink_to_fit();
        market.hauler_capacities.shrink_to_fit();

        let ore_count = market.ore_reprocessing_table.len();
        let mut ore_lower_index =
            FxHashMap::with_capacity_and_hasher(ore_count, Default::default());
        let mut ore_names_sorted = Vec::with_capacity(ore_count);
        let mut ore_names_desc = Vec::with_capacity(ore_count);
        for name in market.ore_reprocessing_table.keys() {
            let lower = name.to_lowercase();
            ore_lower_index.insert(lower.clone(), name.clone());
            ore_names_sorted.push(name.clone());
            ore_names_desc.push((lower, name.clone()));
        }
        ore_names_sorted.sort();
        ore_names_desc.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.1.cmp(&b.1)));

        let price_cap = market.baseline_item_prices.len() + market.mineral_prices.len();
        let mut item_price_lower_index =
            FxHashMap::with_capacity_and_hasher(price_cap, Default::default());
        for (name, &price) in &market.baseline_item_prices {
            item_price_lower_index.insert(name.to_lowercase(), (name.clone(), price, 1.0));
        }
        for (name, &price) in &market.mineral_prices {
            item_price_lower_index
                .entry(name.to_lowercase())
                .or_insert_with(|| (name.clone(), price, 0.01));
        }
        let mut item_price_sorted: Vec<(String, String, f64, f64)> = item_price_lower_index
            .iter()
            .map(|(k_low, (canon, price, vol))| (k_low.clone(), canon.clone(), *price, *vol))
            .collect();
        item_price_sorted.sort_by(|a, b| a.1.cmp(&b.1));

        ore_lower_index.shrink_to_fit();
        ore_names_sorted.shrink_to_fit();
        ore_names_desc.shrink_to_fit();
        item_price_lower_index.shrink_to_fit();
        item_price_sorted.shrink_to_fit();

        Self {
            dataset: market,
            ore_lower_index,
            ore_names_sorted,
            ore_names_desc,
            item_price_lower_index,
            item_price_sorted,
        }
    }

    pub fn lookup_ore(&self, query: &str) -> Option<(&str, &HashMap<String, f64>, bool)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        with_lower_ascii(q, |lower| {
            let (is_compressed, base_query) =
                if let Some(rest) = lower.strip_prefix("batch compressed ") {
                    (true, rest.trim())
                } else if let Some(rest) = lower.strip_prefix("compressed ") {
                    (true, rest.trim())
                } else {
                    (false, lower)
                };

            if let Some(canon) = self.ore_lower_index.get(lower)
                && let Some(yields) = self.dataset.ore_reprocessing_table.get(canon)
            {
                return Some((canon.as_str(), yields, is_compressed));
            }
            if let Some(canon) = self.ore_lower_index.get(base_query)
                && let Some(yields) = self.dataset.ore_reprocessing_table.get(canon)
            {
                return Some((canon.as_str(), yields, is_compressed));
            }
            for (k_low, canon) in &self.ore_names_desc {
                if (base_query.contains(k_low.as_str()) || k_low.contains(base_query))
                    && let Some(yields) = self.dataset.ore_reprocessing_table.get(canon)
                {
                    return Some((canon.as_str(), yields, is_compressed));
                }
            }
            None
        })
    }

    pub fn lookup_item_price(&self, query: &str) -> Option<(&str, f64, f64)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        with_lower_ascii(q, |lower| {
            if let Some((canon, price, vol)) = self.item_price_lower_index.get(lower) {
                return Some((canon.as_str(), *price, *vol));
            }
            if lower.len() >= 4 {
                for (k_low, canon, price, vol) in &self.item_price_sorted {
                    if k_low == lower || (k_low.contains(lower) && lower.len() * 2 >= k_low.len()) {
                        return Some((canon.as_str(), *price, *vol));
                    }
                }
            }
            None
        })
    }

    pub fn all_ore_names_sorted(&self) -> Vec<String> {
        self.ore_names_sorted.clone()
    }

    pub fn all_ore_names_sorted_slice(&self) -> &[String] {
        &self.ore_names_sorted
    }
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

static PI_DATA: OnceLock<PiDataset> = OnceLock::new();

pub fn pi_data() -> &'static PiDataset {
    PI_DATA.get_or_init(|| {
        let mut pi: PiDataset = parse_json_sde("data/pi.json", include_str!("../../data/pi.json"));
        pi.tier_volumes_m3.shrink_to_fit();
        pi.export_base_prices.shrink_to_fit();
        pi.p0_to_p1_map.shrink_to_fit();
        pi.p1_to_p0_map.shrink_to_fit();
        pi.p2_recipes.shrink_to_fit();
        pi.p3_recipes.shrink_to_fit();
        pi.p4_recipes.shrink_to_fit();
        pi
    })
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhClass {
    Numeric(u8),
    Label(String),
}

impl Serialize for WhClass {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Numeric(n) => serializer.serialize_u8(*n),
            Self::Label(s) => serializer.serialize_str(s),
        }
    }
}

impl<'de> Deserialize<'de> for WhClass {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct WhClassVisitor;

        impl<'de> serde::de::Visitor<'de> for WhClassVisitor {
            type Value = WhClass;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a wormhole class integer or string")
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                if let Ok(n) = u8::try_from(v) {
                    Ok(WhClass::Numeric(n))
                } else {
                    Ok(WhClass::Label(v.to_string()))
                }
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                if let Ok(n) = u8::try_from(v) {
                    Ok(WhClass::Numeric(n))
                } else {
                    Ok(WhClass::Label(v.to_string()))
                }
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(WhClass::Label(v.to_owned()))
            }

            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(WhClass::Label(v))
            }
        }

        deserializer.deserialize_any(WhClassVisitor)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CanonicalWhSystem {
    #[serde(rename = "class")]
    pub wh_class: WhClass,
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
            WhClass::Numeric(n) => format!("C{}", n),
            WhClass::Label(s) => s.clone(),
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

static WORMHOLE_DATA: OnceLock<WormholeDataset> = OnceLock::new();

pub fn wormhole_data() -> &'static WormholeDataset {
    WORMHOLE_DATA.get_or_init(|| {
        let mut wh: WormholeDataset = parse_json_sde(
            "data/wormhole.json",
            include_str!("../../data/wormhole.json"),
        );
        wh.wormhole_types.shrink_to_fit();
        wh.weather_phenomena.shrink_to_fit();
        wh.canonical_wh_systems.shrink_to_fit();
        wh
    })
}

// ============================================================================
// Backward-Compatible Unified Offline SDE Facade
// ============================================================================

pub struct EveData {
    pub ships: &'static ShipsDataset,
    pub modules: &'static ModulesDataset,
    pub market: &'static MarketDataset,
    pub pi: &'static PiDataset,
    pub wormhole: &'static WormholeDataset,
}

static EVE_DATA: OnceLock<EveData> = OnceLock::new();

pub fn eve_data() -> &'static EveData {
    EVE_DATA.get_or_init(|| EveData {
        ships: &ships_data().dataset,
        modules: &modules_data().dataset,
        market: &market_data().dataset,
        pi: pi_data(),
        wormhole: wormhole_data(),
    })
}

impl EveData {
    pub fn lookup_ship(&self, query: &str) -> Option<(&str, &ShipInfo)> {
        ships_data().lookup_ship(query)
    }

    pub fn lookup_ship_profile(&self, _query: &str) -> Option<(&str, &ExactShipProfile)> {
        None
    }

    /// Exact-first module lookup, falling back to deterministic sorted substring match for queries >= 3 chars.
    pub fn lookup_module(&self, query: &str) -> Option<(&str, &CanonicalModule)> {
        modules_data().lookup_module(query)
    }

    /// Exact case-insensitive module lookup without substring fallback.
    pub fn lookup_module_exact(&self, query: &str) -> Option<(&str, &CanonicalModule)> {
        modules_data().lookup_module_exact(query)
    }

    /// Exact-before-substring ore lookup so variants (e.g. Compressed Concentrated
    /// Veldspar or Batch Compressed Veldspar) are never shadowed by base ore names.
    pub fn lookup_ore(&self, query: &str) -> Option<(&str, &HashMap<String, f64>, bool)> {
        market_data().lookup_ore(query)
    }

    pub fn lookup_item_price(&self, query: &str) -> Option<(&str, f64, f64)> {
        market_data().lookup_item_price(query)
    }

    pub fn sorted_ship_names_desc(&self) -> &[String] {
        ships_data().sorted_ship_names_desc()
    }

    /// Return all 51 offline SDE ore names sorted alphabetically (for Reprocessing selector).
    pub fn all_ore_names_sorted(&self) -> Vec<String> {
        market_data().all_ore_names_sorted()
    }

    /// Return cached sorted slice of all offline SDE ore names without cloning.
    pub fn all_ore_names_sorted_slice(&self) -> &[String] {
        market_data().all_ore_names_sorted_slice()
    }

    /// Estimate per-unit packaged/unpacked volume (m³) using ore tables, ship hull classes,
    /// and EVE category heuristics (replaces flat `1.0 m³` fallback).
    pub fn estimate_item_volume_m3(&self, name: &str, category_hint: Option<&str>) -> f64 {
        let trimmed = name.trim();
        let low = trimmed.to_ascii_lowercase();
        let cat = category_hint.unwrap_or("").to_ascii_lowercase();

        // 1. Minerals (0.01 m³)
        if self
            .market
            .mineral_prices
            .keys()
            .any(|m| m.eq_ignore_ascii_case(trimmed))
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

        // 4. Planetary Industry commodities (case-insensitive)
        if self
            .pi
            .p4_recipes
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return *self.pi.tier_volumes_m3.get("P4").unwrap_or(&100.0);
        }
        if self
            .pi
            .p3_recipes
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return *self.pi.tier_volumes_m3.get("P3").unwrap_or(&6.0);
        }
        if self
            .pi
            .p2_recipes
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return *self.pi.tier_volumes_m3.get("P2").unwrap_or(&1.5);
        }
        if self
            .pi
            .p1_to_p0_map
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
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
            || self.lookup_module_exact(name).is_some()
            || low.ends_with(" ii")
            || low.contains(" ii ")
            || low.ends_with(" i")
            || low.contains(" i ")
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
