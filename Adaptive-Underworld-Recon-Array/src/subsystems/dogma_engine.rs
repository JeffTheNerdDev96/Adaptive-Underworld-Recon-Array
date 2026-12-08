// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Full EVE Online Dogma Calculation Engine in pure Rust.
// Backed 100% by official CCP Static Data Export (data/eve_dogma.json).

//! Full offline CCP SDE Dogma calculation engine: modifier graph evaluation, stacking penalties, DPS/EHP/mobility, and event-driven capacitor simulation.

use crate::core::eve_data::ResistProfile;
use serde::Deserialize;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::OnceLock;

// Category IDs
pub const CAT_SHIP: i32 = 6;
pub const CAT_MODULE: i32 = 7;
pub const CAT_CHARGE: i32 = 8;
pub const CAT_SKILL: i32 = 16;
pub const CAT_DRONE: i32 = 18;
pub const CAT_IMPLANT: i32 = 20;
pub const CAT_SUBSYSTEM: i32 = 32;

// Slot / Hardpoint / Core Effect IDs
pub const EFF_LO_POWER: i32 = 11;
pub const EFF_HI_POWER: i32 = 12;
pub const EFF_MED_POWER: i32 = 13;
pub const EFF_ONLINE: i32 = 16;
pub const EFF_LAUNCHER_FITTED: i32 = 40;
pub const EFF_TURRET_FITTED: i32 = 42;
pub const EFF_SKILL_EFFECT: i32 = 132;
pub const EFF_DAMAGE_CONTROL: i32 = 2302;
pub const EFF_RIG_SLOT: i32 = 2663;
pub const EFF_SUBSYSTEM: i32 = 3772;
pub const EFF_HARDPOINT_MODIFIER: i32 = 3773;
pub const EFF_SLOT_MODIFIER: i32 = 3774;
pub const EFF_ADAPTIVE_ARMOR_HARDENER: i32 = 4928;
pub const EFF_SHIELD_BOOSTING: i32 = 4;
pub const EFF_ARMOR_REPAIR: i32 = 27;
pub const EFF_POWER_BOOSTER: i32 = 48;
pub const EFF_FUELED_SHIELD_BOOSTING: i32 = 4936;
pub const EFF_FUELED_ARMOR_REPAIR: i32 = 5275;
pub const EFF_MWD: i32 = 6730;
pub const EFF_AB: i32 = 6731;

// Core Dogma Attribute IDs
pub const ATTR_MASS: i32 = 4;
pub const ATTR_CAP_NEED: i32 = 6;
pub const ATTR_HP: i32 = 9;
pub const ATTR_POWER_OUTPUT: i32 = 11;
pub const ATTR_LOW_SLOTS: i32 = 12;
pub const ATTR_MED_SLOTS: i32 = 13;
pub const ATTR_HI_SLOTS: i32 = 14;
pub const ATTR_SPEED_FACTOR: i32 = 20;
pub const ATTR_POWER: i32 = 30;
pub const ATTR_MAX_VELOCITY: i32 = 37;
pub const ATTR_CPU_OUTPUT: i32 = 48;
pub const ATTR_CPU: i32 = 50;
pub const ATTR_SPEED: i32 = 51;
pub const ATTR_MAX_RANGE: i32 = 54;
pub const ATTR_RECHARGE_RATE: i32 = 55;
pub const ATTR_DAMAGE_MULT: i32 = 64;
pub const ATTR_CAP_BONUS: i32 = 67;
pub const ATTR_SHIELD_BONUS: i32 = 68;
pub const ATTR_AGILITY: i32 = 70;
pub const ATTR_DURATION: i32 = 73;
pub const ATTR_MAX_TARGET_RANGE: i32 = 76;
pub const ATTR_ARMOR_DAMAGE_AMOUNT: i32 = 84;
pub const ATTR_LAUNCHER_SLOTS: i32 = 101;
pub const ATTR_TURRET_SLOTS: i32 = 102;
pub const ATTR_HULL_KIN_RES: i32 = 109;
pub const ATTR_HULL_THM_RES: i32 = 110;
pub const ATTR_HULL_EXP_RES: i32 = 111;
pub const ATTR_HULL_EM_RES: i32 = 113;
pub const ATTR_EM_DMG: i32 = 114;
pub const ATTR_EXP_DMG: i32 = 116;
pub const ATTR_KIN_DMG: i32 = 117;
pub const ATTR_THM_DMG: i32 = 118;
pub const ATTR_CHARGE_SIZE: i32 = 128;
pub const ATTR_FALLOFF: i32 = 158;
pub const ATTR_TRACKING_SPEED: i32 = 160;
pub const ATTR_MAX_LOCKED_TARGETS: i32 = 192;
pub const ATTR_SCAN_RADAR: i32 = 208;
pub const ATTR_SCAN_LADAR: i32 = 209;
pub const ATTR_SCAN_MAGNETOMETRIC: i32 = 210;
pub const ATTR_SCAN_GRAVIMETRIC: i32 = 211;
pub const ATTR_MISSILE_DMG_MULT: i32 = 212;
pub const ATTR_SHIELD_CAPACITY: i32 = 263;
pub const ATTR_ARMOR_HP: i32 = 265;
pub const ATTR_ARMOR_EM_RES: i32 = 267;
pub const ATTR_ARMOR_EXP_RES: i32 = 268;
pub const ATTR_ARMOR_KIN_RES: i32 = 269;
pub const ATTR_ARMOR_THM_RES: i32 = 270;
pub const ATTR_SHIELD_EM_RES: i32 = 271;
pub const ATTR_SHIELD_EXP_RES: i32 = 272;
pub const ATTR_SHIELD_KIN_RES: i32 = 273;
pub const ATTR_SHIELD_THM_RES: i32 = 274;
pub const ATTR_SKILL_LEVEL: i32 = 280;
pub const ATTR_EXPLOSION_DELAY: i32 = 281;
pub const ATTR_DRONE_CAPACITY: i32 = 283;
pub const ATTR_SHIELD_RECHARGE_RATE: i32 = 479;
pub const ATTR_CAP_CAPACITY: i32 = 482;
pub const ATTR_SIG_RADIUS: i32 = 552;
pub const ATTR_SIG_RADIUS_BONUS: i32 = 554;
pub const ATTR_SCAN_RESOLUTION: i32 = 564;
pub const ATTR_SPEED_BOOST_FACTOR: i32 = 567;
pub const ATTR_WARP_SPEED_MULT: i32 = 600;
pub const ATTR_REACTIVATION_DELAY: i32 = 669;
pub const ATTR_MASS_ADDITION: i32 = 796;
pub const ATTR_UPGRADE_CAPACITY: i32 = 1132;
pub const ATTR_RIG_SLOTS: i32 = 1137;
pub const ATTR_UPGRADE_COST: i32 = 1153;
pub const ATTR_DRONE_BANDWIDTH: i32 = 1271;
pub const ATTR_DRONE_BANDWIDTH_USED: i32 = 1272;
pub const ATTR_BASE_WARP_SPEED: i32 = 1281;
pub const ATTR_SUBSYSTEM_SLOTS: i32 = 1367;
pub const ATTR_MAX_GROUP_FITTED: i32 = 1544;
pub const ATTR_RIG_SIZE: i32 = 1547;
pub const ATTR_CHARGED_ARMOR_DMG_MULT: i32 = 1886;

const REQUIRED_SKILL_ATTRS: [i32; 6] = [182, 183, 184, 1285, 1289, 1290];
const CHARGE_GROUP_ATTRS: [i32; 5] = [604, 605, 606, 609, 610];

// Operator constants
const OP_PRE_ASSIGN: i32 = -1;
const OP_PRE_MUL: i32 = 0;
const OP_PRE_DIV: i32 = 1;
const OP_MOD_ADD: i32 = 2;
const OP_MOD_SUB: i32 = 3;
const OP_POST_MUL: i32 = 4;
const OP_POST_DIV: i32 = 5;
const OP_POST_PERCENT: i32 = 6;
const OP_POST_ASSIGN: i32 = 7;

// ============================================================================
// Raw JSON Schema & Indexed In-Memory Store
// ============================================================================

type RawModifierTuple = (String, String, i32, i32, i32, i32, i32);
type RawEffectEntry = (i32, i32, i32, Vec<RawModifierTuple>);
type RawTypeEntry = (
    i32,
    String,
    i32,
    i32,
    f64,
    f64,
    f64,
    Vec<(i32, f64)>,
    Vec<i32>,
);

#[derive(Deserialize)]
struct RawDogmaJson {
    groups: HashMap<String, (i32, String)>,
    attributes: HashMap<String, (f64, i32, i32)>,
    effects: HashMap<String, RawEffectEntry>,
    types: Vec<RawTypeEntry>,
}

#[derive(Debug, Clone)]
pub struct DogmaAttrDef {
    pub default_value: f64,
    pub stackable: bool,
}

#[derive(Debug, Clone)]
pub struct DogmaModifierDef {
    pub func: String,
    pub domain: String,
    pub modified_attr: i32,
    pub modifying_attr: i32,
    pub operation: i32,
    pub group_id: i32,
    pub skill_type_id: i32,
}

#[derive(Debug, Clone)]
pub struct DogmaEffectDef {
    pub effect_category: i32,
    pub duration_attr: i32,
    pub discharge_attr: i32,
    pub modifiers: Vec<DogmaModifierDef>,
}

#[derive(Debug, Clone)]
pub struct EveDogmaType {
    pub type_id: i32,
    pub name: String,
    pub group_id: i32,
    pub category_id: i32,
    pub mass: f64,
    pub volume: f64,
    pub capacity: f64,
    pub attrs: HashMap<i32, f64>,
    pub effects: Vec<i32>,
}

pub struct DogmaSde {
    pub groups: HashMap<i32, (i32, String)>,
    pub attributes: HashMap<i32, DogmaAttrDef>,
    pub effects: HashMap<i32, DogmaEffectDef>,
    pub types: HashMap<i32, EveDogmaType>,
    pub name_lower_to_id: HashMap<String, i32>,
    pub norm_to_id: HashMap<String, i32>,
    pub types_by_group: HashMap<i32, Vec<i32>>,
    pub skill_ids: Vec<i32>,
}

fn norm_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

impl DogmaSde {
    fn load() -> Self {
        let raw_str = include_str!("../../data/eve_dogma.json");
        let raw: RawDogmaJson = serde_json::from_str(raw_str).unwrap_or_else(|e| {
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::DogmaEvalError,
                "DogmaSde::load",
                &format!("Failed to parse embedded eve_dogma.json: {}", e),
            );
            panic!("valid embedded eve_dogma.json: {}", e);
        });

        let mut groups = HashMap::with_capacity(raw.groups.len());
        for (k, v) in raw.groups {
            if let Ok(gid) = k.parse::<i32>() {
                groups.insert(gid, v);
            }
        }

        let mut attributes = HashMap::with_capacity(raw.attributes.len());
        for (k, (def_v, _hig, stackable)) in raw.attributes {
            if let Ok(aid) = k.parse::<i32>() {
                attributes.insert(
                    aid,
                    DogmaAttrDef {
                        default_value: def_v,
                        stackable: stackable != 0,
                    },
                );
            }
        }

        let mut effects = HashMap::with_capacity(raw.effects.len());
        for (k, (ecat, dur, dis, mods)) in raw.effects {
            if let Ok(eid) = k.parse::<i32>() {
                let modifiers = mods
                    .into_iter()
                    .map(
                        |(
                            func,
                            domain,
                            modified_attr,
                            modifying_attr,
                            operation,
                            group_id,
                            skill_type_id,
                        )| {
                            DogmaModifierDef {
                                func,
                                domain,
                                modified_attr,
                                modifying_attr,
                                operation,
                                group_id,
                                skill_type_id,
                            }
                        },
                    )
                    .collect();
                effects.insert(
                    eid,
                    DogmaEffectDef {
                        effect_category: ecat,
                        duration_attr: dur,
                        discharge_attr: dis,
                        modifiers,
                    },
                );
            }
        }

        let mut types = HashMap::with_capacity(raw.types.len());
        let mut name_lower_to_id = HashMap::with_capacity(raw.types.len());
        let mut norm_to_id = HashMap::with_capacity(raw.types.len());
        let mut types_by_group: HashMap<i32, Vec<i32>> = HashMap::new();
        let mut skill_ids = Vec::with_capacity(600);

        for (tid, name, gid, cid, mass, vol, cap, attrs_vec, effs_vec) in raw.types {
            let mut attrs: HashMap<i32, f64> = attrs_vec.into_iter().collect();
            if mass > 0.0 && attrs.get(&ATTR_MASS).copied().unwrap_or(0.0) <= 0.0 {
                attrs.insert(ATTR_MASS, mass);
            }
            let lower = name.to_lowercase();
            name_lower_to_id.insert(lower, tid);
            let nk = norm_key(&name);
            if !nk.is_empty() {
                norm_to_id.entry(nk).or_insert(tid);
            }
            types_by_group.entry(gid).or_default().push(tid);
            if cid == CAT_SKILL {
                skill_ids.push(tid);
            }
            types.insert(
                tid,
                EveDogmaType {
                    type_id: tid,
                    name,
                    group_id: gid,
                    category_id: cid,
                    mass,
                    volume: vol,
                    capacity: cap,
                    attrs,
                    effects: effs_vec,
                },
            );
        }

        Self {
            groups,
            attributes,
            effects,
            types,
            name_lower_to_id,
            norm_to_id,
            types_by_group,
            skill_ids,
        }
    }

    pub fn resolve_type(&self, name: &str, category_filter: Option<i32>) -> Option<&EveDogmaType> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let low = trimmed.to_lowercase();
        if let Some(&tid) = self.name_lower_to_id.get(&low)
            && let Some(t) = self.types.get(&tid)
            && (category_filter.is_none() || category_filter == Some(t.category_id))
        {
            return Some(t);
        }
        let nk = norm_key(trimmed);
        if let Some(&tid) = self.norm_to_id.get(&nk)
            && let Some(t) = self.types.get(&tid)
            && (category_filter.is_none() || category_filter == Some(t.category_id))
        {
            return Some(t);
        }
        None
    }

    pub fn attr_value(&self, t: &EveDogmaType, attr_id: i32) -> f64 {
        if let Some(&v) = t.attrs.get(&attr_id) {
            return v;
        }
        self.attributes
            .get(&attr_id)
            .map(|a| a.default_value)
            .unwrap_or(0.0)
    }

    pub fn group_name(&self, group_id: i32) -> &str {
        self.groups
            .get(&group_id)
            .map(|(_, n)| n.as_str())
            .unwrap_or("")
    }

    pub fn slot_type(&self, t: &EveDogmaType) -> Option<&'static str> {
        if t.effects.contains(&EFF_HI_POWER) {
            Some("High")
        } else if t.effects.contains(&EFF_MED_POWER) {
            Some("Med")
        } else if t.effects.contains(&EFF_LO_POWER) {
            Some("Low")
        } else if t.effects.contains(&EFF_RIG_SLOT) {
            Some("Rig")
        } else if t.effects.contains(&EFF_SUBSYSTEM) {
            Some("Subsystem")
        } else {
            None
        }
    }

    pub fn is_turret(&self, t: &EveDogmaType) -> bool {
        t.effects.contains(&EFF_TURRET_FITTED)
    }

    pub fn is_launcher(&self, t: &EveDogmaType) -> bool {
        t.effects.contains(&EFF_LAUNCHER_FITTED)
    }

    pub fn is_active_module(&self, t: &EveDogmaType) -> bool {
        for &eid in &t.effects {
            if eid == EFF_ONLINE {
                continue;
            }
            if let Some(ed) = self.effects.get(&eid)
                && matches!(ed.effect_category, 1..=3)
            {
                return true;
            }
        }
        false
    }

    pub fn compatible_charges(&self, module_name: &str) -> Vec<String> {
        let Some(mt) = self.resolve_type(module_name, Some(CAT_MODULE)) else {
            return Vec::new();
        };
        let mut charge_groups = Vec::new();
        for &aid in &CHARGE_GROUP_ATTRS {
            if let Some(&gid) = mt.attrs.get(&aid)
                && gid > 0.0
            {
                charge_groups.push(gid as i32);
            }
        }
        if charge_groups.is_empty() {
            return Vec::new();
        }
        let req_size = mt.attrs.get(&ATTR_CHARGE_SIZE).copied().unwrap_or(0.0) as i32;
        let mod_cap = mt.capacity;
        let mut out = Vec::new();
        for gid in charge_groups {
            if let Some(tids) = self.types_by_group.get(&gid) {
                for &tid in tids {
                    if let Some(ct) = self.types.get(&tid) {
                        if ct.category_id != CAT_CHARGE {
                            continue;
                        }
                        if req_size > 0 {
                            let c_size =
                                ct.attrs.get(&ATTR_CHARGE_SIZE).copied().unwrap_or(0.0) as i32;
                            if c_size > 0 && c_size != req_size {
                                continue;
                            }
                        }
                        if mod_cap > 0.0 && ct.volume > mod_cap {
                            continue;
                        }
                        out.push(ct.name.clone());
                    }
                }
            }
        }
        out.sort();
        out
    }
}

static DOGMA_SDE: OnceLock<DogmaSde> = OnceLock::new();

pub fn dogma_sde() -> &'static DogmaSde {
    DOGMA_SDE.get_or_init(DogmaSde::load)
}

// ============================================================================
// Dogma Calculation Engine
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModState {
    Passive,
    Offline,
    Online,
    Active,
    Overheated,
}

#[derive(Debug, Clone)]
pub struct EngineModuleInput {
    pub name: String,
    pub charge: Option<String>,
    pub state: Option<ModState>,
}

#[derive(Debug, Clone)]
pub struct EngineDroneInput {
    pub name: String,
    pub qty: usize,
    pub active: Option<usize>,
}

/// Per-module Dogma-evaluated telemetry (CPU/PG/Cal/Cap/Range/Tracking/DPS).
#[derive(Debug, Clone, Default)]
pub struct ModuleDogmaSummary {
    pub name: String,
    pub slot: String,
    pub state: String,
    pub cpu: f64,
    pub pg: f64,
    pub cal: f64,
    pub cap_need: f64,
    pub duration_s: f64,
    pub dps: f64,
    pub volley: f64,
    pub optimal_km: f64,
    pub falloff_km: f64,
    pub tracking: f64,
    pub missile_range_km: f64,
}

#[derive(Debug, Clone)]
struct Entity {
    #[allow(dead_code)]
    uid: usize,
    type_id: i32,
    category_id: i32,
    group_id: i32,
    volume: f64,
    base_attrs: HashMap<i32, f64>,
    effects: Vec<i32>,
    required_skills: Vec<i32>,
    state: ModState,
    other_uid: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
struct ModifierSpec {
    source_uid: usize,
    modifying_attr: i32,
    operation: i32,
    effect_id: i32,
    penalized_override: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
struct ModEntry {
    source_uid: usize,
    modifying_attr: i32,
    operation: i32,
    penalized: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DogmaFitResult {
    pub hull_found: bool,
    pub hull_name: String,
    pub high_slots_max: usize,
    pub med_slots_max: usize,
    pub low_slots_max: usize,
    pub rig_slots_max: usize,
    pub sub_slots_max: usize,
    pub cpu_used: f64,
    pub cpu_max: f64,
    pub pg_used: f64,
    pub pg_max: f64,
    pub cal_used: f64,
    pub cal_max: f64,
    pub turrets_used: usize,
    pub turrets_max: usize,
    pub launchers_used: usize,
    pub launchers_max: usize,
    pub shield_hp: f64,
    pub armor_hp: f64,
    pub hull_hp: f64,
    pub shield_resists: ResistProfile,
    pub armor_resists: ResistProfile,
    pub hull_resists: ResistProfile,
    pub shield_ehp: f64,
    pub armor_ehp: f64,
    pub hull_ehp: f64,
    pub total_ehp: f64,
    pub lowest_ehp: f64,
    pub passive_shield_hps: f64,
    pub passive_shield_ehps: f64,
    pub active_shield_hps: f64,
    pub active_shield_ehps: f64,
    pub active_armor_hps: f64,
    pub active_armor_ehps: f64,
    pub total_tank_ehps: f64,
    pub cap_capacity: f64,
    pub cap_recharge_s: f64,
    pub cap_peak_gj_s: f64,
    pub cap_drain_gj_s: f64,
    pub cap_inject_gj_s: f64,
    pub cap_stable: bool,
    pub cap_stable_pct: f64,
    pub cap_lasts_seconds: Option<f64>,
    pub cap_events: Vec<(f64, f64)>,
    pub turret_dps: f64,
    pub missile_dps: f64,
    pub drone_dps: f64,
    pub total_dps: f64,
    pub turret_volley: f64,
    pub missile_volley: f64,
    pub drone_volley: f64,
    pub alpha_volley: f64,
    pub active_drones_count: usize,
    pub active_drones: Vec<(String, usize)>,
    pub drone_bw_used: f64,
    pub drone_bw_max: f64,
    pub drone_bay_used: f64,
    pub drone_bay_max: f64,
    pub cold_velocity: f64,
    pub max_velocity: f64,
    pub align_time_s: f64,
    pub warp_speed: f64,
    pub sig_radius: f64,
    pub lock_range_km: f64,
    pub scan_resolution: f64,
    pub max_locked_targets: usize,
    pub sensor_type: String,
    pub sensor_strength: f64,
    pub modules: Vec<ModuleDogmaSummary>,
    pub warnings: Vec<String>,
}

fn stacking_factor(rank: usize) -> f64 {
    if rank <= 1 {
        return 1.0;
    }
    let n = (rank - 1) as f64;
    (-(n * n) / 7.1289).exp()
}

fn effect_is_active(state: ModState, effect_cat: i32) -> bool {
    if state == ModState::Offline {
        return false;
    }
    match effect_cat {
        0 => true,
        4 => matches!(
            state,
            ModState::Passive | ModState::Online | ModState::Active | ModState::Overheated
        ),
        1..=3 => matches!(state, ModState::Active | ModState::Overheated),
        5 => state == ModState::Overheated,
        _ => false,
    }
}

#[derive(Copy, Clone, PartialEq)]
struct CapEvent {
    time: f64,
    idx: usize,
    period: f64,
    drain: f64,
}

impl Eq for CapEvent {}

impl Ord for CapEvent {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap by time
        other
            .time
            .partial_cmp(&self.time)
            .unwrap_or(Ordering::Equal)
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

impl PartialOrd for CapEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct EngineRuntime<'a> {
    sde: &'a DogmaSde,
    entities: Vec<Entity>,
    modifiers: HashMap<(usize, i32), Vec<ModEntry>>,
    cache: HashMap<(usize, i32), f64>,
    computing: HashSet<(usize, i32)>,
}

impl<'a> EngineRuntime<'a> {
    fn get_base_attr(&self, uid: usize, attr_id: i32) -> f64 {
        if let Some(&v) = self.entities[uid].base_attrs.get(&attr_id) {
            return v;
        }
        self.sde
            .attributes
            .get(&attr_id)
            .map(|a| a.default_value)
            .unwrap_or(0.0)
    }

    fn get_attr(&mut self, uid: usize, attr_id: i32) -> f64 {
        let key = (uid, attr_id);
        if let Some(&cached) = self.cache.get(&key) {
            return cached;
        }
        if self.computing.contains(&key) {
            return self.get_base_attr(uid, attr_id);
        }
        self.computing.insert(key);
        let val = self.compute_attr(uid, attr_id);
        self.computing.remove(&key);
        self.cache.insert(key, val);
        val
    }

    fn compute_attr(&mut self, uid: usize, attr_id: i32) -> f64 {
        let mut val = self.get_base_attr(uid, attr_id);
        let mods = match self.modifiers.get(&(uid, attr_id)) {
            Some(m) if !m.is_empty() => m.clone(),
            _ => return val,
        };

        let mut pre_assign: Option<f64> = None;
        let mut post_assign: Option<f64> = None;
        let mut mod_add = 0.0;
        let mut mod_sub = 0.0;

        let mut pre_unpen = Vec::new();
        let mut pre_pen_pos = Vec::new();
        let mut pre_pen_neg = Vec::new();

        let mut post_unpen = Vec::new();
        let mut post_pen_pos = Vec::new();
        let mut post_pen_neg = Vec::new();

        for m in mods {
            let mv = self.get_attr(m.source_uid, m.modifying_attr);
            match m.operation {
                OP_PRE_ASSIGN => pre_assign = Some(mv),
                OP_POST_ASSIGN => post_assign = Some(mv),
                OP_MOD_ADD => mod_add += mv,
                OP_MOD_SUB => mod_sub += mv,
                OP_PRE_MUL | OP_PRE_DIV => {
                    let mult = if m.operation == OP_PRE_MUL {
                        mv
                    } else if mv != 0.0 {
                        1.0 / mv
                    } else {
                        1.0
                    };
                    if (mult - 1.0).abs() < 1e-12 {
                        continue;
                    }
                    if m.penalized {
                        if mult > 1.0 {
                            pre_pen_pos.push(mult);
                        } else {
                            pre_pen_neg.push(mult);
                        }
                    } else {
                        pre_unpen.push(mult);
                    }
                }
                OP_POST_MUL | OP_POST_DIV | OP_POST_PERCENT => {
                    let mult = match m.operation {
                        OP_POST_MUL => mv,
                        OP_POST_DIV => {
                            if mv != 0.0 {
                                1.0 / mv
                            } else {
                                1.0
                            }
                        }
                        _ => 1.0 + mv / 100.0,
                    };
                    if (mult - 1.0).abs() < 1e-12 {
                        continue;
                    }
                    if m.penalized {
                        if mult > 1.0 {
                            post_pen_pos.push(mult);
                        } else {
                            post_pen_neg.push(mult);
                        }
                    } else {
                        post_unpen.push(mult);
                    }
                }
                _ => {}
            }
        }

        if let Some(pa) = pre_assign {
            val = pa;
        }
        for mult in pre_unpen {
            val *= mult;
        }
        for chain in [&mut pre_pen_pos, &mut pre_pen_neg] {
            if !chain.is_empty() {
                chain.sort_by(|a, b| {
                    (b - 1.0)
                        .abs()
                        .partial_cmp(&(a - 1.0).abs())
                        .unwrap_or(Ordering::Equal)
                });
                for (i, &mult) in chain.iter().enumerate() {
                    val *= 1.0 + (mult - 1.0) * stacking_factor(i + 1);
                }
            }
        }

        val += mod_add - mod_sub;

        for mult in post_unpen {
            val *= mult;
        }
        for chain in [&mut post_pen_pos, &mut post_pen_neg] {
            if !chain.is_empty() {
                chain.sort_by(|a, b| {
                    (b - 1.0)
                        .abs()
                        .partial_cmp(&(a - 1.0).abs())
                        .unwrap_or(Ordering::Equal)
                });
                for (i, &mult) in chain.iter().enumerate() {
                    val *= 1.0 + (mult - 1.0) * stacking_factor(i + 1);
                }
            }
        }

        if let Some(pa) = post_assign {
            val = pa;
        }
        val
    }

    fn add_modifier(&mut self, target_uid: usize, modified_attr: i32, spec: ModifierSpec) {
        let ModifierSpec {
            source_uid,
            modifying_attr,
            operation,
            effect_id,
            penalized_override,
        } = spec;
        let penalized = if let Some(ov) = penalized_override {
            ov
        } else {
            let attr_pen = self
                .sde
                .attributes
                .get(&modified_attr)
                .map(|a| !a.stackable)
                .unwrap_or(false);
            let src = &self.entities[source_uid];
            // Damage Control (60) and Assault Damage Control (1150) are exempt from stacking penalties
            let src_pen = matches!(src.category_id, CAT_MODULE | CAT_CHARGE | CAT_SUBSYSTEM)
                && src.group_id != 60
                && src.group_id != 1150
                && effect_id != EFF_DAMAGE_CONTROL;
            let op_pen = matches!(
                operation,
                OP_PRE_MUL | OP_PRE_DIV | OP_POST_MUL | OP_POST_DIV | OP_POST_PERCENT
            );
            attr_pen && src_pen && op_pen
        };
        self.modifiers
            .entry((target_uid, modified_attr))
            .or_default()
            .push(ModEntry {
                source_uid,
                modifying_attr,
                operation,
                penalized,
            });
    }
}

/// Closed-form event-driven EVE capacitor simulation usable both inside Dogma evaluation
/// and when re-simulating under Wormhole weather (Pulsar / Cataclysmic Variable).
pub fn simulate_capacitor(
    cap_capacity: f64,
    cap_recharge_s: f64,
    cap_events: &[(f64, f64)],
) -> (bool, f64, Option<f64>) {
    if cap_capacity <= 0.0 || cap_events.is_empty() {
        return (true, 100.0, None);
    }
    let mut heap = BinaryHeap::new();
    for (idx, &(period, drain)) in cap_events.iter().enumerate() {
        heap.push(CapEvent {
            time: 0.0,
            idx,
            period,
            drain,
        });
    }
    let mut cap = cap_capacity;
    let mut t_cur = 0.0;
    let t_limit = 7200.0;
    let mut min_cap_seen = cap_capacity;
    let mut min_cap_after = cap_capacity;
    let mut depleted_at: Option<f64> = None;
    let mut steps = 0usize;

    while let Some(ev) = heap.pop() {
        if ev.time > t_limit || steps >= 100_000 {
            break;
        }
        let dt = ev.time - t_cur;
        if dt > 0.0 {
            let u = (cap / cap_capacity).max(0.0).sqrt();
            let u_new = 1.0 + (u - 1.0) * (-5.0 * dt / cap_recharge_s.max(0.1)).exp();
            cap = cap_capacity * u_new * u_new;
            t_cur = ev.time;
        }
        cap = (cap - ev.drain).min(cap_capacity);
        if cap < 0.0 {
            depleted_at = Some(t_cur);
            break;
        }
        if cap < min_cap_seen {
            min_cap_seen = cap;
        }
        if t_cur >= 600.0 && cap < min_cap_after {
            min_cap_after = cap;
        }
        heap.push(CapEvent {
            time: ev.time + ev.period,
            idx: ev.idx,
            period: ev.period,
            drain: ev.drain,
        });
        steps += 1;
    }

    if let Some(dep) = depleted_at {
        (false, 0.0, Some(dep))
    } else {
        let eq = if t_cur >= 600.0 {
            (min_cap_after / cap_capacity) * 100.0
        } else {
            (min_cap_seen / cap_capacity) * 100.0
        };
        (true, eq.clamp(0.0, 100.0), None)
    }
}

pub fn evaluate_dogma_fit(
    hull_name: &str,
    modules: &[EngineModuleInput],
    drones: &[EngineDroneInput],
    skill_level: u8,
) -> DogmaFitResult {
    evaluate_dogma_fit_full(
        hull_name,
        modules,
        drones,
        &[],
        &[],
        skill_level,
        &HashMap::new(),
    )
}

struct BuiltFitEntities {
    entities: Vec<Entity>,
    char_uid: usize,
    ship_uid: usize,
    skill_start: usize,
    skill_end: usize,
    implant_uids: Vec<usize>,
    module_uids: Vec<usize>,
    charge_uids: Vec<usize>,
    drone_uids: Vec<(usize, usize)>,
    owned_uids: Vec<usize>,
    warnings: Vec<String>,
}

fn extract_required_skills(attrs: &HashMap<i32, f64>) -> Vec<i32> {
    REQUIRED_SKILL_ATTRS
        .iter()
        .filter_map(|a| attrs.get(a).copied())
        .filter(|&v| v > 0.0)
        .map(|v| v as i32)
        .collect()
}

struct FitBuildInputs<'a> {
    modules: &'a [EngineModuleInput],
    drones: &'a [EngineDroneInput],
    implants: &'a [String],
    boosters: &'a [String],
    skill_level: u8,
    skill_overrides: &'a HashMap<String, u8>,
}

fn build_fit_entities(
    sde: &DogmaSde,
    ship_type: &EveDogmaType,
    inputs: &FitBuildInputs<'_>,
) -> BuiltFitEntities {
    let FitBuildInputs {
        modules,
        drones,
        implants,
        boosters,
        skill_level,
        skill_overrides,
    } = *inputs;
    let mut entities: Vec<Entity> = Vec::with_capacity(600);

    // 0: Character
    let mut char_attrs = HashMap::new();
    char_attrs.insert(ATTR_MAX_LOCKED_TARGETS, 2.0);
    char_attrs.insert(ATTR_MISSILE_DMG_MULT, 1.0);
    char_attrs.insert(353, 0.0); // maxActiveDrones
    char_attrs.insert(352, 20000.0); // droneControlDistance (m)
    let char_uid = entities.len();
    entities.push(Entity {
        uid: char_uid,
        type_id: 0,
        category_id: 1,
        group_id: 0,
        volume: 0.0,
        base_attrs: char_attrs,
        effects: Vec::new(),
        required_skills: Vec::new(),
        state: ModState::Passive,
        other_uid: None,
    });

    // 1: Ship
    let ship_uid = entities.len();
    let mut ship_attrs = ship_type.attrs.clone();
    if ship_type.mass > 0.0 {
        ship_attrs.insert(ATTR_MASS, ship_type.mass);
    }
    let ship_req = extract_required_skills(&ship_attrs);
    entities.push(Entity {
        uid: ship_uid,
        type_id: ship_type.type_id,
        category_id: ship_type.category_id,
        group_id: ship_type.group_id,
        volume: ship_type.volume,
        base_attrs: ship_attrs,
        effects: ship_type.effects.clone(),
        required_skills: ship_req,
        state: ModState::Passive,
        other_uid: None,
    });

    // Skills (all published EVE skills from SDE, honoring per-skill overrides)
    let clamped_lvl = skill_level.min(5) as f64;
    let skill_start = entities.len();
    for &sid in &sde.skill_ids {
        if let Some(st) = sde.types.get(&sid) {
            let mut s_attrs = st.attrs.clone();
            let eff_lvl = skill_overrides
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&st.name))
                .map(|(_, &v)| v.min(5) as f64)
                .unwrap_or(clamped_lvl);
            s_attrs.insert(ATTR_SKILL_LEVEL, eff_lvl);
            let uid = entities.len();
            entities.push(Entity {
                uid,
                type_id: st.type_id,
                category_id: st.category_id,
                group_id: st.group_id,
                volume: st.volume,
                base_attrs: s_attrs,
                effects: st.effects.clone(),
                required_skills: Vec::new(),
                state: ModState::Passive,
                other_uid: None,
            });
        }
    }
    let skill_end = entities.len();

    // Real SDE Implants & Combat Boosters (`CAT_IMPLANT`, category 20)
    let mut implant_uids: Vec<usize> = Vec::new();
    for imp_name in implants.iter().chain(boosters.iter()) {
        if let Some(it) = sde.resolve_type(imp_name, Some(CAT_IMPLANT)) {
            let uid = entities.len();
            entities.push(Entity {
                uid,
                type_id: it.type_id,
                category_id: it.category_id,
                group_id: it.group_id,
                volume: it.volume,
                base_attrs: it.attrs.clone(),
                effects: it.effects.clone(),
                required_skills: Vec::new(),
                state: ModState::Passive,
                other_uid: None,
            });
            implant_uids.push(uid);
        }
    }

    // Fitted modules, rigs, subsystems + charges
    let mut module_uids: Vec<usize> = Vec::with_capacity(modules.len());
    let mut charge_uids: Vec<usize> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    for m_in in modules {
        let mt = sde
            .resolve_type(&m_in.name, Some(CAT_MODULE))
            .or_else(|| sde.resolve_type(&m_in.name, Some(CAT_SUBSYSTEM)));
        let Some(mt) = mt else {
            warnings.push(format!("Unrecognized module: '{}'", m_in.name));
            continue;
        };
        let state = m_in.state.unwrap_or_else(|| {
            if mt.category_id == CAT_SUBSYSTEM || sde.slot_type(mt) == Some("Rig") {
                ModState::Passive
            } else if sde.is_active_module(mt) {
                ModState::Active
            } else {
                ModState::Online
            }
        });
        let mod_uid = entities.len();
        entities.push(Entity {
            uid: mod_uid,
            type_id: mt.type_id,
            category_id: mt.category_id,
            group_id: mt.group_id,
            volume: mt.volume,
            base_attrs: mt.attrs.clone(),
            effects: mt.effects.clone(),
            required_skills: extract_required_skills(&mt.attrs),
            state,
            other_uid: None,
        });
        module_uids.push(mod_uid);

        if let Some(ref chg_name) = m_in.charge
            && let Some(ct) = sde.resolve_type(chg_name, Some(CAT_CHARGE))
        {
            let chg_uid = entities.len();
            entities.push(Entity {
                uid: chg_uid,
                type_id: ct.type_id,
                category_id: ct.category_id,
                group_id: ct.group_id,
                volume: ct.volume,
                base_attrs: ct.attrs.clone(),
                effects: ct.effects.clone(),
                required_skills: extract_required_skills(&ct.attrs),
                state: ModState::Passive,
                other_uid: Some(mod_uid),
            });
            entities[mod_uid].other_uid = Some(chg_uid);
            charge_uids.push(chg_uid);
        }
    }

    // Drones
    let mut drone_uids: Vec<(usize, usize)> = Vec::new();
    for d_in in drones {
        if let Some(dt) = sde.resolve_type(&d_in.name, Some(CAT_DRONE)) {
            let d_uid = entities.len();
            entities.push(Entity {
                uid: d_uid,
                type_id: dt.type_id,
                category_id: dt.category_id,
                group_id: dt.group_id,
                volume: dt.volume,
                base_attrs: dt.attrs.clone(),
                effects: dt.effects.clone(),
                required_skills: extract_required_skills(&dt.attrs),
                state: ModState::Active,
                other_uid: None,
            });
            drone_uids.push((d_uid, d_in.qty.max(1)));
        }
    }

    let mut owned_uids =
        Vec::with_capacity(1 + module_uids.len() + charge_uids.len() + drone_uids.len());
    owned_uids.push(ship_uid);
    owned_uids.extend_from_slice(&module_uids);
    owned_uids.extend_from_slice(&charge_uids);
    for &(du, _) in &drone_uids {
        owned_uids.push(du);
    }

    BuiltFitEntities {
        entities,
        char_uid,
        ship_uid,
        skill_start,
        skill_end,
        implant_uids,
        module_uids,
        charge_uids,
        drone_uids,
        owned_uids,
        warnings,
    }
}

fn register_entity_effects(
    rt: &mut EngineRuntime<'_>,
    char_uid: usize,
    ship_uid: usize,
    reg_uids: &[usize],
    module_uids: &[usize],
    owned_uids: &[usize],
) {
    let sde = rt.sde;
    for &src_uid in reg_uids {
        let state = rt.entities[src_uid].state;
        let other_uid = rt.entities[src_uid].other_uid;
        let effs = rt.entities[src_uid].effects.clone();
        for eid in effs {
            if eid == EFF_SKILL_EFFECT || eid == EFF_ONLINE {
                continue;
            }
            let Some(ed) = sde.effects.get(&eid) else {
                continue;
            };
            if !effect_is_active(state, ed.effect_category) {
                continue;
            }
            if apply_builtin_effect(rt, ship_uid, src_uid, eid) {
                continue;
            }
            let mod_ctx = ModifierTargetCtx {
                src_uid,
                other_uid,
                char_uid,
                ship_uid,
                module_uids,
                owned_uids,
            };
            for m in &ed.modifiers {
                apply_dogma_modifier(rt, m, eid, &mod_ctx);
            }
        }
    }
}

fn apply_builtin_effect(
    rt: &mut EngineRuntime<'_>,
    ship_uid: usize,
    src_uid: usize,
    eid: i32,
) -> bool {
    let mk = |modifying_attr, operation| ModifierSpec {
        source_uid: src_uid,
        modifying_attr,
        operation,
        effect_id: eid,
        penalized_override: Some(false),
    };
    match eid {
        EFF_MWD => {
            rt.add_modifier(ship_uid, ATTR_MASS, mk(ATTR_MASS_ADDITION, OP_MOD_ADD));
            rt.add_modifier(
                ship_uid,
                ATTR_SIG_RADIUS,
                mk(ATTR_SIG_RADIUS_BONUS, OP_POST_PERCENT),
            );
            true
        }
        EFF_AB => {
            rt.add_modifier(ship_uid, ATTR_MASS, mk(ATTR_MASS_ADDITION, OP_MOD_ADD));
            true
        }
        EFF_ADAPTIVE_ARMOR_HARDENER => {
            for ra in [
                ATTR_ARMOR_EM_RES,
                ATTR_ARMOR_EXP_RES,
                ATTR_ARMOR_KIN_RES,
                ATTR_ARMOR_THM_RES,
            ] {
                rt.add_modifier(ship_uid, ra, mk(ra, OP_PRE_MUL));
            }
            true
        }
        EFF_HARDPOINT_MODIFIER => {
            rt.add_modifier(ship_uid, ATTR_TURRET_SLOTS, mk(1368, OP_MOD_ADD));
            rt.add_modifier(ship_uid, ATTR_LAUNCHER_SLOTS, mk(1369, OP_MOD_ADD));
            true
        }
        EFF_SLOT_MODIFIER => {
            rt.add_modifier(ship_uid, ATTR_HI_SLOTS, mk(1374, OP_MOD_ADD));
            rt.add_modifier(ship_uid, ATTR_MED_SLOTS, mk(1375, OP_MOD_ADD));
            rt.add_modifier(ship_uid, ATTR_LOW_SLOTS, mk(1376, OP_MOD_ADD));
            true
        }
        _ => false,
    }
}

struct ModifierTargetCtx<'a> {
    src_uid: usize,
    other_uid: Option<usize>,
    char_uid: usize,
    ship_uid: usize,
    module_uids: &'a [usize],
    owned_uids: &'a [usize],
}

fn apply_dogma_modifier(
    rt: &mut EngineRuntime<'_>,
    m: &DogmaModifierDef,
    eid: i32,
    ctx: &ModifierTargetCtx<'_>,
) {
    let spec = ModifierSpec {
        source_uid: ctx.src_uid,
        modifying_attr: m.modifying_attr,
        operation: m.operation,
        effect_id: eid,
        penalized_override: None,
    };
    match m.func.as_str() {
        "ItemModifier" => {
            let tgt = match m.domain.as_str() {
                "shipID" => Some(ctx.ship_uid),
                "charID" => Some(ctx.char_uid),
                "itemID" => Some(ctx.src_uid),
                "otherID" => ctx.other_uid,
                _ => None,
            };
            if let Some(t_uid) = tgt {
                rt.add_modifier(t_uid, m.modified_attr, spec);
            }
        }
        "LocationModifier" if m.domain == "shipID" => {
            for &mu in ctx.module_uids {
                rt.add_modifier(mu, m.modified_attr, spec);
            }
        }
        "LocationGroupModifier" if m.domain == "shipID" && m.group_id > 0 => {
            for &mu in ctx.module_uids {
                if rt.entities[mu].group_id == m.group_id {
                    rt.add_modifier(mu, m.modified_attr, spec);
                }
            }
        }
        "LocationRequiredSkillModifier" if m.domain == "shipID" && m.skill_type_id > 0 => {
            for &mu in ctx.module_uids {
                if rt.entities[mu].required_skills.contains(&m.skill_type_id) {
                    rt.add_modifier(mu, m.modified_attr, spec);
                }
            }
        }
        "OwnerRequiredSkillModifier" if m.domain == "charID" && m.skill_type_id > 0 => {
            for &ou in ctx.owned_uids {
                if rt.entities[ou].required_skills.contains(&m.skill_type_id) {
                    rt.add_modifier(ou, m.modified_attr, spec);
                }
            }
        }
        _ => {}
    }
}

fn evaluate_resources_and_slots(
    rt: &mut EngineRuntime<'_>,
    ship_uid: usize,
    ship_name: &str,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let sde = rt.sde;
    result.high_slots_max = rt.get_attr(ship_uid, ATTR_HI_SLOTS).round().max(0.0) as usize;
    result.med_slots_max = rt.get_attr(ship_uid, ATTR_MED_SLOTS).round().max(0.0) as usize;
    result.low_slots_max = rt.get_attr(ship_uid, ATTR_LOW_SLOTS).round().max(0.0) as usize;
    result.rig_slots_max = rt.get_attr(ship_uid, ATTR_RIG_SLOTS).round().max(0.0) as usize;
    result.sub_slots_max = rt.get_attr(ship_uid, ATTR_SUBSYSTEM_SLOTS).round().max(0.0) as usize;
    result.turrets_max = rt.get_attr(ship_uid, ATTR_TURRET_SLOTS).round().max(0.0) as usize;
    result.launchers_max = rt.get_attr(ship_uid, ATTR_LAUNCHER_SLOTS).round().max(0.0) as usize;

    result.cpu_max = rt.get_attr(ship_uid, ATTR_CPU_OUTPUT);
    result.pg_max = rt.get_attr(ship_uid, ATTR_POWER_OUTPUT);
    result.cal_max = rt.get_attr(ship_uid, ATTR_UPGRADE_CAPACITY);

    let mut group_counts: HashMap<i32, usize> = HashMap::new();
    let ship_rig_size = rt.get_attr(ship_uid, ATTR_RIG_SIZE).round() as i32;

    for &mu in module_uids {
        if rt.entities[mu].state != ModState::Offline {
            result.cpu_used += rt.get_attr(mu, ATTR_CPU);
            result.pg_used += rt.get_attr(mu, ATTR_POWER);
        }
        result.cal_used += rt.get_attr(mu, ATTR_UPGRADE_COST);
        let tid = rt.entities[mu].type_id;
        let gid = rt.entities[mu].group_id;
        *group_counts.entry(gid).or_insert(0) += 1;
        if let Some(mt) = sde.types.get(&tid) {
            if sde.is_turret(mt) {
                result.turrets_used += 1;
            }
            if sde.is_launcher(mt) {
                result.launchers_used += 1;
            }
            if sde.slot_type(mt) == Some("Rig") && ship_rig_size > 0 {
                let m_rig = sde.attr_value(mt, ATTR_RIG_SIZE).round() as i32;
                if m_rig > 0 && m_rig != ship_rig_size {
                    result.warnings.push(format!(
                        "Rig size mismatch: {} does not fit {}",
                        mt.name, ship_name
                    ));
                }
            }
        }
    }

    let mut warned_groups: HashSet<i32> = HashSet::new();
    for &mu in module_uids {
        let gid = rt.entities[mu].group_id;
        if warned_groups.contains(&gid) {
            continue;
        }
        let max_grp = rt.get_attr(mu, ATTR_MAX_GROUP_FITTED).round() as usize;
        if max_grp > 0 {
            let cnt = group_counts.get(&gid).copied().unwrap_or(0);
            if cnt > max_grp {
                warned_groups.insert(gid);
                result.warnings.push(format!(
                    "Only {} {} module(s) allowed per ship ({} fitted).",
                    max_grp,
                    sde.group_name(gid),
                    cnt
                ));
            }
        }
    }

    if result.cpu_used > result.cpu_max + 0.05 {
        result.warnings.push(format!(
            "CPU Overloaded: {:.1} / {:.1} tf",
            result.cpu_used, result.cpu_max
        ));
    }
    if result.pg_used > result.pg_max + 0.05 {
        result.warnings.push(format!(
            "Powergrid Overloaded: {:.1} / {:.1} MW",
            result.pg_used, result.pg_max
        ));
    }
    if result.cal_used > result.cal_max + 0.05 {
        result.warnings.push(format!(
            "Calibration Overloaded: {:.0} / {:.0}",
            result.cal_used, result.cal_max
        ));
    }
    if result.turrets_used > result.turrets_max {
        result.warnings.push(format!(
            "Turret Hardpoints Exceeded: {} / {}",
            result.turrets_used, result.turrets_max
        ));
    }
    if result.launchers_used > result.launchers_max {
        result.warnings.push(format!(
            "Launcher Hardpoints Exceeded: {} / {}",
            result.launchers_used, result.launchers_max
        ));
    }
}

fn evaluate_defense_and_tank(
    rt: &mut EngineRuntime<'_>,
    ship_uid: usize,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let shield_hp = rt.get_attr(ship_uid, ATTR_SHIELD_CAPACITY).max(0.0);
    let armor_hp = rt.get_attr(ship_uid, ATTR_ARMOR_HP).max(0.0);
    let hull_hp = rt.get_attr(ship_uid, ATTR_HP).max(0.0);

    let mut get_res = |aid: i32| -> f64 { 1.0 - rt.get_attr(ship_uid, aid).clamp(0.001, 1.0) };
    let shield_resists = ResistProfile {
        em: get_res(ATTR_SHIELD_EM_RES),
        thermal: get_res(ATTR_SHIELD_THM_RES),
        kinetic: get_res(ATTR_SHIELD_KIN_RES),
        explosive: get_res(ATTR_SHIELD_EXP_RES),
    };
    let armor_resists = ResistProfile {
        em: get_res(ATTR_ARMOR_EM_RES),
        thermal: get_res(ATTR_ARMOR_THM_RES),
        kinetic: get_res(ATTR_ARMOR_KIN_RES),
        explosive: get_res(ATTR_ARMOR_EXP_RES),
    };
    let hull_resists = ResistProfile {
        em: get_res(ATTR_HULL_EM_RES),
        thermal: get_res(ATTR_HULL_THM_RES),
        kinetic: get_res(ATTR_HULL_KIN_RES),
        explosive: get_res(ATTR_HULL_EXP_RES),
    };

    let avg_res = |r: &ResistProfile| -> f64 {
        ((1.0 - r.em) + (1.0 - r.thermal) + (1.0 - r.kinetic) + (1.0 - r.explosive)) / 4.0
    };
    let sh_avg_res = avg_res(&shield_resists);
    let ar_avg_res = avg_res(&armor_resists);
    let shield_ehp = shield_hp / sh_avg_res.max(0.0001);
    let armor_ehp = armor_hp / ar_avg_res.max(0.0001);
    let hull_ehp = hull_hp / avg_res(&hull_resists).max(0.0001);

    let ehp_for = |s: f64, a: f64, h: f64| -> f64 {
        shield_hp / (1.0 - s).max(0.0001)
            + armor_hp / (1.0 - a).max(0.0001)
            + hull_hp / (1.0 - h).max(0.0001)
    };
    let lowest_ehp = ehp_for(shield_resists.em, armor_resists.em, hull_resists.em)
        .min(ehp_for(
            shield_resists.thermal,
            armor_resists.thermal,
            hull_resists.thermal,
        ))
        .min(ehp_for(
            shield_resists.kinetic,
            armor_resists.kinetic,
            hull_resists.kinetic,
        ))
        .min(ehp_for(
            shield_resists.explosive,
            armor_resists.explosive,
            hull_resists.explosive,
        ));

    let sh_rech_s = (rt.get_attr(ship_uid, ATTR_SHIELD_RECHARGE_RATE) / 1000.0).max(0.1);
    let passive_sh_hps = if shield_hp > 0.0 {
        2.5 * shield_hp / sh_rech_s
    } else {
        0.0
    };
    let passive_shield_ehps = passive_sh_hps / sh_avg_res.max(0.0001);

    let mut active_shield_hps = 0.0;
    let mut active_armor_hps = 0.0;
    for &mu in module_uids {
        if !matches!(
            rt.entities[mu].state,
            ModState::Active | ModState::Overheated
        ) {
            continue;
        }
        let effs = &rt.entities[mu].effects;
        let is_sh =
            effs.contains(&EFF_SHIELD_BOOSTING) || effs.contains(&EFF_FUELED_SHIELD_BOOSTING);
        let is_ar = effs.contains(&EFF_ARMOR_REPAIR) || effs.contains(&EFF_FUELED_ARMOR_REPAIR);
        let is_fueled_ar = effs.contains(&EFF_FUELED_ARMOR_REPAIR);
        let has_chg = rt.entities[mu].other_uid.is_some();
        if is_sh {
            let amt = rt.get_attr(mu, ATTR_SHIELD_BONUS);
            let dur_s = rt.get_attr(mu, ATTR_DURATION) / 1000.0;
            if amt > 0.0 && dur_s > 0.0 {
                active_shield_hps += amt / dur_s;
            }
        }
        if is_ar {
            let mut amt = rt.get_attr(mu, ATTR_ARMOR_DAMAGE_AMOUNT);
            let dur_s = rt.get_attr(mu, ATTR_DURATION) / 1000.0;
            if is_fueled_ar && has_chg {
                let mult = rt.get_attr(mu, ATTR_CHARGED_ARMOR_DMG_MULT);
                if mult > 0.0 {
                    amt *= mult;
                }
            }
            if amt > 0.0 && dur_s > 0.0 {
                active_armor_hps += amt / dur_s;
            }
        }
    }

    result.shield_hp = shield_hp;
    result.armor_hp = armor_hp;
    result.hull_hp = hull_hp;
    result.shield_resists = shield_resists;
    result.armor_resists = armor_resists;
    result.hull_resists = hull_resists;
    result.shield_ehp = shield_ehp;
    result.armor_ehp = armor_ehp;
    result.hull_ehp = hull_ehp;
    result.total_ehp = shield_ehp + armor_ehp + hull_ehp;
    result.lowest_ehp = lowest_ehp;
    result.passive_shield_hps = passive_sh_hps;
    result.passive_shield_ehps = passive_shield_ehps;
    result.active_shield_hps = active_shield_hps;
    result.active_shield_ehps = active_shield_hps / sh_avg_res.max(0.0001);
    result.active_armor_hps = active_armor_hps;
    result.active_armor_ehps = active_armor_hps / ar_avg_res.max(0.0001);
    result.total_tank_ehps =
        result.passive_shield_ehps + result.active_shield_ehps + result.active_armor_ehps;
}

fn evaluate_module_offense(
    rt: &mut EngineRuntime<'_>,
    char_uid: usize,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let sde = rt.sde;
    let missile_mult = rt.get_attr(char_uid, ATTR_MISSILE_DMG_MULT);
    let missile_mult = if missile_mult > 0.0 {
        missile_mult
    } else {
        1.0
    };
    result.modules = Vec::with_capacity(module_uids.len());

    for &mu in module_uids {
        let tid = rt.entities[mu].type_id;
        let state = rt.entities[mu].state;
        let active = matches!(state, ModState::Active | ModState::Overheated);
        let (mod_name, slot_str) = sde
            .types
            .get(&tid)
            .map(|mt| {
                (
                    mt.name.clone(),
                    sde.slot_type(mt).unwrap_or("Other").to_string(),
                )
            })
            .unwrap_or_else(|| ("Unknown".to_string(), "Other".to_string()));

        let m_cpu = if state == ModState::Offline {
            0.0
        } else {
            rt.get_attr(mu, ATTR_CPU)
        };
        let m_pg = if state == ModState::Offline {
            0.0
        } else {
            rt.get_attr(mu, ATTR_POWER)
        };
        let m_cal = rt.get_attr(mu, ATTR_UPGRADE_COST);
        let m_cap = rt.get_attr(mu, ATTR_CAP_NEED);
        let dur_ms = {
            let d = rt.get_attr(mu, ATTR_DURATION);
            if d > 0.0 {
                d
            } else {
                rt.get_attr(mu, ATTR_SPEED)
            }
        };
        let mut missile_range_km = 0.0;
        let mut m_dps = 0.0;
        let mut m_volley = 0.0;

        if active
            && let Some(cu) = rt.entities[mu].other_uid
            && let Some(mt) = sde.types.get(&tid)
        {
            let dmg_sum = rt.get_attr(cu, ATTR_EM_DMG)
                + rt.get_attr(cu, ATTR_THM_DMG)
                + rt.get_attr(cu, ATTR_KIN_DMG)
                + rt.get_attr(cu, ATTR_EXP_DMG);
            let cycle_s = rt.get_attr(mu, ATTR_SPEED) / 1000.0;
            if sde.is_turret(mt) && dmg_sum > 0.0 && cycle_s > 0.0 {
                let dm = rt.get_attr(mu, ATTR_DAMAGE_MULT);
                let dm = if dm > 0.0 { dm } else { 1.0 };
                m_volley = dmg_sum * dm;
                m_dps = m_volley / cycle_s;
                result.turret_volley += m_volley;
                result.alpha_volley += m_volley;
                result.turret_dps += m_dps;
            } else if sde.is_launcher(mt) {
                let m_vel = rt.get_attr(cu, ATTR_MAX_VELOCITY);
                let m_delay_ms = rt.get_attr(cu, ATTR_EXPLOSION_DELAY);
                if m_vel > 0.0 && m_delay_ms > 0.0 {
                    missile_range_km = (m_vel * (m_delay_ms / 1000.0)) / 1000.0;
                }
                if dmg_sum > 0.0 && cycle_s > 0.0 {
                    m_volley = dmg_sum * missile_mult;
                    m_dps = m_volley / cycle_s;
                    result.missile_volley += m_volley;
                    result.alpha_volley += m_volley;
                    result.missile_dps += m_dps;
                }
            }
        }

        result.modules.push(ModuleDogmaSummary {
            name: mod_name,
            slot: slot_str,
            state: format!("{:?}", state),
            cpu: m_cpu,
            pg: m_pg,
            cal: m_cal,
            cap_need: m_cap,
            duration_s: dur_ms / 1000.0,
            dps: m_dps,
            volley: m_volley,
            optimal_km: rt.get_attr(mu, ATTR_MAX_RANGE) / 1000.0,
            falloff_km: rt.get_attr(mu, ATTR_FALLOFF) / 1000.0,
            tracking: rt.get_attr(mu, ATTR_TRACKING_SPEED),
            missile_range_km,
        });
    }
}

fn evaluate_drone_offense(
    rt: &mut EngineRuntime<'_>,
    char_uid: usize,
    ship_uid: usize,
    drone_uids: &[(usize, usize)],
    drones: &[EngineDroneInput],
    result: &mut DogmaFitResult,
) {
    let sde = rt.sde;
    result.drone_bw_max = rt.get_attr(ship_uid, ATTR_DRONE_BANDWIDTH);
    result.drone_bay_max = rt.get_attr(ship_uid, ATTR_DRONE_CAPACITY);
    let max_active_drones = {
        let v = rt.get_attr(char_uid, 353).round().clamp(0.0, 5.0) as usize;
        if v == 0 { 5 } else { v }
    };

    for (idx, &(du, qty)) in drone_uids.iter().enumerate() {
        let vol = rt.entities[du].volume;
        let bw = rt.get_attr(du, ATTR_DRONE_BANDWIDTH_USED);
        result.drone_bay_used += vol * qty as f64;
        let desired_active = drones
            .get(idx)
            .and_then(|d| d.active)
            .unwrap_or(qty)
            .min(qty);

        let dmg_sum = rt.get_attr(du, ATTR_EM_DMG)
            + rt.get_attr(du, ATTR_THM_DMG)
            + rt.get_attr(du, ATTR_KIN_DMG)
            + rt.get_attr(du, ATTR_EXP_DMG);
        let dm = rt.get_attr(du, ATTR_DAMAGE_MULT);
        let dm = if dm > 0.0 { dm } else { 1.0 };
        let cycle_s = (rt.get_attr(du, ATTR_SPEED) / 1000.0).max(0.1);
        let per_volley = dmg_sum * dm;
        let per_dps = if dmg_sum > 0.0 {
            per_volley / cycle_s
        } else {
            0.0
        };

        let mut launched = 0usize;
        for _ in 0..desired_active {
            if result.active_drones_count < max_active_drones
                && (result.drone_bw_used + bw) <= result.drone_bw_max + 0.01
            {
                result.active_drones_count += 1;
                launched += 1;
                result.drone_bw_used += bw;
                result.drone_dps += per_dps;
                result.drone_volley += per_volley;
                result.alpha_volley += per_volley;
            }
        }
        if launched > 0 {
            let dname = sde
                .types
                .get(&rt.entities[du].type_id)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "Drone".to_string());
            result.active_drones.push((dname, launched));
        }
    }
    result.total_dps = result.turret_dps + result.missile_dps + result.drone_dps;
}

fn evaluate_capacitor(
    rt: &mut EngineRuntime<'_>,
    ship_uid: usize,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let sde = rt.sde;
    result.cap_capacity = rt.get_attr(ship_uid, ATTR_CAP_CAPACITY).max(0.0);
    result.cap_recharge_s = (rt.get_attr(ship_uid, ATTR_RECHARGE_RATE) / 1000.0).max(0.1);
    result.cap_peak_gj_s = if result.cap_capacity > 0.0 {
        2.5 * result.cap_capacity / result.cap_recharge_s
    } else {
        0.0
    };

    for &mu in module_uids {
        if !matches!(
            rt.entities[mu].state,
            ModState::Active | ModState::Overheated
        ) {
            continue;
        }
        if rt.entities[mu].effects.contains(&EFF_POWER_BOOSTER) {
            let dur_ms = rt.get_attr(mu, ATTR_DURATION);
            if dur_ms > 0.0
                && let Some(cu) = rt.entities[mu].other_uid
            {
                let inj = rt.get_attr(cu, ATTR_CAP_BONUS);
                if inj > 0.0 {
                    let period = dur_ms / 1000.0;
                    result.cap_inject_gj_s += inj / period;
                    result.cap_events.push((period, -inj));
                }
            }
            continue;
        }

        let mut cap_need = 0.0f64;
        let mut dur_ms = 0.0f64;
        let effs = rt.entities[mu].effects.clone();
        for eid in effs {
            if eid == EFF_ONLINE {
                continue;
            }
            if let Some(ed) = sde.effects.get(&eid)
                && matches!(ed.effect_category, 1..=3)
            {
                if ed.discharge_attr > 0 {
                    cap_need = cap_need.max(rt.get_attr(mu, ed.discharge_attr));
                }
                if ed.duration_attr > 0 {
                    dur_ms = dur_ms.max(rt.get_attr(mu, ed.duration_attr));
                }
            }
        }
        if cap_need <= 0.0 {
            cap_need = rt.get_attr(mu, ATTR_CAP_NEED);
        }
        if dur_ms <= 0.0 {
            let d = rt.get_attr(mu, ATTR_DURATION);
            dur_ms = if d > 0.0 {
                d
            } else {
                rt.get_attr(mu, ATTR_SPEED)
            };
        }
        if cap_need > 0.0 && dur_ms > 0.0 {
            let react = rt.get_attr(mu, ATTR_REACTIVATION_DELAY).max(0.0);
            let period = (dur_ms + react) / 1000.0;
            result.cap_drain_gj_s += cap_need / period;
            result.cap_events.push((period, cap_need));
        }
    }

    let (stable, stable_pct, lasts_s) = simulate_capacitor(
        result.cap_capacity,
        result.cap_recharge_s,
        &result.cap_events,
    );
    result.cap_stable = stable;
    result.cap_stable_pct = stable_pct;
    result.cap_lasts_seconds = lasts_s;
}

fn evaluate_mobility_and_sensors(
    rt: &mut EngineRuntime<'_>,
    char_uid: usize,
    ship_uid: usize,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let total_mass = rt.get_attr(ship_uid, ATTR_MASS).max(1.0);
    let total_agility = rt.get_attr(ship_uid, ATTR_AGILITY).max(0.0);
    result.align_time_s = -(0.25f64.ln()) * total_mass * total_agility * 1e-6;
    result.cold_velocity = rt.get_attr(ship_uid, ATTR_MAX_VELOCITY).max(0.0);
    result.max_velocity = result.cold_velocity;
    for &mu in module_uids {
        if !matches!(
            rt.entities[mu].state,
            ModState::Active | ModState::Overheated
        ) {
            continue;
        }
        if rt.entities[mu].effects.contains(&EFF_MWD) || rt.entities[mu].effects.contains(&EFF_AB) {
            let sf = rt.get_attr(mu, ATTR_SPEED_FACTOR);
            let thrust = rt.get_attr(mu, ATTR_SPEED_BOOST_FACTOR);
            if sf > 0.0 && thrust > 0.0 {
                result.max_velocity =
                    result.cold_velocity * (1.0 + (sf / 100.0) * (thrust / total_mass));
            }
        }
    }
    let base_warp = {
        let v = rt.get_attr(ship_uid, ATTR_BASE_WARP_SPEED);
        if v > 0.0 { v } else { 1.0 }
    };
    let warp_mult = {
        let v = rt.get_attr(ship_uid, ATTR_WARP_SPEED_MULT);
        if v > 0.0 { v } else { 1.0 }
    };
    result.warp_speed = base_warp * warp_mult;
    result.sig_radius = rt.get_attr(ship_uid, ATTR_SIG_RADIUS);
    result.lock_range_km = rt.get_attr(ship_uid, ATTR_MAX_TARGET_RANGE) / 1000.0;
    result.scan_resolution = rt.get_attr(ship_uid, ATTR_SCAN_RESOLUTION);

    let ship_tgt = rt
        .get_attr(ship_uid, ATTR_MAX_LOCKED_TARGETS)
        .round()
        .max(0.0) as usize;
    let char_tgt = rt
        .get_attr(char_uid, ATTR_MAX_LOCKED_TARGETS)
        .round()
        .max(0.0) as usize;
    result.max_locked_targets = ship_tgt.min(char_tgt);

    let sensors = [
        ("Radar", rt.get_attr(ship_uid, ATTR_SCAN_RADAR)),
        ("Ladar", rt.get_attr(ship_uid, ATTR_SCAN_LADAR)),
        (
            "Magnetometric",
            rt.get_attr(ship_uid, ATTR_SCAN_MAGNETOMETRIC),
        ),
        ("Gravimetric", rt.get_attr(ship_uid, ATTR_SCAN_GRAVIMETRIC)),
    ];
    let (sensor_type, sensor_strength) = sensors
        .iter()
        .copied()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal))
        .unwrap_or(("", 0.0));
    result.sensor_type = sensor_type.to_string();
    result.sensor_strength = sensor_strength;
}

/// Full SDE Dogma evaluation supporting real `CAT_IMPLANT` implants & boosters,
/// per-skill level overrides, per-drone active counts, and per-module range/tracking.
pub fn evaluate_dogma_fit_full(
    hull_name: &str,
    modules: &[EngineModuleInput],
    drones: &[EngineDroneInput],
    implants: &[String],
    boosters: &[String],
    skill_level: u8,
    skill_overrides: &HashMap<String, u8>,
) -> DogmaFitResult {
    let sde = dogma_sde();
    let Some(ship_type) = sde.resolve_type(hull_name, Some(CAT_SHIP)) else {
        return DogmaFitResult {
            hull_found: false,
            hull_name: hull_name.to_string(),
            warnings: vec![format!("Unknown EVE Online ship hull: '{}'", hull_name)],
            ..Default::default()
        };
    };

    let built = build_fit_entities(
        sde,
        ship_type,
        &FitBuildInputs {
            modules,
            drones,
            implants,
            boosters,
            skill_level,
            skill_overrides,
        },
    );

    let mut reg_uids = Vec::with_capacity(
        (built.skill_end - built.skill_start)
            + built.implant_uids.len()
            + 1
            + built.module_uids.len()
            + built.charge_uids.len()
            + built.drone_uids.len(),
    );
    reg_uids.extend(built.skill_start..built.skill_end);
    reg_uids.extend_from_slice(&built.implant_uids);
    reg_uids.push(built.ship_uid);
    reg_uids.extend_from_slice(&built.module_uids);
    reg_uids.extend_from_slice(&built.charge_uids);
    reg_uids.extend(built.drone_uids.iter().map(|&(du, _)| du));

    let mut rt = EngineRuntime {
        sde,
        entities: built.entities,
        modifiers: HashMap::new(),
        cache: HashMap::new(),
        computing: HashSet::new(),
    };

    register_entity_effects(
        &mut rt,
        built.char_uid,
        built.ship_uid,
        &reg_uids,
        &built.module_uids,
        &built.owned_uids,
    );

    let mut result = DogmaFitResult {
        hull_found: true,
        hull_name: ship_type.name.clone(),
        warnings: built.warnings,
        ..Default::default()
    };

    evaluate_resources_and_slots(
        &mut rt,
        built.ship_uid,
        &ship_type.name,
        &built.module_uids,
        &mut result,
    );
    evaluate_defense_and_tank(&mut rt, built.ship_uid, &built.module_uids, &mut result);
    evaluate_module_offense(&mut rt, built.char_uid, &built.module_uids, &mut result);
    evaluate_drone_offense(
        &mut rt,
        built.char_uid,
        built.ship_uid,
        &built.drone_uids,
        drones,
        &mut result,
    );
    evaluate_capacitor(&mut rt, built.ship_uid, &built.module_uids, &mut result);
    evaluate_mobility_and_sensors(
        &mut rt,
        built.char_uid,
        built.ship_uid,
        &built.module_uids,
        &mut result,
    );

    result
}
