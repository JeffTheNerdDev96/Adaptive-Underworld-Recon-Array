// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Full EVE Online Dogma Calculation Engine in pure Rust.
// Backed 100% by official CCP Static Data Export (compiled into OUT_DIR/eve_dogma.bin).

//! Full offline CCP SDE Dogma calculation engine: modifier graph evaluation, stacking penalties, DPS/EHP/mobility, and event-driven capacitor simulation.

use crate::core::error_handler::{AuraErrorCode, log_diagnostic_error};
use crate::core::eve_data::ResistProfile;
use crate::core::fast_hash::{FxHashMap, FxHashSet};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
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
// Compact Binary SDE Schema & Indexed In-Memory Store
// ============================================================================

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DogmaFunc {
    ItemModifier = 0,
    LocationModifier = 1,
    LocationGroupModifier = 2,
    LocationRequiredSkillModifier = 3,
    OwnerRequiredSkillModifier = 4,
    Unknown = 255,
}

impl DogmaFunc {
    #[inline]
    fn from_u8(b: u8) -> Self {
        match b {
            0 => Self::ItemModifier,
            1 => Self::LocationModifier,
            2 => Self::LocationGroupModifier,
            3 => Self::LocationRequiredSkillModifier,
            4 => Self::OwnerRequiredSkillModifier,
            _ => Self::Unknown,
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DogmaDomain {
    ShipId = 0,
    CharId = 1,
    ItemId = 2,
    OtherId = 3,
    Unknown = 255,
}

impl DogmaDomain {
    #[inline]
    fn from_u8(b: u8) -> Self {
        match b {
            0 => Self::ShipId,
            1 => Self::CharId,
            2 => Self::ItemId,
            3 => Self::OtherId,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DogmaAttrDef {
    pub default_value: f64,
    pub stackable: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct DogmaModifierDef {
    pub func: DogmaFunc,
    pub domain: DogmaDomain,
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
    pub attr_start: u32,
    pub attr_len: u16,
    pub eff_start: u32,
    pub eff_len: u16,
}

pub struct DogmaSde {
    groups: FxHashMap<i32, (i32, String)>,
    attributes: FxHashMap<i32, DogmaAttrDef>,
    effects: FxHashMap<i32, DogmaEffectDef>,
    attr_arena: Vec<(i32, f64)>,
    effect_arena: Vec<i32>,
    pub types: Vec<EveDogmaType>,
    type_id_to_idx: FxHashMap<i32, u16>,
    name_lower_to_ids: FxHashMap<String, Vec<u16>>,
    norm_to_ids: FxHashMap<String, Vec<u16>>,
    types_by_group: FxHashMap<i32, Vec<u16>>,
    pub skill_ids: Vec<i32>,
    skill_indices: Vec<u16>,
    ship_count: usize,
}

struct DogmaBinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> DogmaBinReader<'a> {
    fn new(data: &'a [u8]) -> Result<Self, &'static str> {
        if data.len() < 8 || &data[..8] != b"AURADGM1" {
            return Err("invalid eve_dogma.bin magic header");
        }
        Ok(Self { data, pos: 8 })
    }

    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], &'static str> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or("eve_dogma.bin offset overflow")?;
        if end > self.data.len() {
            return Err("unexpected EOF in eve_dogma.bin");
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, &'static str> {
        Ok(self.read_exact(1)?[0])
    }

    fn read_u16(&mut self) -> Result<u16, &'static str> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, &'static str> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32, &'static str> {
        let b = self.read_exact(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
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
            .map_err(|_| "invalid UTF-8 string in eve_dogma.bin")
    }
}

fn dogma_bin_panic(err: &str) -> ! {
    log_diagnostic_error(AuraErrorCode::DogmaEvalError, "DogmaSde::load", err);
    panic!("Failed to decode embedded eve_dogma.bin: {}", err);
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

fn norm_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[inline]
fn with_norm_key<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    let bytes = s.as_bytes();
    if bytes.len() <= 128 && bytes.is_ascii() {
        let mut buf = [0u8; 128];
        let mut len = 0usize;
        for &b in bytes {
            if b.is_ascii_alphanumeric() {
                buf[len] = b.to_ascii_lowercase();
                len += 1;
            }
        }
        if let Ok(nk) = std::str::from_utf8(&buf[..len]) {
            return f(nk);
        }
    }
    let nk = norm_key(s);
    f(&nk)
}

impl DogmaSde {
    fn load() -> Self {
        let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/eve_dogma.bin"));
        Self::decode_bin(bytes).unwrap_or_else(|e| dogma_bin_panic(e))
    }

    fn decode_bin(bytes: &[u8]) -> Result<Self, &'static str> {
        let mut r = DogmaBinReader::new(bytes)?;

        let group_count = usize::try_from(r.read_u32()?).map_err(|_| "group count overflow")?;
        let mut groups = FxHashMap::with_capacity_and_hasher(group_count, Default::default());
        for _ in 0..group_count {
            let gid = r.read_i32()?;
            let cid = r.read_i32()?;
            let name = r.read_str_u16()?;
            groups.insert(gid, (cid, name));
        }

        let attr_count = usize::try_from(r.read_u32()?).map_err(|_| "attr count overflow")?;
        let mut attributes = FxHashMap::with_capacity_and_hasher(attr_count, Default::default());
        for _ in 0..attr_count {
            let aid = r.read_i32()?;
            let default_value = r.read_f64()?;
            let stackable = r.read_u8()? != 0;
            attributes.insert(
                aid,
                DogmaAttrDef {
                    default_value,
                    stackable,
                },
            );
        }

        let effect_count = usize::try_from(r.read_u32()?).map_err(|_| "effect count overflow")?;
        let mut effects = FxHashMap::with_capacity_and_hasher(effect_count, Default::default());
        for _ in 0..effect_count {
            let eid = r.read_i32()?;
            let effect_category = r.read_i32()?;
            let duration_attr = r.read_i32()?;
            let discharge_attr = r.read_i32()?;
            let mod_count = usize::from(r.read_u16()?);
            let mut modifiers = Vec::with_capacity(mod_count);
            for _ in 0..mod_count {
                let func = DogmaFunc::from_u8(r.read_u8()?);
                let domain = DogmaDomain::from_u8(r.read_u8()?);
                let modified_attr = r.read_i32()?;
                let modifying_attr = r.read_i32()?;
                let operation = r.read_i32()?;
                let group_id = r.read_i32()?;
                let skill_type_id = r.read_i32()?;
                modifiers.push(DogmaModifierDef {
                    func,
                    domain,
                    modified_attr,
                    modifying_attr,
                    operation,
                    group_id,
                    skill_type_id,
                });
            }
            effects.insert(
                eid,
                DogmaEffectDef {
                    effect_category,
                    duration_attr,
                    discharge_attr,
                    modifiers,
                },
            );
        }

        let attr_arena_len =
            usize::try_from(r.read_u32()?).map_err(|_| "attr arena len overflow")?;
        let mut attr_arena = Vec::with_capacity(attr_arena_len);
        for _ in 0..attr_arena_len {
            let aid = r.read_i32()?;
            let val = r.read_f64()?;
            attr_arena.push((aid, val));
        }

        let eff_arena_len = usize::try_from(r.read_u32()?).map_err(|_| "eff arena len overflow")?;
        let mut effect_arena = Vec::with_capacity(eff_arena_len);
        for _ in 0..eff_arena_len {
            effect_arena.push(r.read_i32()?);
        }

        let type_count = usize::try_from(r.read_u32()?).map_err(|_| "type count overflow")?;
        let mut types = Vec::with_capacity(type_count);
        let mut type_id_to_idx =
            FxHashMap::with_capacity_and_hasher(type_count, Default::default());
        let mut name_lower_to_ids: FxHashMap<String, Vec<u16>> =
            FxHashMap::with_capacity_and_hasher(type_count, Default::default());
        let mut norm_to_ids: FxHashMap<String, Vec<u16>> =
            FxHashMap::with_capacity_and_hasher(type_count, Default::default());
        let mut types_by_group: FxHashMap<i32, Vec<u16>> =
            FxHashMap::with_capacity_and_hasher(512, Default::default());
        let mut skill_ids = Vec::with_capacity(600);
        let mut skill_indices = Vec::with_capacity(600);
        let mut ship_count = 0usize;

        for raw_idx in 0..type_count {
            let idx = u16::try_from(raw_idx).map_err(|_| "type index exceeds u16::MAX")?;
            let type_id = r.read_i32()?;
            let group_id = r.read_i32()?;
            let category_id = r.read_i32()?;
            let mass = r.read_f64()?;
            let volume = r.read_f64()?;
            let capacity = r.read_f64()?;
            let attr_start = r.read_u32()?;
            let attr_len = r.read_u16()?;
            let eff_start = r.read_u32()?;
            let eff_len = r.read_u16()?;
            let name = r.read_str_u16()?;

            let attr_end = (attr_start as usize)
                .checked_add(attr_len as usize)
                .ok_or("attr slice overflow")?;
            if attr_end > attr_arena.len() {
                return Err("attr slice out of bounds in eve_dogma.bin");
            }
            let eff_end = (eff_start as usize)
                .checked_add(eff_len as usize)
                .ok_or("effect slice overflow")?;
            if eff_end > effect_arena.len() {
                return Err("effect slice out of bounds in eve_dogma.bin");
            }

            let lower = name.to_lowercase();
            name_lower_to_ids.entry(lower).or_default().push(idx);
            let nk = norm_key(&name);
            if !nk.is_empty() {
                norm_to_ids.entry(nk).or_default().push(idx);
            }

            type_id_to_idx.insert(type_id, idx);
            types_by_group.entry(group_id).or_default().push(idx);
            if category_id == CAT_SKILL {
                skill_ids.push(type_id);
                skill_indices.push(idx);
            } else if category_id == CAT_SHIP {
                ship_count += 1;
            }

            types.push(EveDogmaType {
                type_id,
                name,
                group_id,
                category_id,
                mass,
                volume,
                capacity,
                attr_start,
                attr_len,
                eff_start,
                eff_len,
            });
        }

        attr_arena.shrink_to_fit();
        effect_arena.shrink_to_fit();
        types.shrink_to_fit();
        skill_ids.shrink_to_fit();
        skill_indices.shrink_to_fit();

        Ok(Self {
            groups,
            attributes,
            effects,
            attr_arena,
            effect_arena,
            types,
            type_id_to_idx,
            name_lower_to_ids,
            norm_to_ids,
            types_by_group,
            skill_ids,
            skill_indices,
            ship_count,
        })
    }

    #[inline]
    pub fn ship_count(&self) -> usize {
        self.ship_count
    }

    #[inline]
    pub fn type_by_id(&self, type_id: i32) -> Option<&EveDogmaType> {
        self.type_id_to_idx
            .get(&type_id)
            .map(|&idx| &self.types[idx as usize])
    }

    #[inline]
    pub fn type_attrs(&self, t: &EveDogmaType) -> &[(i32, f64)] {
        if t.attr_len == 0 {
            &[]
        } else {
            let start = t.attr_start as usize;
            &self.attr_arena[start..start + t.attr_len as usize]
        }
    }

    #[inline]
    pub fn type_effects(&self, t: &EveDogmaType) -> &[i32] {
        if t.eff_len == 0 {
            &[]
        } else {
            let start = t.eff_start as usize;
            &self.effect_arena[start..start + t.eff_len as usize]
        }
    }

    #[inline]
    pub fn type_attr_opt(&self, t: &EveDogmaType, attr_id: i32) -> Option<f64> {
        let slice = self.type_attrs(t);
        slice
            .binary_search_by_key(&attr_id, |&(aid, _)| aid)
            .ok()
            .map(|pos| slice[pos].1)
    }

    pub fn resolve_type(&self, name: &str, category_filter: Option<i32>) -> Option<&EveDogmaType> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let exact = with_lower_ascii(trimmed, |low| {
            let ids = self.name_lower_to_ids.get(low)?;
            for &idx in ids {
                let t = &self.types[idx as usize];
                if category_filter.is_none() || category_filter == Some(t.category_id) {
                    return Some(t);
                }
            }
            None
        });
        if exact.is_some() {
            return exact;
        }
        with_norm_key(trimmed, |nk| {
            if nk.is_empty() {
                return None;
            }
            let ids = self.norm_to_ids.get(nk)?;
            for &idx in ids {
                let t = &self.types[idx as usize];
                if category_filter.is_none() || category_filter == Some(t.category_id) {
                    return Some(t);
                }
            }
            None
        })
    }

    pub(crate) fn resolve_module_or_subsystem(&self, name: &str) -> Option<&EveDogmaType> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let pick = |ids: &[u16]| -> Option<&EveDogmaType> {
            let mut sub_match: Option<&EveDogmaType> = None;
            for &idx in ids {
                let t = &self.types[idx as usize];
                if t.category_id == CAT_MODULE {
                    return Some(t);
                }
                if t.category_id == CAT_SUBSYSTEM && sub_match.is_none() {
                    sub_match = Some(t);
                }
            }
            sub_match
        };
        let exact = with_lower_ascii(trimmed, |low| {
            self.name_lower_to_ids.get(low).and_then(|ids| pick(ids))
        });
        if exact.is_some() {
            return exact;
        }
        with_norm_key(trimmed, |nk| {
            if nk.is_empty() {
                return None;
            }
            self.norm_to_ids.get(nk).and_then(|ids| pick(ids))
        })
    }

    pub fn attr_value(&self, t: &EveDogmaType, attr_id: i32) -> f64 {
        if let Some(v) = self.type_attr_opt(t, attr_id) {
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
        let effs = self.type_effects(t);
        if effs.contains(&EFF_HI_POWER) {
            Some("High")
        } else if effs.contains(&EFF_MED_POWER) {
            Some("Med")
        } else if effs.contains(&EFF_LO_POWER) {
            Some("Low")
        } else if effs.contains(&EFF_RIG_SLOT) {
            Some("Rig")
        } else if effs.contains(&EFF_SUBSYSTEM) {
            Some("Subsystem")
        } else {
            None
        }
    }

    pub fn is_turret(&self, t: &EveDogmaType) -> bool {
        self.type_effects(t).contains(&EFF_TURRET_FITTED)
    }

    pub fn is_launcher(&self, t: &EveDogmaType) -> bool {
        self.type_effects(t).contains(&EFF_LAUNCHER_FITTED)
    }

    pub fn is_active_module(&self, t: &EveDogmaType) -> bool {
        for &eid in self.type_effects(t) {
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
        let mut charge_groups = [0i32; 5];
        let mut cg_len = 0usize;
        for &aid in &CHARGE_GROUP_ATTRS {
            if let Some(gid) = self.type_attr_opt(mt, aid)
                && gid > 0.0
            {
                charge_groups[cg_len] = gid as i32;
                cg_len += 1;
            }
        }
        if cg_len == 0 {
            return Vec::new();
        }
        let req_size = self.type_attr_opt(mt, ATTR_CHARGE_SIZE).unwrap_or(0.0) as i32;
        let mod_cap = mt.capacity;
        let mut out = Vec::new();
        for &gid in &charge_groups[..cg_len] {
            if let Some(indices) = self.types_by_group.get(&gid) {
                for &idx in indices {
                    let ct = &self.types[idx as usize];
                    if ct.category_id != CAT_CHARGE {
                        continue;
                    }
                    if req_size > 0 {
                        let c_size = self.type_attr_opt(ct, ATTR_CHARGE_SIZE).unwrap_or(0.0) as i32;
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
    type_id: i32,
    category_id: i32,
    group_id: i32,
    volume: f64,
    attr_start: u32,
    attr_len: u16,
    eff_start: u32,
    eff_len: u16,
    sparse_attrs: [(i32, f64); 4],
    sparse_len: u8,
    req_skills: [i32; 6],
    req_skills_len: u8,
    state: ModState,
    other_uid: Option<usize>,
}

impl Entity {
    #[inline]
    fn from_type(t: &EveDogmaType, state: ModState, other_uid: Option<usize>) -> Self {
        Self {
            type_id: t.type_id,
            category_id: t.category_id,
            group_id: t.group_id,
            volume: t.volume,
            attr_start: t.attr_start,
            attr_len: t.attr_len,
            eff_start: t.eff_start,
            eff_len: t.eff_len,
            sparse_attrs: [(0, 0.0); 4],
            sparse_len: 0,
            req_skills: [0; 6],
            req_skills_len: 0,
            state,
            other_uid,
        }
    }

    #[inline]
    fn push_sparse_attr(&mut self, aid: i32, val: f64) {
        let len = self.sparse_len as usize;
        if len < self.sparse_attrs.len() {
            self.sparse_attrs[len] = (aid, val);
            self.sparse_len = (len + 1) as u8;
        }
    }

    #[inline]
    fn populate_req_skills(&mut self, sde: &DogmaSde, t: &EveDogmaType) {
        let mut count = 0usize;
        for &aid in &REQUIRED_SKILL_ATTRS {
            if let Some(v) = sde.type_attr_opt(t, aid)
                && v > 0.0
            {
                self.req_skills[count] = v as i32;
                count += 1;
            }
        }
        self.req_skills_len = count as u8;
    }

    #[inline]
    fn has_required_skill(&self, skill_type_id: i32) -> bool {
        self.req_skills[..self.req_skills_len as usize].contains(&skill_type_id)
    }

    #[inline]
    fn effects<'a>(&self, sde: &'a DogmaSde) -> &'a [i32] {
        if self.eff_len == 0 {
            &[]
        } else {
            let start = self.eff_start as usize;
            &sde.effect_arena[start..start + self.eff_len as usize]
        }
    }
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
        // Min-heap by time (total_cmp guarantees strict weak ordering even on NaN)
        other
            .time
            .total_cmp(&self.time)
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

impl PartialOrd for CapEvent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct EngineData<'a> {
    sde: &'a DogmaSde,
    entities: Vec<Entity>,
    modifiers: FxHashMap<(usize, i32), Vec<ModEntry>>,
}

#[derive(Default)]
struct ScratchSlot {
    pre_unpen: Vec<f64>,
    pre_pen_pos: Vec<f64>,
    pre_pen_neg: Vec<f64>,
    post_unpen: Vec<f64>,
    post_pen_pos: Vec<f64>,
    post_pen_neg: Vec<f64>,
}

impl ScratchSlot {
    fn clear(&mut self) {
        self.pre_unpen.clear();
        self.pre_pen_pos.clear();
        self.pre_pen_neg.clear();
        self.post_unpen.clear();
        self.post_pen_pos.clear();
        self.post_pen_neg.clear();
    }
}

struct EngineEvalState {
    cache: FxHashMap<(usize, i32), f64>,
    computing: FxHashSet<(usize, i32)>,
    scratch_pool: Vec<ScratchSlot>,
}

impl EngineEvalState {
    fn new() -> Self {
        Self {
            cache: FxHashMap::with_capacity_and_hasher(256, Default::default()),
            computing: FxHashSet::with_capacity_and_hasher(16, Default::default()),
            scratch_pool: Vec::with_capacity(4),
        }
    }
}

impl<'a> EngineData<'a> {
    #[inline]
    fn get_base_attr(&self, uid: usize, attr_id: i32) -> f64 {
        let e = &self.entities[uid];
        for &(aid, val) in &e.sparse_attrs[..e.sparse_len as usize] {
            if aid == attr_id {
                return val;
            }
        }
        if e.attr_len > 0 {
            let start = e.attr_start as usize;
            let slice = &self.sde.attr_arena[start..start + e.attr_len as usize];
            if let Ok(pos) = slice.binary_search_by_key(&attr_id, |&(aid, _)| aid) {
                return slice[pos].1;
            }
        }
        self.sde
            .attributes
            .get(&attr_id)
            .map(|a| a.default_value)
            .unwrap_or(0.0)
    }

    fn get_attr(&self, state: &mut EngineEvalState, uid: usize, attr_id: i32) -> f64 {
        let key = (uid, attr_id);
        if let Some(&cached) = state.cache.get(&key) {
            return cached;
        }
        if state.computing.contains(&key) {
            return self.get_base_attr(uid, attr_id);
        }
        state.computing.insert(key);
        let val = self.compute_attr(state, uid, attr_id);
        state.computing.remove(&key);
        state.cache.insert(key, val);
        val
    }

    fn compute_attr(&self, state: &mut EngineEvalState, uid: usize, attr_id: i32) -> f64 {
        let mut val = self.get_base_attr(uid, attr_id);
        let Some(mods) = self.modifiers.get(&(uid, attr_id)) else {
            return val;
        };
        if mods.is_empty() {
            return val;
        }

        let mut scratch = state.scratch_pool.pop().unwrap_or_default();
        scratch.clear();

        let mut pre_assign: Option<f64> = None;
        let mut post_assign: Option<f64> = None;
        let mut mod_add = 0.0;
        let mut mod_sub = 0.0;

        for &m in mods {
            let mv = self.get_attr(state, m.source_uid, m.modifying_attr);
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
                            scratch.pre_pen_pos.push(mult);
                        } else {
                            scratch.pre_pen_neg.push(mult);
                        }
                    } else {
                        scratch.pre_unpen.push(mult);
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
                            scratch.post_pen_pos.push(mult);
                        } else {
                            scratch.post_pen_neg.push(mult);
                        }
                    } else {
                        scratch.post_unpen.push(mult);
                    }
                }
                _ => {}
            }
        }

        if let Some(pa) = pre_assign {
            val = pa;
        }
        for &mult in &scratch.pre_unpen {
            val *= mult;
        }
        for chain in [&mut scratch.pre_pen_pos, &mut scratch.pre_pen_neg] {
            if !chain.is_empty() {
                chain.sort_by(|a, b| (b - 1.0).abs().total_cmp(&(a - 1.0).abs()));
                for (i, &mult) in chain.iter().enumerate() {
                    val *= 1.0 + (mult - 1.0) * stacking_factor(i + 1);
                }
            }
        }

        val += mod_add - mod_sub;

        for &mult in &scratch.post_unpen {
            val *= mult;
        }
        for chain in [&mut scratch.post_pen_pos, &mut scratch.post_pen_neg] {
            if !chain.is_empty() {
                chain.sort_by(|a, b| (b - 1.0).abs().total_cmp(&(a - 1.0).abs()));
                for (i, &mult) in chain.iter().enumerate() {
                    val *= 1.0 + (mult - 1.0) * stacking_factor(i + 1);
                }
            }
        }

        if let Some(pa) = post_assign {
            val = pa;
        }

        scratch.clear();
        state.scratch_pool.push(scratch);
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
    if !cap_capacity.is_finite()
        || cap_capacity <= 0.0
        || !cap_recharge_s.is_finite()
        || cap_events.is_empty()
    {
        return (true, 100.0, None);
    }
    let mut heap = BinaryHeap::with_capacity(cap_events.len());
    for (idx, &(period, drain)) in cap_events.iter().enumerate() {
        if !period.is_finite() || period <= 0.0 || !drain.is_finite() {
            continue;
        }
        heap.push(CapEvent {
            time: 0.0,
            idx,
            period,
            drain,
        });
    }
    if heap.is_empty() {
        return (true, 100.0, None);
    }
    let mut cap = cap_capacity;
    let mut t_cur = 0.0;
    let t_limit = 7200.0;
    let mut min_cap_seen = cap_capacity;
    let mut min_cap_after = cap_capacity;
    let mut depleted_at: Option<f64> = None;
    let mut steps = 0usize;
    let tau = cap_recharge_s.max(0.1);

    while let Some(ev) = heap.pop() {
        if ev.time > t_limit || steps >= 100_000 {
            break;
        }
        let dt = ev.time - t_cur;
        if dt > 0.0 {
            let u = (cap / cap_capacity).max(0.0).sqrt();
            let u_new = 1.0 + (u - 1.0) * (-5.0 * dt / tau).exp();
            cap = cap_capacity * u_new * u_new;
            t_cur = ev.time;
        }
        cap = (cap - ev.drain).min(cap_capacity);
        if !cap.is_finite() || cap < 0.0 {
            depleted_at = Some(t_cur);
            break;
        }
        if cap < min_cap_seen {
            min_cap_seen = cap;
        }
        if t_cur >= 600.0 && cap < min_cap_after {
            min_cap_after = cap;
        }
        let next_t = ev.time + ev.period;
        if next_t.is_finite() {
            heap.push(CapEvent {
                time: next_t,
                idx: ev.idx,
                period: ev.period,
                drain: ev.drain,
            });
        }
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
        let eq_clean = if eq.is_finite() {
            eq.clamp(0.0, 100.0)
        } else {
            100.0
        };
        (true, eq_clean, None)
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
    drone_uids: Vec<(usize, usize, Option<usize>)>,
    owned_uids: Vec<usize>,
    warnings: Vec<String>,
}

pub(crate) struct FitBuildInputs<'a> {
    pub modules: &'a [EngineModuleInput],
    pub drones: &'a [EngineDroneInput],
    pub implants: &'a [String],
    pub boosters: &'a [String],
    pub skill_level: u8,
    pub skill_overrides: &'a HashMap<String, u8>,
}

pub(crate) struct WeatherCapScale {
    pub cap_capacity_mult: f64,
    pub cap_recharge_mult: f64,
}

impl Default for WeatherCapScale {
    fn default() -> Self {
        Self {
            cap_capacity_mult: 1.0,
            cap_recharge_mult: 1.0,
        }
    }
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
    let cap_est = 2
        + sde.skill_indices.len()
        + implants.len()
        + boosters.len()
        + modules.len() * 2
        + drones.len();
    let mut entities: Vec<Entity> = Vec::with_capacity(cap_est);

    // 0: Character
    let char_uid = entities.len();
    let mut char_entity = Entity {
        type_id: 0,
        category_id: 1,
        group_id: 0,
        volume: 0.0,
        attr_start: 0,
        attr_len: 0,
        eff_start: 0,
        eff_len: 0,
        sparse_attrs: [
            (ATTR_MAX_LOCKED_TARGETS, 2.0),
            (ATTR_MISSILE_DMG_MULT, 1.0),
            (353, 0.0),     // maxActiveDrones
            (352, 20000.0), // droneControlDistance (m)
        ],
        sparse_len: 4,
        req_skills: [0; 6],
        req_skills_len: 0,
        state: ModState::Passive,
        other_uid: None,
    };
    let _ = &mut char_entity;
    entities.push(char_entity);

    // 1: Ship
    let ship_uid = entities.len();
    let mut ship_entity = Entity::from_type(ship_type, ModState::Passive, None);
    if ship_type.mass > 0.0 && sde.type_attr_opt(ship_type, ATTR_MASS) != Some(ship_type.mass) {
        ship_entity.push_sparse_attr(ATTR_MASS, ship_type.mass);
    }
    ship_entity.populate_req_skills(sde, ship_type);
    entities.push(ship_entity);

    // Skills (all published EVE skills from SDE, zero-clone attr/effect slices + sparse skill_level override)
    let clamped_lvl = skill_level.min(5) as f64;
    let overrides_lower: Option<FxHashMap<String, u8>> = if skill_overrides.is_empty() {
        None
    } else {
        let mut map =
            FxHashMap::with_capacity_and_hasher(skill_overrides.len(), Default::default());
        for (k, &v) in skill_overrides {
            map.insert(k.to_lowercase(), v.min(5));
        }
        Some(map)
    };

    let skill_start = entities.len();
    for &s_idx in &sde.skill_indices {
        let st = &sde.types[s_idx as usize];
        let eff_lvl = if let Some(ref ov_map) = overrides_lower {
            with_lower_ascii(&st.name, |low| ov_map.get(low).copied())
                .map(f64::from)
                .unwrap_or(clamped_lvl)
        } else {
            clamped_lvl
        };
        let mut se = Entity::from_type(st, ModState::Passive, None);
        se.push_sparse_attr(ATTR_SKILL_LEVEL, eff_lvl);
        entities.push(se);
    }
    let skill_end = entities.len();

    // Real SDE Implants & Combat Boosters (`CAT_IMPLANT`, category 20)
    let mut implant_uids: Vec<usize> = Vec::with_capacity(implants.len() + boosters.len());
    for imp_name in implants.iter().chain(boosters.iter()) {
        if let Some(it) = sde.resolve_type(imp_name, Some(CAT_IMPLANT)) {
            let uid = entities.len();
            entities.push(Entity::from_type(it, ModState::Passive, None));
            implant_uids.push(uid);
        }
    }

    // Fitted modules, rigs, subsystems + charges
    let mut module_uids: Vec<usize> = Vec::with_capacity(modules.len());
    let mut charge_uids: Vec<usize> = Vec::with_capacity(modules.len());
    let mut warnings: Vec<String> = Vec::new();

    for m_in in modules {
        let Some(mt) = sde.resolve_module_or_subsystem(&m_in.name) else {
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
        let mut me = Entity::from_type(mt, state, None);
        me.populate_req_skills(sde, mt);
        entities.push(me);
        module_uids.push(mod_uid);

        if let Some(ref chg_name) = m_in.charge
            && let Some(ct) = sde.resolve_type(chg_name, Some(CAT_CHARGE))
        {
            let chg_uid = entities.len();
            let mut ce = Entity::from_type(ct, ModState::Passive, Some(mod_uid));
            ce.populate_req_skills(sde, ct);
            entities.push(ce);
            entities[mod_uid].other_uid = Some(chg_uid);
            charge_uids.push(chg_uid);
        }
    }

    // Drones (keep active_opt aligned inside drone_uids so unresolved entries never shift indices)
    let mut drone_uids: Vec<(usize, usize, Option<usize>)> = Vec::with_capacity(drones.len());
    for d_in in drones {
        if let Some(dt) = sde.resolve_type(&d_in.name, Some(CAT_DRONE)) {
            let d_uid = entities.len();
            let mut de = Entity::from_type(dt, ModState::Active, None);
            de.populate_req_skills(sde, dt);
            entities.push(de);
            drone_uids.push((d_uid, d_in.qty.max(1), d_in.active));
        }
    }

    let mut owned_uids =
        Vec::with_capacity(1 + module_uids.len() + charge_uids.len() + drone_uids.len());
    owned_uids.push(ship_uid);
    owned_uids.extend_from_slice(&module_uids);
    owned_uids.extend_from_slice(&charge_uids);
    for &(du, _, _) in &drone_uids {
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
    data: &mut EngineData<'_>,
    char_uid: usize,
    ship_uid: usize,
    reg_uids: &[usize],
    module_uids: &[usize],
    owned_uids: &[usize],
) {
    let sde = data.sde;
    for &src_uid in reg_uids {
        let state = data.entities[src_uid].state;
        let other_uid = data.entities[src_uid].other_uid;
        let effs = data.entities[src_uid].effects(sde);
        for &eid in effs {
            if eid == EFF_SKILL_EFFECT || eid == EFF_ONLINE {
                continue;
            }
            let Some(ed) = sde.effects.get(&eid) else {
                continue;
            };
            if !effect_is_active(state, ed.effect_category) {
                continue;
            }
            if apply_builtin_effect(data, ship_uid, src_uid, eid) {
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
                apply_dogma_modifier(data, m, eid, &mod_ctx);
            }
        }
    }
}

fn apply_builtin_effect(
    data: &mut EngineData<'_>,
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
            data.add_modifier(ship_uid, ATTR_MASS, mk(ATTR_MASS_ADDITION, OP_MOD_ADD));
            data.add_modifier(
                ship_uid,
                ATTR_SIG_RADIUS,
                mk(ATTR_SIG_RADIUS_BONUS, OP_POST_PERCENT),
            );
            true
        }
        EFF_AB => {
            data.add_modifier(ship_uid, ATTR_MASS, mk(ATTR_MASS_ADDITION, OP_MOD_ADD));
            true
        }
        EFF_ADAPTIVE_ARMOR_HARDENER => {
            for ra in [
                ATTR_ARMOR_EM_RES,
                ATTR_ARMOR_EXP_RES,
                ATTR_ARMOR_KIN_RES,
                ATTR_ARMOR_THM_RES,
            ] {
                data.add_modifier(ship_uid, ra, mk(ra, OP_PRE_MUL));
            }
            true
        }
        EFF_HARDPOINT_MODIFIER => {
            data.add_modifier(ship_uid, ATTR_TURRET_SLOTS, mk(1368, OP_MOD_ADD));
            data.add_modifier(ship_uid, ATTR_LAUNCHER_SLOTS, mk(1369, OP_MOD_ADD));
            true
        }
        EFF_SLOT_MODIFIER => {
            data.add_modifier(ship_uid, ATTR_HI_SLOTS, mk(1374, OP_MOD_ADD));
            data.add_modifier(ship_uid, ATTR_MED_SLOTS, mk(1375, OP_MOD_ADD));
            data.add_modifier(ship_uid, ATTR_LOW_SLOTS, mk(1376, OP_MOD_ADD));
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
    data: &mut EngineData<'_>,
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
    match m.func {
        DogmaFunc::ItemModifier => {
            let tgt = match m.domain {
                DogmaDomain::ShipId => Some(ctx.ship_uid),
                DogmaDomain::CharId => Some(ctx.char_uid),
                DogmaDomain::ItemId => Some(ctx.src_uid),
                DogmaDomain::OtherId => ctx.other_uid,
                DogmaDomain::Unknown => None,
            };
            if let Some(t_uid) = tgt {
                data.add_modifier(t_uid, m.modified_attr, spec);
            }
        }
        DogmaFunc::LocationModifier if m.domain == DogmaDomain::ShipId => {
            for &mu in ctx.module_uids {
                data.add_modifier(mu, m.modified_attr, spec);
            }
        }
        DogmaFunc::LocationGroupModifier if m.domain == DogmaDomain::ShipId && m.group_id > 0 => {
            for &mu in ctx.module_uids {
                if data.entities[mu].group_id == m.group_id {
                    data.add_modifier(mu, m.modified_attr, spec);
                }
            }
        }
        DogmaFunc::LocationRequiredSkillModifier
            if m.domain == DogmaDomain::ShipId && m.skill_type_id > 0 =>
        {
            for &mu in ctx.module_uids {
                if data.entities[mu].has_required_skill(m.skill_type_id) {
                    data.add_modifier(mu, m.modified_attr, spec);
                }
            }
        }
        DogmaFunc::OwnerRequiredSkillModifier
            if m.domain == DogmaDomain::CharId && m.skill_type_id > 0 =>
        {
            for &ou in ctx.owned_uids {
                if data.entities[ou].has_required_skill(m.skill_type_id) {
                    data.add_modifier(ou, m.modified_attr, spec);
                }
            }
        }
        _ => {}
    }
}

fn evaluate_resources_and_slots(
    data: &EngineData<'_>,
    state: &mut EngineEvalState,
    ship_uid: usize,
    ship_name: &str,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let sde = data.sde;
    result.high_slots_max = data
        .get_attr(state, ship_uid, ATTR_HI_SLOTS)
        .round()
        .max(0.0) as usize;
    result.med_slots_max = data
        .get_attr(state, ship_uid, ATTR_MED_SLOTS)
        .round()
        .max(0.0) as usize;
    result.low_slots_max = data
        .get_attr(state, ship_uid, ATTR_LOW_SLOTS)
        .round()
        .max(0.0) as usize;
    result.rig_slots_max = data
        .get_attr(state, ship_uid, ATTR_RIG_SLOTS)
        .round()
        .max(0.0) as usize;
    result.sub_slots_max = data
        .get_attr(state, ship_uid, ATTR_SUBSYSTEM_SLOTS)
        .round()
        .max(0.0) as usize;
    result.turrets_max = data
        .get_attr(state, ship_uid, ATTR_TURRET_SLOTS)
        .round()
        .max(0.0) as usize;
    result.launchers_max = data
        .get_attr(state, ship_uid, ATTR_LAUNCHER_SLOTS)
        .round()
        .max(0.0) as usize;

    result.cpu_max = data.get_attr(state, ship_uid, ATTR_CPU_OUTPUT);
    result.pg_max = data.get_attr(state, ship_uid, ATTR_POWER_OUTPUT);
    result.cal_max = data.get_attr(state, ship_uid, ATTR_UPGRADE_CAPACITY);

    let mut group_counts: FxHashMap<i32, usize> =
        FxHashMap::with_capacity_and_hasher(module_uids.len(), Default::default());
    let ship_rig_size = data.get_attr(state, ship_uid, ATTR_RIG_SIZE).round() as i32;

    for &mu in module_uids {
        if data.entities[mu].state != ModState::Offline {
            result.cpu_used += data.get_attr(state, mu, ATTR_CPU);
            result.pg_used += data.get_attr(state, mu, ATTR_POWER);
        }
        result.cal_used += data.get_attr(state, mu, ATTR_UPGRADE_COST);
        let tid = data.entities[mu].type_id;
        let gid = data.entities[mu].group_id;
        *group_counts.entry(gid).or_insert(0) += 1;
        if let Some(mt) = sde.type_by_id(tid) {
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

    let mut warned_groups: FxHashSet<i32> =
        FxHashSet::with_capacity_and_hasher(8, Default::default());
    for &mu in module_uids {
        let gid = data.entities[mu].group_id;
        if warned_groups.contains(&gid) {
            continue;
        }
        let max_grp = data.get_attr(state, mu, ATTR_MAX_GROUP_FITTED).round() as usize;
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
    data: &EngineData<'_>,
    state: &mut EngineEvalState,
    ship_uid: usize,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let shield_hp = data
        .get_attr(state, ship_uid, ATTR_SHIELD_CAPACITY)
        .max(0.0);
    let armor_hp = data.get_attr(state, ship_uid, ATTR_ARMOR_HP).max(0.0);
    let hull_hp = data.get_attr(state, ship_uid, ATTR_HP).max(0.0);

    let mut get_res = |aid: i32| -> f64 {
        let v = data.get_attr(state, ship_uid, aid);
        if v.is_finite() {
            1.0 - v.clamp(0.001, 1.0)
        } else {
            0.0
        }
    };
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

    let sh_rech_s = (data.get_attr(state, ship_uid, ATTR_SHIELD_RECHARGE_RATE) / 1000.0).max(0.1);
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
            data.entities[mu].state,
            ModState::Active | ModState::Overheated
        ) {
            continue;
        }
        let effs = data.entities[mu].effects(data.sde);
        let is_sh =
            effs.contains(&EFF_SHIELD_BOOSTING) || effs.contains(&EFF_FUELED_SHIELD_BOOSTING);
        let is_ar = effs.contains(&EFF_ARMOR_REPAIR) || effs.contains(&EFF_FUELED_ARMOR_REPAIR);
        let is_fueled_ar = effs.contains(&EFF_FUELED_ARMOR_REPAIR);
        let has_chg = data.entities[mu].other_uid.is_some();
        if is_sh {
            let amt = data.get_attr(state, mu, ATTR_SHIELD_BONUS);
            let dur_s = data.get_attr(state, mu, ATTR_DURATION) / 1000.0;
            if amt > 0.0 && dur_s > 0.0 {
                active_shield_hps += amt / dur_s;
            }
        }
        if is_ar {
            let mut amt = data.get_attr(state, mu, ATTR_ARMOR_DAMAGE_AMOUNT);
            let dur_s = data.get_attr(state, mu, ATTR_DURATION) / 1000.0;
            if is_fueled_ar && has_chg {
                let mult = data.get_attr(state, mu, ATTR_CHARGED_ARMOR_DMG_MULT);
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
    data: &EngineData<'_>,
    state: &mut EngineEvalState,
    char_uid: usize,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let sde = data.sde;
    let missile_mult = data.get_attr(state, char_uid, ATTR_MISSILE_DMG_MULT);
    let missile_mult = if missile_mult > 0.0 {
        missile_mult
    } else {
        1.0
    };
    result.modules = Vec::with_capacity(module_uids.len());

    for &mu in module_uids {
        let tid = data.entities[mu].type_id;
        let mod_state = data.entities[mu].state;
        let active = matches!(mod_state, ModState::Active | ModState::Overheated);
        let mt_opt = sde.type_by_id(tid);
        let (mod_name, slot_str) = mt_opt
            .map(|mt| {
                (
                    mt.name.clone(),
                    sde.slot_type(mt).unwrap_or("Other").to_string(),
                )
            })
            .unwrap_or_else(|| ("Unknown".to_string(), "Other".to_string()));

        let m_cpu = if mod_state == ModState::Offline {
            0.0
        } else {
            data.get_attr(state, mu, ATTR_CPU)
        };
        let m_pg = if mod_state == ModState::Offline {
            0.0
        } else {
            data.get_attr(state, mu, ATTR_POWER)
        };
        let m_cal = data.get_attr(state, mu, ATTR_UPGRADE_COST);
        let m_cap = data.get_attr(state, mu, ATTR_CAP_NEED);
        let dur_ms = {
            let d = data.get_attr(state, mu, ATTR_DURATION);
            if d > 0.0 {
                d
            } else {
                data.get_attr(state, mu, ATTR_SPEED)
            }
        };
        let mut missile_range_km = 0.0;
        let mut m_dps = 0.0;
        let mut m_volley = 0.0;

        if active
            && let Some(cu) = data.entities[mu].other_uid
            && let Some(mt) = mt_opt
        {
            let dmg_sum = data.get_attr(state, cu, ATTR_EM_DMG)
                + data.get_attr(state, cu, ATTR_THM_DMG)
                + data.get_attr(state, cu, ATTR_KIN_DMG)
                + data.get_attr(state, cu, ATTR_EXP_DMG);
            let cycle_s = data.get_attr(state, mu, ATTR_SPEED) / 1000.0;
            if sde.is_turret(mt) && dmg_sum > 0.0 && cycle_s > 0.0 {
                let dm = data.get_attr(state, mu, ATTR_DAMAGE_MULT);
                let dm = if dm > 0.0 { dm } else { 1.0 };
                m_volley = dmg_sum * dm;
                m_dps = m_volley / cycle_s;
                result.turret_volley += m_volley;
                result.alpha_volley += m_volley;
                result.turret_dps += m_dps;
            } else if sde.is_launcher(mt) {
                let m_vel = data.get_attr(state, cu, ATTR_MAX_VELOCITY);
                let m_delay_ms = data.get_attr(state, cu, ATTR_EXPLOSION_DELAY);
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

        let state_str = match mod_state {
            ModState::Passive => "Passive",
            ModState::Offline => "Offline",
            ModState::Online => "Online",
            ModState::Active => "Active",
            ModState::Overheated => "Overheated",
        }
        .to_string();

        result.modules.push(ModuleDogmaSummary {
            name: mod_name,
            slot: slot_str,
            state: state_str,
            cpu: m_cpu,
            pg: m_pg,
            cal: m_cal,
            cap_need: m_cap,
            duration_s: dur_ms / 1000.0,
            dps: m_dps,
            volley: m_volley,
            optimal_km: data.get_attr(state, mu, ATTR_MAX_RANGE) / 1000.0,
            falloff_km: data.get_attr(state, mu, ATTR_FALLOFF) / 1000.0,
            tracking: data.get_attr(state, mu, ATTR_TRACKING_SPEED),
            missile_range_km,
        });
    }
}

fn evaluate_drone_offense(
    data: &EngineData<'_>,
    state: &mut EngineEvalState,
    char_uid: usize,
    ship_uid: usize,
    drone_uids: &[(usize, usize, Option<usize>)],
    result: &mut DogmaFitResult,
) {
    let sde = data.sde;
    result.drone_bw_max = data.get_attr(state, ship_uid, ATTR_DRONE_BANDWIDTH);
    result.drone_bay_max = data.get_attr(state, ship_uid, ATTR_DRONE_CAPACITY);
    let max_active_drones = {
        let v = data.get_attr(state, char_uid, 353).round().clamp(0.0, 5.0) as usize;
        if v == 0 { 5 } else { v }
    };

    for &(du, qty, active_opt) in drone_uids {
        let vol = data.entities[du].volume.max(0.0);
        let bw = data.get_attr(state, du, ATTR_DRONE_BANDWIDTH_USED).max(0.0);
        if vol.is_finite() {
            result.drone_bay_used += vol * qty as f64;
        }
        let remaining_slots = max_active_drones.saturating_sub(result.active_drones_count);
        let desired_active = active_opt.unwrap_or(qty).min(qty).min(remaining_slots);

        let dmg_sum = data.get_attr(state, du, ATTR_EM_DMG)
            + data.get_attr(state, du, ATTR_THM_DMG)
            + data.get_attr(state, du, ATTR_KIN_DMG)
            + data.get_attr(state, du, ATTR_EXP_DMG);
        let dm = data.get_attr(state, du, ATTR_DAMAGE_MULT);
        let dm = if dm > 0.0 { dm } else { 1.0 };
        let cycle_s = (data.get_attr(state, du, ATTR_SPEED) / 1000.0).max(0.1);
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
            } else {
                break;
            }
        }
        if launched > 0 {
            let dname = sde
                .type_by_id(data.entities[du].type_id)
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "Drone".to_string());
            result.active_drones.push((dname, launched));
        }
    }
    result.total_dps = result.turret_dps + result.missile_dps + result.drone_dps;
}

fn evaluate_capacitor(
    data: &EngineData<'_>,
    state: &mut EngineEvalState,
    ship_uid: usize,
    module_uids: &[usize],
    cap_scale: &WeatherCapScale,
    result: &mut DogmaFitResult,
) {
    let sde = data.sde;
    let base_cap = data.get_attr(state, ship_uid, ATTR_CAP_CAPACITY).max(0.0);
    let base_rech = (data.get_attr(state, ship_uid, ATTR_RECHARGE_RATE) / 1000.0).max(0.1);
    let cap_mult = if cap_scale.cap_capacity_mult.is_finite() {
        cap_scale.cap_capacity_mult.max(0.1)
    } else {
        1.0
    };
    let rech_mult = if cap_scale.cap_recharge_mult.is_finite() {
        cap_scale.cap_recharge_mult.max(0.1)
    } else {
        1.0
    };
    result.cap_capacity = base_cap * cap_mult;
    result.cap_recharge_s = (base_rech * rech_mult).max(0.1);
    result.cap_peak_gj_s = if result.cap_capacity > 0.0 {
        2.5 * result.cap_capacity / result.cap_recharge_s
    } else {
        0.0
    };

    for &mu in module_uids {
        if !matches!(
            data.entities[mu].state,
            ModState::Active | ModState::Overheated
        ) {
            continue;
        }
        let effs = data.entities[mu].effects(sde);
        if effs.contains(&EFF_POWER_BOOSTER) {
            let dur_ms = data.get_attr(state, mu, ATTR_DURATION);
            if dur_ms > 0.0
                && let Some(cu) = data.entities[mu].other_uid
            {
                let inj = data.get_attr(state, cu, ATTR_CAP_BONUS);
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
        for &eid in effs {
            if eid == EFF_ONLINE {
                continue;
            }
            if let Some(ed) = sde.effects.get(&eid)
                && matches!(ed.effect_category, 1..=3)
            {
                if ed.discharge_attr > 0 {
                    cap_need = cap_need.max(data.get_attr(state, mu, ed.discharge_attr));
                }
                if ed.duration_attr > 0 {
                    dur_ms = dur_ms.max(data.get_attr(state, mu, ed.duration_attr));
                }
            }
        }
        if cap_need <= 0.0 {
            cap_need = data.get_attr(state, mu, ATTR_CAP_NEED);
        }
        if dur_ms <= 0.0 {
            let d = data.get_attr(state, mu, ATTR_DURATION);
            dur_ms = if d > 0.0 {
                d
            } else {
                data.get_attr(state, mu, ATTR_SPEED)
            };
        }
        if cap_need > 0.0 && dur_ms > 0.0 {
            let react = data.get_attr(state, mu, ATTR_REACTIVATION_DELAY).max(0.0);
            let period = (dur_ms + react) / 1000.0;
            if period > 0.0 {
                result.cap_drain_gj_s += cap_need / period;
                result.cap_events.push((period, cap_need));
            }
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
    data: &EngineData<'_>,
    state: &mut EngineEvalState,
    char_uid: usize,
    ship_uid: usize,
    module_uids: &[usize],
    result: &mut DogmaFitResult,
) {
    let total_mass = data.get_attr(state, ship_uid, ATTR_MASS).max(1.0);
    let total_agility = data.get_attr(state, ship_uid, ATTR_AGILITY).max(0.0);
    result.align_time_s = -(0.25f64.ln()) * total_mass * total_agility * 1e-6;
    result.cold_velocity = data.get_attr(state, ship_uid, ATTR_MAX_VELOCITY).max(0.0);
    result.max_velocity = result.cold_velocity;
    for &mu in module_uids {
        if !matches!(
            data.entities[mu].state,
            ModState::Active | ModState::Overheated
        ) {
            continue;
        }
        let effs = data.entities[mu].effects(data.sde);
        if effs.contains(&EFF_MWD) || effs.contains(&EFF_AB) {
            let sf = data.get_attr(state, mu, ATTR_SPEED_FACTOR);
            let thrust = data.get_attr(state, mu, ATTR_SPEED_BOOST_FACTOR);
            if sf > 0.0 && thrust > 0.0 {
                result.max_velocity =
                    result.cold_velocity * (1.0 + (sf / 100.0) * (thrust / total_mass));
            }
        }
    }
    let base_warp = {
        let v = data.get_attr(state, ship_uid, ATTR_BASE_WARP_SPEED);
        if v > 0.0 { v } else { 1.0 }
    };
    let warp_mult = {
        let v = data.get_attr(state, ship_uid, ATTR_WARP_SPEED_MULT);
        if v > 0.0 { v } else { 1.0 }
    };
    result.warp_speed = base_warp * warp_mult;
    result.sig_radius = data.get_attr(state, ship_uid, ATTR_SIG_RADIUS);
    result.lock_range_km = data.get_attr(state, ship_uid, ATTR_MAX_TARGET_RANGE) / 1000.0;
    result.scan_resolution = data.get_attr(state, ship_uid, ATTR_SCAN_RESOLUTION);

    let ship_tgt = data
        .get_attr(state, ship_uid, ATTR_MAX_LOCKED_TARGETS)
        .round()
        .max(0.0) as usize;
    let char_tgt = data
        .get_attr(state, char_uid, ATTR_MAX_LOCKED_TARGETS)
        .round()
        .max(0.0) as usize;
    result.max_locked_targets = ship_tgt.min(char_tgt);

    let sensors = [
        ("Radar", data.get_attr(state, ship_uid, ATTR_SCAN_RADAR)),
        ("Ladar", data.get_attr(state, ship_uid, ATTR_SCAN_LADAR)),
        (
            "Magnetometric",
            data.get_attr(state, ship_uid, ATTR_SCAN_MAGNETOMETRIC),
        ),
        (
            "Gravimetric",
            data.get_attr(state, ship_uid, ATTR_SCAN_GRAVIMETRIC),
        ),
    ];
    let (sensor_type, sensor_strength) = sensors
        .iter()
        .copied()
        .max_by(|a, b| a.1.total_cmp(&b.1))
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
    evaluate_dogma_fit_with_weather(
        hull_name,
        &FitBuildInputs {
            modules,
            drones,
            implants,
            boosters,
            skill_level,
            skill_overrides,
        },
        &WeatherCapScale::default(),
    )
}

pub(crate) fn evaluate_dogma_fit_with_weather(
    hull_name: &str,
    inputs: &FitBuildInputs<'_>,
    cap_scale: &WeatherCapScale,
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

    let built = build_fit_entities(sde, ship_type, inputs);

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
    reg_uids.extend(built.drone_uids.iter().map(|&(du, _, _)| du));

    let mut data = EngineData {
        sde,
        entities: built.entities,
        modifiers: FxHashMap::with_capacity_and_hasher(128, Default::default()),
    };

    register_entity_effects(
        &mut data,
        built.char_uid,
        built.ship_uid,
        &reg_uids,
        &built.module_uids,
        &built.owned_uids,
    );

    let mut state = EngineEvalState::new();
    let mut result = DogmaFitResult {
        hull_found: true,
        hull_name: ship_type.name.clone(),
        warnings: built.warnings,
        ..Default::default()
    };

    evaluate_resources_and_slots(
        &data,
        &mut state,
        built.ship_uid,
        &ship_type.name,
        &built.module_uids,
        &mut result,
    );
    evaluate_defense_and_tank(
        &data,
        &mut state,
        built.ship_uid,
        &built.module_uids,
        &mut result,
    );
    evaluate_module_offense(
        &data,
        &mut state,
        built.char_uid,
        &built.module_uids,
        &mut result,
    );
    evaluate_drone_offense(
        &data,
        &mut state,
        built.char_uid,
        built.ship_uid,
        &built.drone_uids,
        &mut result,
    );
    evaluate_capacitor(
        &data,
        &mut state,
        built.ship_uid,
        &built.module_uids,
        cap_scale,
        &mut result,
    );
    evaluate_mobility_and_sensors(
        &data,
        &mut state,
        built.char_uid,
        built.ship_uid,
        &built.module_uids,
        &mut result,
    );

    result
}
