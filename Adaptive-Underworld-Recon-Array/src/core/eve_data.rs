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

/// Sequential little-endian binary reader for build-time compiled SDE blobs.
struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    /// Creates a new reader after validating the expected 8-byte `magic` header.
    fn new(data: &'a [u8], magic: &[u8; 8]) -> Result<Self, &'static str> {
        if data.len() < 8 || &data[..8] != magic {
            return Err("invalid binary magic header");
        }
        Ok(Self { data, pos: 8 })
    }

    /// Reads an exact slice of `len` bytes and advances the cursor.
    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], &'static str> {
        let end = self.pos.checked_add(len).ok_or("binary offset overflow")?;
        if end > self.data.len() {
            return Err("unexpected end of binary dataset");
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    /// Reads a little-endian `u16`.
    fn read_u16(&mut self) -> Result<u16, &'static str> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    /// Reads a little-endian `u32`.
    fn read_u32(&mut self) -> Result<u32, &'static str> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Reads a little-endian `f64`.
    fn read_f64(&mut self) -> Result<f64, &'static str> {
        let b = self.read_exact(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Reads a `u16`-length-prefixed UTF-8 string.
    fn read_str_u16(&mut self) -> Result<String, &'static str> {
        let len = usize::from(self.read_u16()?);
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "invalid UTF-8 string in binary dataset")
    }

    /// Reads a `u32`-length-prefixed UTF-8 string.
    fn read_str_u32(&mut self) -> Result<String, &'static str> {
        let len = usize::try_from(self.read_u32()?).map_err(|_| "string length overflow")?;
        let bytes = self.read_exact(len)?;
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "invalid UTF-8 string in binary dataset")
    }
}

/// Invokes `f` with a lowercase version of `s`, avoiding heap allocation for short ASCII strings.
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

/// Deserializes an embedded JSON SDE asset, logging a diagnostic error and panicking on corruption.
fn parse_json_sde<T: serde::de::DeserializeOwned>(name: &str, raw: &str) -> T {
    serde_json::from_str(raw).unwrap_or_else(|e| {
        log_diagnostic_error(AuraErrorCode::SdeIntegrityError, name, &e.to_string());
        panic!("Failed to parse embedded {}: {}", name, e);
    })
}

/// Logs an SDE binary integrity error and panics with the dataset name and reason.
fn sde_bin_panic(name: &str, err: &str) -> ! {
    log_diagnostic_error(AuraErrorCode::SdeIntegrityError, name, err);
    panic!("Failed to decode embedded {}: {}", name, err);
}

// ============================================================================
// Map Dataset (kept for EveMapRaw compatibility in aura-bench)
// ============================================================================

/// Minimal solar system record used by benchmark map deserialization.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SolarSystem {
    pub name: String,
    pub region: String,
    pub security: f64,
}

/// Raw solar system and stargate jump graph representation for `aura-bench`.
#[derive(Debug, Clone, Deserialize)]
pub struct EveMapRaw {
    pub systems: HashMap<String, SolarSystem>,
    pub jumps: Vec<[i64; 2]>,
}

// ============================================================================
// Ships Dataset
// ============================================================================

/// Tactical summary metadata for an EVE Online ship hull.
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

/// Four-damage-type resistance profile (EM, Thermal, Kinetic, Explosive).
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

/// Detailed fitting, defensive, and mobility attributes for a ship hull.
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

/// Deserialized ships dataset containing hull metadata, optional exact profiles, and doctrines.
#[derive(Debug, Clone, Deserialize)]
pub struct ShipsDataset {
    pub ship_database: HashMap<String, ShipInfo>,
    #[serde(default)]
    pub exact_ship_profiles: HashMap<String, ExactShipProfile>,
    #[serde(default)]
    pub role_doctrines: Value,
}

/// Indexed view over the embedded ships dataset with case-insensitive lookup.
pub struct ShipsIndex {
    pub dataset: ShipsDataset,
    ship_lower_index: FxHashMap<String, String>,
    sorted_ship_names_desc: Vec<String>,
}

static SHIPS_DATA: OnceLock<ShipsIndex> = OnceLock::new();

/// Returns the lazily initialized global [`ShipsIndex`].
pub fn ships_data() -> &'static ShipsIndex {
    SHIPS_DATA.get_or_init(ShipsIndex::load_embedded)
}

/// Reads a single `(name, ShipInfo)` record from the compiled `ships.bin` stream.
fn read_ship_record(r: &mut BinReader<'_>) -> Result<(String, ShipInfo), &'static str> {
    let name = r.read_str_u16()?;
    let info = ShipInfo {
        ship_class: r.read_str_u16()?,
        faction: r.read_str_u16()?,
        role: r.read_str_u16()?,
        threat: r.read_str_u16()?,
        tank: r.read_str_u16()?,
        speed: r.read_str_u16()?,
        notes: r.read_str_u16()?,
        dps_profile: r.read_str_u16()?,
        ewar: r.read_str_u16()?,
    };
    Ok((name, info))
}

impl ShipsIndex {
    /// Decodes the embedded `ships.bin` blob and builds lookup indexes.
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
            let (name, info) =
                read_ship_record(&mut r).unwrap_or_else(|e| sde_bin_panic("ships.bin", e));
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

    /// Returns the total number of ships in the offline SDE.
    pub fn ship_count(&self) -> usize {
        self.dataset.ship_database.len()
    }

    /// Performs a case-insensitive exact lookup for a ship by name.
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

    /// Returns all canonical ship names sorted by length descending, then lexicographically.
    pub fn sorted_ship_names_desc(&self) -> &[String] {
        &self.sorted_ship_names_desc
    }
}

// ============================================================================
// Modules Dataset & Lazy Descriptions
// ============================================================================

/// Fitting, combat, and repair statistics for a canonical EVE Online module.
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

/// Deserialized modules dataset keyed by canonical module name.
#[derive(Debug, Clone, Deserialize)]
pub struct ModulesDataset {
    pub canonical_modules: HashMap<String, CanonicalModule>,
    #[serde(default)]
    pub module_database: HashMap<String, Value>,
}

/// Indexed view over the embedded modules dataset supporting exact and substring lookups.
pub struct ModulesIndex {
    pub dataset: ModulesDataset,
    mod_names_sorted: Vec<String>,
    mod_lower_sorted: Vec<(String, usize)>,
    module_lower_index: FxHashMap<String, usize>,
}

/// Lazily loaded table of module description strings aligned by index with [`ModulesIndex`].
pub struct ModuleDescriptionsIndex {
    descriptions: Vec<String>,
}

static MODULES_DATA: OnceLock<ModulesIndex> = OnceLock::new();
static MODULE_DESCRIPTIONS: OnceLock<ModuleDescriptionsIndex> = OnceLock::new();

/// Returns the lazily initialized global [`ModulesIndex`].
pub fn modules_data() -> &'static ModulesIndex {
    MODULES_DATA.get_or_init(ModulesIndex::load_embedded)
}

/// Returns the lazily initialized global [`ModuleDescriptionsIndex`].
pub fn module_descriptions() -> &'static ModuleDescriptionsIndex {
    MODULE_DESCRIPTIONS.get_or_init(ModuleDescriptionsIndex::load_embedded)
}

/// Looks up the description string for a module by name, returning `""` if not found.
pub fn module_description(name: &str) -> &'static str {
    let Some(idx) = modules_data().index_of(name) else {
        return "";
    };
    module_descriptions().get_by_index(idx)
}

/// Reads a single `(name, CanonicalModule)` record from the compiled `modules.bin` stream.
fn read_module_record(r: &mut BinReader<'_>) -> Result<(String, CanonicalModule), &'static str> {
    let name = r.read_str_u16()?;
    let module = CanonicalModule {
        name: String::new(),
        slot: r.read_str_u16()?,
        category: r.read_str_u16()?,
        size: r.read_str_u16()?,
        cpu: r.read_f64()?,
        powergrid: r.read_f64()?,
        cap_need: r.read_f64()?,
        duration: r.read_f64()?,
        calibration: r.read_f64()?,
        hp_bonus: r.read_f64()?,
        hp_mult: r.read_f64()?,
        shield_hp_pct: r.read_f64()?,
        armor_hp_pct: r.read_f64()?,
        cpu_bonus_pct: r.read_f64()?,
        pg_bonus_pct: r.read_f64()?,
        dps: r.read_f64()?,
        volley: r.read_f64()?,
        rep_amount: r.read_f64()?,
        resist_bonus: HashMap::new(),
        bonuses: HashMap::new(),
        description: String::new(),
    };
    Ok((name, module))
}

impl ModulesIndex {
    /// Decodes the embedded `modules.bin` blob and builds case-insensitive lookup indexes.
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
            let (name, module) =
                read_module_record(&mut r).unwrap_or_else(|e| sde_bin_panic("modules.bin", e));
            let lower = name.to_lowercase();
            module_lower_index.insert(lower.clone(), idx);
            mod_lower_sorted.push((lower, idx));
            mod_names_sorted.push(name.clone());
            canonical_modules.insert(name, module);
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

    /// Returns the total number of canonical modules in the offline SDE.
    pub fn module_count(&self) -> usize {
        self.dataset.canonical_modules.len()
    }

    /// Returns the dense module index for an exact case-insensitive name match.
    #[inline]
    pub fn index_of(&self, query: &str) -> Option<usize> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        with_lower_ascii(q, |lower| self.module_lower_index.get(lower).copied())
    }

    /// Performs an exact case-insensitive module lookup without substring fallback.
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
    /// Decodes the embedded `module_descriptions.bin` blob into an indexed vector.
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

    /// Returns the description at `idx`, or `""` if out of bounds.
    pub fn get_by_index(&self, idx: usize) -> &str {
        self.descriptions.get(idx).map(String::as_str).unwrap_or("")
    }

    /// Returns the number of loaded module descriptions.
    pub fn len(&self) -> usize {
        self.descriptions.len()
    }

    /// Returns `true` if no module descriptions are loaded.
    pub fn is_empty(&self) -> bool {
        self.descriptions.is_empty()
    }
}

// ============================================================================
// Market Dataset
// ============================================================================

/// Deserialized offline market baselines, ore reprocessing yields, and hauler capacities.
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

/// Bundled Jita 4-4 market price snapshot covering published EVE item types.
#[derive(Debug, Clone, Deserialize)]
pub struct MarketPriceSnapshot {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub retrieved: String,
    pub prices: HashMap<String, f64>,
}

/// Indexed view over [`MarketDataset`] supporting fast case-insensitive ore and price lookups.
pub struct MarketIndex {
    pub dataset: MarketDataset,
    pub item_price_snapshot: MarketPriceSnapshot,
    ore_lower_index: FxHashMap<String, String>,
    ore_names_sorted: Vec<String>,
    ore_names_desc: Vec<(String, String)>, // (lower, canonical), sorted by len desc then canonical asc
    item_price_lower_index: FxHashMap<String, (String, f64, f64)>,
    item_price_sorted: Vec<(String, String, f64, f64)>, // (lower, canonical, price, vol), sorted by canonical asc
}

static MARKET_DATA: OnceLock<MarketIndex> = OnceLock::new();

/// Returns the lazily initialized global [`MarketIndex`].
pub fn market_data() -> &'static MarketIndex {
    MARKET_DATA.get_or_init(MarketIndex::load_embedded)
}

/// Lowercase ore lookup map, alphabetically sorted ore names, and length-descending `(lower, canonical)` pairs.
type OreIndexBundle = (
    FxHashMap<String, String>,
    Vec<String>,
    Vec<(String, String)>,
);

/// Lowercase item price lookup map and length-descending `(lower, canonical, price, volume)` list.
type ItemPriceIndexBundle = (
    FxHashMap<String, (String, f64, f64)>,
    Vec<(String, String, f64, f64)>,
);

/// Builds the lowercase lookup map and sorted ore name tables from the reprocessing dataset.
fn build_ore_indexes(ore_table: &HashMap<String, HashMap<String, f64>>) -> OreIndexBundle {
    let ore_count = ore_table.len();
    let mut ore_lower_index = FxHashMap::with_capacity_and_hasher(ore_count, Default::default());
    let mut ore_names_sorted = Vec::with_capacity(ore_count);
    let mut ore_names_desc = Vec::with_capacity(ore_count);

    for name in ore_table.keys() {
        let lower = name.to_lowercase();
        ore_lower_index.insert(lower.clone(), name.clone());
        ore_names_sorted.push(name.clone());
        ore_names_desc.push((lower, name.clone()));
    }
    ore_names_sorted.sort();
    ore_names_desc.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.1.cmp(&b.1)));

    ore_lower_index.shrink_to_fit();
    ore_names_sorted.shrink_to_fit();
    ore_names_desc.shrink_to_fit();
    (ore_lower_index, ore_names_sorted, ore_names_desc)
}

/// Builds the combined lowercase price map and sorted price list from the Jita price
/// snapshot (lowest precedence), minerals, and baseline items (highest precedence).
fn build_item_price_indexes(
    market: &MarketDataset,
    snapshot: &HashMap<String, f64>,
) -> ItemPriceIndexBundle {
    let price_cap =
        market.baseline_item_prices.len() + market.mineral_prices.len() + snapshot.len();
    let mut item_price_lower_index =
        FxHashMap::with_capacity_and_hasher(price_cap, Default::default());

    for (name, &price) in snapshot {
        if price.is_finite() && price > 0.0 {
            item_price_lower_index.insert(name.to_lowercase(), (name.clone(), price, 1.0));
        }
    }
    for (name, &price) in &market.mineral_prices {
        item_price_lower_index.insert(name.to_lowercase(), (name.clone(), price, 0.01));
    }
    for (name, &price) in &market.baseline_item_prices {
        item_price_lower_index.insert(name.to_lowercase(), (name.clone(), price, 1.0));
    }

    let mut item_price_sorted: Vec<(String, String, f64, f64)> = item_price_lower_index
        .iter()
        .map(|(k_low, (canon, price, vol))| (k_low.clone(), canon.clone(), *price, *vol))
        .collect();
    item_price_sorted.sort_by(|a, b| a.1.cmp(&b.1));

    item_price_lower_index.shrink_to_fit();
    item_price_sorted.shrink_to_fit();
    (item_price_lower_index, item_price_sorted)
}

/// Strips a leading `"batch compressed "` or `"compressed "` prefix from a lowercase ore query.
fn strip_compressed_prefix(lower: &str) -> (bool, &str) {
    if let Some(rest) = lower.strip_prefix("batch compressed ") {
        (true, rest.trim())
    } else if let Some(rest) = lower.strip_prefix("compressed ") {
        (true, rest.trim())
    } else {
        (false, lower)
    }
}

impl MarketIndex {
    /// Parses the embedded `data/market.json` asset and constructs ore and item price indexes.
    fn load_embedded() -> Self {
        let mut market: MarketDataset =
            parse_json_sde("data/market.json", include_str!("../../data/market.json"));
        market.mineral_prices.shrink_to_fit();
        market.ore_reprocessing_table.shrink_to_fit();
        market.baseline_item_prices.shrink_to_fit();
        market.hauler_capacities.shrink_to_fit();

        let mut item_price_snapshot: MarketPriceSnapshot = parse_json_sde(
            "data/market_prices.json",
            include_str!("../../data/market_prices.json"),
        );
        item_price_snapshot.prices.shrink_to_fit();

        let (ore_lower_index, ore_names_sorted, ore_names_desc) =
            build_ore_indexes(&market.ore_reprocessing_table);
        let (item_price_lower_index, item_price_sorted) =
            build_item_price_indexes(&market, &item_price_snapshot.prices);

        Self {
            dataset: market,
            item_price_snapshot,
            ore_lower_index,
            ore_names_sorted,
            ore_names_desc,
            item_price_lower_index,
            item_price_sorted,
        }
    }

    /// Looks up an ore's reprocessing yields, returning `(canonical_name, yields, is_compressed)`.
    pub fn lookup_ore(&self, query: &str) -> Option<(&str, &HashMap<String, f64>, bool)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        with_lower_ascii(q, |lower| {
            let (is_compressed, base_query) = strip_compressed_prefix(lower);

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

    /// Looks up a baseline item or mineral price, returning `(canonical_name, unit_price, unit_volume_m3)`.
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

    /// Returns a cloned, alphabetically sorted list of all canonical ore names.
    pub fn all_ore_names_sorted(&self) -> Vec<String> {
        self.ore_names_sorted.clone()
    }

    /// Returns a borrowed, alphabetically sorted slice of all canonical ore names.
    pub fn all_ore_names_sorted_slice(&self) -> &[String] {
        &self.ore_names_sorted
    }
}

// ============================================================================
// Planetary Industry (PI) Dataset
// ============================================================================

/// Deserialized Planetary Industry (PI) tier volumes, export prices, and schematic recipes.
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

/// Returns the lazily initialized global [`PiDataset`].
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

/// Static wormhole signature metadata (destination, mass limits, and lifetime).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WormholeTypeInfo {
    pub dest: String,
    pub source_class: String,
    pub max_mass_kg: u64,
    pub jump_mass_kg: u64,
    pub lifetime_hours: u32,
}

/// Wormhole system anomaly weather effect description and per-class modifiers.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WeatherPhenomenon {
    pub description: String,
    pub effects: HashMap<String, HashMap<String, f64>>,
}

/// Wormhole security class identifier, represented either numerically (`1..=6`) or by label (e.g. `"Thera"`).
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
        /// Serde visitor accepting integer or string wormhole class representations.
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

/// Canonical J-space wormhole system entry with class, statics, weather effect, and region.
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
    /// Formats the wormhole class as a display label (e.g. `"C3"` or `"Thera"`).
    pub fn class_label(&self) -> String {
        match &self.wh_class {
            WhClass::Numeric(n) => format!("C{}", n),
            WhClass::Label(s) => s.clone(),
        }
    }
}

/// Deserialized wormhole static data containing wormhole types, weather effects, and J-space systems.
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

/// Returns the lazily initialized global [`WormholeDataset`].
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
// Volume & Tier Price Heuristic Rules
// ============================================================================

/// Base per-unit raw volumes (m³) for the 17 EVE ore classes (checked in order; compressed is 1/100th).
const ORE_BASE_VOLUMES_M3: &[(&str, f64)] = &[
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

/// Packaged ship hull volumes (m³) ordered from largest to smallest class precedence.
const SHIP_CLASS_VOLUMES_M3: &[(&[&str], f64)] = &[
    (
        &[
            "titan",
            "supercarrier",
            "dreadnought",
            "carrier",
            "force auxiliary",
            "freighter",
        ],
        1_000_000.0,
    ),
    (&["battleship", "marauder", "black ops"], 50_000.0),
    (&["industrial", "transport", "barge", "exhumer"], 20_000.0),
    (&["battlecruiser", "command ship"], 15_000.0),
    (&["cruiser", "recon", "logistics"], 10_000.0),
    (&["destroyer", "interdictor"], 5_000.0),
];

/// Default packaged ship hull volume (m³) for frigates, shuttles, and other small hulls.
const DEFAULT_SHIP_VOLUME_M3: f64 = 2_500.0;

/// Data-driven category and name keyword rule for item volume estimation.
struct VolumeRule {
    category_keywords: &'static [&'static str],
    name_keywords: &'static [&'static str],
    volume_m3: f64,
}

/// Ordered category/name keyword rules for salvage, missiles, and charges/ammo.
const KEYWORD_VOLUME_RULES: &[VolumeRule] = &[
    VolumeRule {
        category_keywords: &["salvage"],
        name_keywords: &["salvage", "wrecked", "melted", "burned"],
        volume_m3: 0.01,
    },
    VolumeRule {
        category_keywords: &["missile"],
        name_keywords: &["missile", "torpedo", "rocket"],
        volume_m3: 0.1,
    },
    VolumeRule {
        category_keywords: &["charge", "ammo"],
        name_keywords: &["ammo", "charge", "crystal", "script"],
        volume_m3: 0.05,
    },
];

/// Ordered keyword-to-price rules for officer, deadspace, and faction fallback pricing.
const TIER_PRICE_RULES: &[(&[&str], f64)] = &[
    (
        &[
            "estamel", "tobias", "chelm", "cormack", "hakim", "setele", "draclira", "ahremen",
            "officer",
        ],
        2_500_000_000.0,
    ),
    (
        &[
            "a-type", "b-type", "c-type", "x-type", "gisti", "pithi", "corpi", "centi", "coreli",
        ],
        180_000_000.0,
    ),
    (
        &[
            "federation navy",
            "caldari navy",
            "imperial navy",
            "republic fleet",
            "domination",
            "dread guristas",
            "dark blood",
            "shadow serpentis",
            "true sansha",
        ],
        45_000_000.0,
    ),
];

/// Returns `true` if `haystack` contains any substring from `needles`.
fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

/// Estimates per-unit ore volume (m³) from a lowercase item name, scaling compressed ore by 1/100th.
fn estimate_ore_volume_m3(low: &str) -> Option<f64> {
    let is_comp = low.starts_with("compressed ") || low.starts_with("batch compressed ");
    for &(keyword, base_vol) in ORE_BASE_VOLUMES_M3 {
        if low.contains(keyword) {
            return Some(if is_comp {
                (base_vol / 100.0).max(0.01)
            } else {
                base_vol
            });
        }
    }
    None
}

/// Maps an EVE ship class string to its packaged hull volume (m³).
fn estimate_ship_class_volume_m3(ship_class: &str) -> f64 {
    let cls = ship_class.to_ascii_lowercase();
    for &(keywords, volume_m3) in SHIP_CLASS_VOLUMES_M3 {
        if contains_any(&cls, keywords) {
            return volume_m3;
        }
    }
    DEFAULT_SHIP_VOLUME_M3
}

/// Matches a lowercase item name and category hint against [`KEYWORD_VOLUME_RULES`].
fn estimate_keyword_volume_m3(low: &str, cat: &str) -> Option<f64> {
    KEYWORD_VOLUME_RULES.iter().find_map(|rule| {
        if contains_any(cat, rule.category_keywords) || contains_any(low, rule.name_keywords) {
            Some(rule.volume_m3)
        } else {
            None
        }
    })
}

/// Returns `true` when a lowercase item name carries a Tech I or Tech II roman numeral marker.
fn is_tech_tier_module_name(low: &str) -> bool {
    low.ends_with(" ii") || low.contains(" ii ") || low.ends_with(" i") || low.contains(" i ")
}

// ============================================================================
// Backward-Compatible Unified Offline SDE Facade
// ============================================================================

/// Unified facade exposing static references to all lazily loaded offline SDE datasets.
pub struct EveData {
    pub ships: &'static ShipsDataset,
    pub modules: &'static ModulesDataset,
    pub market: &'static MarketDataset,
    pub pi: &'static PiDataset,
    pub wormhole: &'static WormholeDataset,
}

static EVE_DATA: OnceLock<EveData> = OnceLock::new();

/// Returns the lazily initialized global [`EveData`] facade.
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
    /// Performs a case-insensitive exact lookup for a ship by name.
    pub fn lookup_ship(&self, query: &str) -> Option<(&str, &ShipInfo)> {
        ships_data().lookup_ship(query)
    }

    /// Looks up an exact ship fitting profile (currently returns `None` in the compact binary SDE).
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

    /// Looks up a baseline item or mineral price, returning `(canonical_name, unit_price, unit_volume_m3)`.
    pub fn lookup_item_price(&self, query: &str) -> Option<(&str, f64, f64)> {
        market_data().lookup_item_price(query)
    }

    /// Returns the bundled Jita 4-4 price snapshot prices keyed by item name.
    pub fn item_price_snapshot(&self) -> &HashMap<String, f64> {
        &market_data().item_price_snapshot.prices
    }

    /// Returns all canonical ship names sorted by length descending, then lexicographically.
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

    /// Returns `true` if `trimmed` matches a known mineral name or `cat` hints at minerals.
    fn is_mineral(&self, trimmed: &str, cat: &str) -> bool {
        self.market
            .mineral_prices
            .keys()
            .any(|m| m.eq_ignore_ascii_case(trimmed))
            || cat.contains("mineral")
    }

    /// Estimates packaged ship hull volume (m³) if `name` matches a known ship.
    fn estimate_ship_volume_m3(&self, name: &str) -> Option<f64> {
        let (_, ship) = self.lookup_ship(name)?;
        Some(estimate_ship_class_volume_m3(&ship.ship_class))
    }

    /// Estimates per-unit volume (m³) if `trimmed` matches a known Planetary Industry commodity.
    fn estimate_pi_volume_m3(&self, trimmed: &str) -> Option<f64> {
        let lookup =
            |tier: &str, default: f64| *self.pi.tier_volumes_m3.get(tier).unwrap_or(&default);
        if self
            .pi
            .p4_recipes
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return Some(lookup("P4", 100.0));
        }
        if self
            .pi
            .p3_recipes
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return Some(lookup("P3", 6.0));
        }
        if self
            .pi
            .p2_recipes
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return Some(lookup("P2", 1.5));
        }
        if self
            .pi
            .p1_to_p0_map
            .keys()
            .any(|k| k.eq_ignore_ascii_case(trimmed))
        {
            return Some(lookup("P1", 0.38));
        }
        None
    }

    /// Estimate per-unit packaged/unpacked volume (m³) using ore tables, ship hull classes,
    /// and EVE category heuristics (replaces flat `1.0 m³` fallback).
    pub fn estimate_item_volume_m3(&self, name: &str, category_hint: Option<&str>) -> f64 {
        let trimmed = name.trim();
        let low = trimmed.to_ascii_lowercase();
        let cat = category_hint.unwrap_or("").to_ascii_lowercase();

        if self.is_mineral(trimmed, &cat) {
            return 0.01;
        }
        if let Some(vol) = estimate_ore_volume_m3(&low) {
            return vol;
        }
        if let Some(vol) = self.estimate_ship_volume_m3(name) {
            return vol;
        }
        if let Some(vol) = self.estimate_pi_volume_m3(trimmed) {
            return vol;
        }
        if let Some(vol) = estimate_keyword_volume_m3(&low, &cat) {
            return vol;
        }
        if cat.contains("drone")
            || self.lookup_module_exact(name).is_some()
            || is_tech_tier_module_name(&low)
        {
            return 5.0;
        }
        1.0
    }

    /// Optional tier-based fallback price estimate for items absent from the offline SDE price index.
    pub fn estimate_tier_fallback_price(name: &str) -> f64 {
        let low = name.to_ascii_lowercase();
        for &(keywords, price) in TIER_PRICE_RULES {
            if contains_any(&low, keywords) {
                return price;
            }
        }
        if low.ends_with(" ii") {
            2_500_000.0
        } else {
            100_000.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn estimate_volume_minerals_and_category_hint() {
        let data = eve_data();
        assert_close(data.estimate_item_volume_m3("Tritanium", None), 0.01);
        assert_close(data.estimate_item_volume_m3("  tritanium  ", None), 0.01);
        assert_close(
            data.estimate_item_volume_m3("Unknown Alloy", Some("Mineral")),
            0.01,
        );
    }

    #[test]
    fn estimate_volume_raw_and_compressed_ores() {
        let data = eve_data();
        assert_close(data.estimate_item_volume_m3("Veldspar", None), 0.1);
        assert_close(
            data.estimate_item_volume_m3("Compressed Veldspar", None),
            0.01,
        );
        assert_close(
            data.estimate_item_volume_m3("Batch Compressed Veldspar", None),
            0.01,
        );
        assert_close(data.estimate_item_volume_m3("Dark Ochre", None), 8.0);
        assert_close(
            data.estimate_item_volume_m3("Compressed Dark Ochre", None),
            0.08,
        );
        assert_close(data.estimate_item_volume_m3("Mercoxit", None), 40.0);
        assert_close(
            data.estimate_item_volume_m3("Compressed Mercoxit", None),
            0.4,
        );
        assert_close(data.estimate_item_volume_m3("Spodumain", None), 16.0);
    }

    #[test]
    fn estimate_volume_ship_classes_and_embedded_hulls() {
        assert_close(estimate_ship_class_volume_m3("Titan"), 1_000_000.0);
        assert_close(estimate_ship_class_volume_m3("Supercarrier"), 1_000_000.0);
        assert_close(estimate_ship_class_volume_m3("Freighter"), 1_000_000.0);
        assert_close(estimate_ship_class_volume_m3("Battleship"), 50_000.0);
        assert_close(estimate_ship_class_volume_m3("Marauder"), 50_000.0);
        assert_close(estimate_ship_class_volume_m3("Mining Barge"), 20_000.0);
        assert_close(estimate_ship_class_volume_m3("Battlecruiser"), 15_000.0);
        assert_close(estimate_ship_class_volume_m3("Command Ship"), 15_000.0);
        assert_close(estimate_ship_class_volume_m3("Cruiser"), 10_000.0);
        assert_close(estimate_ship_class_volume_m3("Force Recon Ship"), 10_000.0);
        assert_close(estimate_ship_class_volume_m3("Destroyer"), 5_000.0);
        assert_close(estimate_ship_class_volume_m3("Interdictor"), 5_000.0);
        assert_close(estimate_ship_class_volume_m3("Frigate"), 2_500.0);

        let data = eve_data();
        if let Some((name, info)) = data
            .ships
            .ship_database
            .iter()
            .find(|(name, _)| estimate_ore_volume_m3(&name.to_ascii_lowercase()).is_none())
        {
            let expected = estimate_ship_class_volume_m3(&info.ship_class);
            assert_close(data.estimate_item_volume_m3(name, None), expected);
        }
    }

    #[test]
    fn estimate_volume_pi_commodities() {
        let data = eve_data();
        if let Some(p4) = data.pi.p4_recipes.keys().next() {
            let expected = *data.pi.tier_volumes_m3.get("P4").unwrap_or(&100.0);
            assert_close(data.estimate_item_volume_m3(p4, None), expected);
        }
        if let Some(p3) = data.pi.p3_recipes.keys().next() {
            let expected = *data.pi.tier_volumes_m3.get("P3").unwrap_or(&6.0);
            assert_close(data.estimate_item_volume_m3(p3, None), expected);
        }
        if let Some(p2) = data.pi.p2_recipes.keys().next() {
            let expected = *data.pi.tier_volumes_m3.get("P2").unwrap_or(&1.5);
            assert_close(data.estimate_item_volume_m3(p2, None), expected);
        }
        if let Some(p1) = data.pi.p1_to_p0_map.keys().next() {
            let expected = *data.pi.tier_volumes_m3.get("P1").unwrap_or(&0.38);
            assert_close(data.estimate_item_volume_m3(p1, None), expected);
        }
    }

    #[test]
    fn estimate_volume_keyword_and_category_heuristics() {
        let data = eve_data();
        // Salvage
        assert_close(
            data.estimate_item_volume_m3("Burned Logic Circuit", None),
            0.01,
        );
        assert_close(
            data.estimate_item_volume_m3("Wrecked Hull Section", None),
            0.01,
        );
        assert_close(
            data.estimate_item_volume_m3("Unknown Part", Some("Salvaged Materials")),
            0.01,
        );
        // Missiles / Torpedoes / Rockets
        assert_close(
            data.estimate_item_volume_m3("Scourge Heavy Missile", None),
            0.1,
        );
        assert_close(data.estimate_item_volume_m3("Nova Torpedo", None), 0.1);
        assert_close(data.estimate_item_volume_m3("Inferno Rocket", None), 0.1);
        // Charges / Ammo / Crystals / Scripts
        assert_close(
            data.estimate_item_volume_m3("Antimatter Charge S", None),
            0.05,
        );
        assert_close(
            data.estimate_item_volume_m3("Multifrequency S Crystal", None),
            0.05,
        );
        assert_close(
            data.estimate_item_volume_m3("Tracking Speed Script", None),
            0.05,
        );
        assert_close(
            data.estimate_item_volume_m3("Generic Shell", Some("Hybrid Ammo")),
            0.05,
        );
        // Drones & Tech I / Tech II modules
        assert_close(
            data.estimate_item_volume_m3("Hobgoblin", Some("Combat Drone")),
            5.0,
        );
        assert_close(data.estimate_item_volume_m3("Damage Control II", None), 5.0);
        assert_close(data.estimate_item_volume_m3("1MN Afterburner I", None), 5.0);
        assert_close(
            data.estimate_item_volume_m3("Medium Shield Extender II Blueprint", None),
            5.0,
        );
    }

    #[test]
    fn estimate_volume_precedence_and_fallbacks() {
        let data = eve_data();
        // Empty and unrecognized items fall back to 1.0 m³
        assert_close(data.estimate_item_volume_m3("", None), 1.0);
        assert_close(data.estimate_item_volume_m3("   ", None), 1.0);
        assert_close(
            data.estimate_item_volume_m3("Exotic Dancers, Male", None),
            1.0,
        );

        // Precedence: Mineral > Ore > Ship > PI > Salvage > Missile > Charge/Ammo > Drone/Module
        assert_close(
            data.estimate_item_volume_m3("Something II", Some("Mineral")),
            0.01,
        );
        assert_close(
            data.estimate_item_volume_m3("Burned Missile Launcher II", None),
            0.01,
        );
        assert_close(data.estimate_item_volume_m3("Missile Charge II", None), 0.1);
    }

    #[test]
    fn estimate_tier_fallback_price_tiers() {
        assert_close(
            EveData::estimate_tier_fallback_price("Estamel's Modified Invulnerability Field"),
            2_500_000_000.0,
        );
        assert_close(
            EveData::estimate_tier_fallback_price("Gistii A-Type Small Shield Booster"),
            180_000_000.0,
        );
        assert_close(
            EveData::estimate_tier_fallback_price("Caldari Navy Ballistic Control System"),
            45_000_000.0,
        );
        assert_close(
            EveData::estimate_tier_fallback_price("Damage Control II"),
            2_500_000.0,
        );
        assert_close(
            EveData::estimate_tier_fallback_price("Standard Unknown Item"),
            100_000.0,
        );
    }

    #[test]
    fn market_price_snapshot_covers_common_items() {
        let data = eve_data();
        assert!(data.item_price_snapshot().len() > 15_000);
        for name in [
            "Burned Logic Circuit",
            "Scourge Heavy Missile",
            "Hobgoblin II",
            "Damage Control II",
            "Mobile Depot",
        ] {
            let (_, price, _) = data.lookup_item_price(name).expect(name);
            assert!(
                price > 0.0,
                "expected positive price for {name}, got {price}"
            );
        }
    }

    #[test]
    fn market_price_snapshot_precedence_keeps_curated_mineral_and_ore() {
        let data = eve_data();
        let (_, price, vol) = data.lookup_item_price("Tritanium").expect("Tritanium");
        assert_close(price, 3.88);
        assert_close(vol, 0.01);
        let (_, price, vol) = data.lookup_item_price("Veldspar").expect("Veldspar");
        assert_close(price, 14.5);
        assert_close(vol, 1.0);
    }

    #[test]
    fn market_price_snapshot_does_not_price_unknowns() {
        let data = eve_data();
        assert!(
            data.lookup_item_price("Totally Not A Real Item 9000")
                .is_none()
        );
    }
}
