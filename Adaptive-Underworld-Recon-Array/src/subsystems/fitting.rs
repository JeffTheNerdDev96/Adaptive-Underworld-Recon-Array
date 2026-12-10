// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Fitting Lab & Full EVE Online Dogma Calculation Engine (Official CCP SDE):
// - Backed 100% by official CCP Static Data Export (compiled into OUT_DIR/eve_dogma.bin)
// - EFT import/export parser ([Ship, Fit Name], Low/Med/High/Rig/Sub/Drone/Cargo)
// - Real SDE `CAT_IMPLANT` pirate implant sets & boosters + per-skill overrides
// - Full 6-phenomenon Wormhole weather (C1-C6) with single-pass capacitor simulation
// - Pre-fit validation: slot limits, turret/launcher hardpoints, rig size,
//   `maxGroupFitted` limits, and exact unrecognized module rejection

//! Ship fitting model, EFT import/export, implant/booster/wormhole-weather post-fit modifiers, and Dogma engine bridge.

use crate::core::eve_data::{ResistProfile, modules_data, ships_data};
use crate::subsystems::dogma_engine::{
    ATTR_MAX_GROUP_FITTED, ATTR_RIG_SIZE, ATTR_SIG_RADIUS, CAT_DRONE, CAT_SHIP, EngineDroneInput,
    EngineModuleInput, FitBuildInputs, ModState, ModuleDogmaSummary, WeatherCapScale, dogma_sde,
    evaluate_dogma_fit_with_weather,
};
use std::borrow::Cow;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct FittedModule {
    pub name: String,
    pub charge: Option<String>,
    pub online: bool,
    pub overheated: bool,
    /// When `true` and `online == true`, active modules are kept online but deactivated (`ModState::Online`).
    pub inactive_online: bool,
    pub slot_kind: String, // "Low", "Med", "High", "Rig", "Subsystem"
}

#[derive(Debug, Clone)]
pub struct DroneStack {
    pub name: String,
    pub qty: usize,
}

#[derive(Debug, Clone)]
pub struct ShipFit {
    pub hull: String,
    pub fit_name: String,
    pub low_slots: Vec<FittedModule>,
    pub med_slots: Vec<FittedModule>,
    pub high_slots: Vec<FittedModule>,
    pub rig_slots: Vec<FittedModule>,
    pub sub_slots: Vec<FittedModule>,
    pub drones: Vec<DroneStack>,
    pub cargo: Vec<(String, usize)>,
    pub skill_level: u8, // 5 = All V (default), 4 = All IV, 0 = Base Hull
    pub skill_overrides: HashMap<String, u8>,
    pub implant_set: String,
    pub custom_implants: Vec<String>,
    pub booster: String,
    pub weather_effect: String,
    pub weather_class: String,
}

impl Default for ShipFit {
    fn default() -> Self {
        Self {
            hull: String::new(),
            fit_name: String::new(),
            low_slots: Vec::new(),
            med_slots: Vec::new(),
            high_slots: Vec::new(),
            rig_slots: Vec::new(),
            sub_slots: Vec::new(),
            drones: Vec::new(),
            cargo: Vec::new(),
            skill_level: 5,
            skill_overrides: HashMap::new(),
            implant_set: "None".to_string(),
            custom_implants: Vec::new(),
            booster: "None".to_string(),
            weather_effect: "None".to_string(),
            weather_class: "C3".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FitStats {
    pub hull_found: bool,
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
    pub active_shield_ehps: f64,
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
    pub turret_dps: f64,
    pub missile_dps: f64,
    pub weapon_dps: f64,
    pub drone_dps: f64,
    pub total_dps: f64,
    pub turret_volley: f64,
    pub missile_volley: f64,
    pub drone_volley: f64,
    pub alpha_volley: f64,
    pub active_rep_hps: f64,
    pub active_drones_count: usize,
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

/// Standard EVE Online stacking penalty: S(n) = exp(-(n-1)^2 / 7.1289) for 1-indexed n.
pub fn stacking_penalty_factor(rank_1_based: usize) -> f64 {
    if rank_1_based <= 1 {
        return 1.0;
    }
    let n = (rank_1_based - 1) as f64;
    (-(n * n) / 7.1289).exp()
}

pub fn calculate_layer_ehp(hp: f64, r: &ResistProfile) -> f64 {
    if !hp.is_finite() || hp <= 0.0 {
        return 0.0;
    }
    hp * avg_resist_multiplier(r)
}

fn avg_resist_multiplier(r: &ResistProfile) -> f64 {
    let em = if r.em.is_finite() { 1.0 - r.em } else { 1.0 };
    let thm = if r.thermal.is_finite() {
        1.0 - r.thermal
    } else {
        1.0
    };
    let kin = if r.kinetic.is_finite() {
        1.0 - r.kinetic
    } else {
        1.0
    };
    let exp = if r.explosive.is_finite() {
        1.0 - r.explosive
    } else {
        1.0
    };
    let avg_res = (em + thm + kin + exp) / 4.0;
    if !avg_res.is_finite() || avg_res <= 0.0001 {
        10000.0
    } else {
        1.0 / avg_res
    }
}

fn scale_resist_profile(r: &mut ResistProfile, delta: f64) {
    if !delta.is_finite() {
        return;
    }
    // Wormhole resist modifiers adjust damage-taken factor (negative delta = resist penalty)
    let factor = (1.0 - delta).max(0.05);
    let scale_one = |val: f64| -> f64 {
        if !val.is_finite() {
            0.0
        } else {
            (1.0 - (1.0 - val) * factor).clamp(0.0, 0.99)
        }
    };
    r.em = scale_one(r.em);
    r.thermal = scale_one(r.thermal);
    r.kinetic = scale_one(r.kinetic);
    r.explosive = scale_one(r.explosive);
}

/// Expand a High-grade pirate implant set name into its 6 official CCP SDE `CAT_IMPLANT` names.
fn expand_implant_set(set_name: &str) -> Vec<String> {
    let base = match set_name {
        "High-grade Amulet" => "High-grade Amulet",
        "High-grade Nirvana" => "High-grade Nirvana",
        "High-grade Crystal" => "High-grade Crystal",
        "High-grade Asklepian" => "High-grade Asklepian",
        "High-grade Snake" => "High-grade Snake",
        "High-grade Nomad" => "High-grade Nomad",
        _ => return Vec::new(),
    };
    ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Omega"]
        .iter()
        .map(|slot| format!("{} {}", base, slot))
        .collect()
}

/// Map UI combat booster preset name to official CCP SDE `CAT_IMPLANT` name.
fn expand_booster(booster: &str) -> Vec<String> {
    match booster {
        "Blue Pill (Improved)" => vec!["Improved Blue Pill Booster".to_string()],
        "Exile (Improved)" => vec!["Improved Exile Booster".to_string()],
        "Drop (Improved)" => vec!["Improved Drop Booster".to_string()],
        "Quafe Zero" => vec!["Quafe Zero Classic".to_string()],
        _ => Vec::new(),
    }
}

/// Maximum EFT import payload size (1 MiB) to prevent UI stalls on huge pastes.
pub const MAX_EFT_BYTES: usize = 1_048_576;
const MAX_EFT_LINES: usize = 2_000;
const MAX_DRONE_QTY: usize = 10_000;

fn strip_offline_flag(line: &str) -> (Cow<'_, str>, bool) {
    let bytes = line.as_bytes();
    let Some(first) = bytes
        .windows(8)
        .position(|w| w.eq_ignore_ascii_case(b"/offline"))
    else {
        return (Cow::Borrowed(line), true);
    };
    if !bytes[first + 8..]
        .windows(8)
        .any(|w| w.eq_ignore_ascii_case(b"/offline"))
        && line[first + 8..].trim().is_empty()
    {
        return (Cow::Borrowed(line[..first].trim()), false);
    }
    let mut out = String::with_capacity(line.len().saturating_sub(8));
    let mut i = 0usize;
    let mut pos = first;
    loop {
        out.push_str(&line[i..pos]);
        i = pos + 8;
        if let Some(next_rel) = line.as_bytes()[i..]
            .windows(8)
            .position(|w| w.eq_ignore_ascii_case(b"/offline"))
        {
            pos = i + next_rel;
        } else {
            out.push_str(&line[i..]);
            break;
        }
    }
    (Cow::Owned(out.trim().to_string()), false)
}

pub fn parse_eft(raw_text: &str) -> ShipFit {
    let bounded = if raw_text.len() > MAX_EFT_BYTES {
        let mut end = MAX_EFT_BYTES;
        while !raw_text.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        &raw_text[..end]
    } else {
        raw_text
    };
    let sde = dogma_sde();
    let mut fit = ShipFit::default();

    let mut section_idx = 0usize; // 0=low, 1=med, 2=high, 3=rig, 4=sub/drones, 5+=drones/cargo
    let mut seen_header = false;
    let mut prev_blank = false;

    for raw_line in bounded.lines().take(MAX_EFT_LINES) {
        let line = raw_line.trim();
        if line.is_empty() {
            if seen_header && !prev_blank {
                section_idx += 1;
                prev_blank = true;
            }
            continue;
        }
        prev_blank = false;

        if !seen_header && line.starts_with('[') && line.ends_with(']') {
            let inner = &line[1..line.len() - 1];
            if let Some((hull, name)) = inner.split_once(',') {
                fit.hull = hull.trim().to_string();
                fit.fit_name = name.trim().to_string();
            } else {
                fit.hull = inner.trim().to_string();
                fit.fit_name = "Unnamed Fit".to_string();
            }
            seen_header = true;
            continue;
        }

        if line.starts_with("[Empty ") {
            continue;
        }

        let (cleaned_cow, online) = strip_offline_flag(line);
        let cleaned_line = cleaned_cow.as_ref();

        // Check for "Item xN" (drones or cargo) using real CCP SDE category
        if let Some((item_part, qty_part)) = cleaned_line.rsplit_once(" x")
            && let Ok(qty) = qty_part.trim().parse::<usize>()
        {
            let item_name = item_part.trim().to_string();
            let is_drone = sde.resolve_type(&item_name, Some(CAT_DRONE)).is_some();
            if is_drone {
                fit.drones.push(DroneStack {
                    name: item_name,
                    qty: qty.min(MAX_DRONE_QTY),
                });
            } else {
                fit.cargo.push((item_name, qty));
            }
            continue;
        }

        // Single-quantity drone without `xN` in drone/cargo sections
        if section_idx >= 4
            && !cleaned_line.contains(',')
            && sde.resolve_type(cleaned_line, Some(CAT_DRONE)).is_some()
        {
            fit.drones.push(DroneStack {
                name: cleaned_line.to_string(),
                qty: 1,
            });
            continue;
        }

        let (mod_name, charge) = if let Some((m, c)) = cleaned_line.split_once(',') {
            (m.trim().to_string(), Some(c.trim().to_string()))
        } else {
            (cleaned_line.to_string(), None)
        };

        // Determine slot from exact CCP SDE Dogma effects first, fallback to EFT block order
        let slot_kind = if let Some(mt) = sde.resolve_module_or_subsystem(&mod_name) {
            sde.slot_type(mt).unwrap_or("Low")
        } else {
            match section_idx {
                0 => "Low",
                1 => "Med",
                2 => "High",
                3 => "Rig",
                4 => "Subsystem",
                _ => {
                    // Never fall unrecognized cargo/misc lines into rig_slots!
                    fit.cargo.push((mod_name, 1));
                    continue;
                }
            }
        };

        let fm = FittedModule {
            name: mod_name,
            charge,
            online,
            overheated: false,
            inactive_online: false,
            slot_kind: slot_kind.to_string(),
        };

        match slot_kind {
            "Low" => fit.low_slots.push(fm),
            "Med" => fit.med_slots.push(fm),
            "High" => fit.high_slots.push(fm),
            "Subsystem" => fit.sub_slots.push(fm),
            _ => fit.rig_slots.push(fm),
        }
    }

    fit
}

/// Export a `ShipFit` to canonical EFT format with `[Empty ... slot]` placeholders
/// for empty racks so positional EFT blocks stay aligned in external tools.
pub fn export_eft(fit: &ShipFit) -> String {
    let mut out = format!("[{}, {}]\n\n", fit.hull, fit.fit_name);
    let push_slot = |out: &mut String, mods: &[FittedModule], empty_label: &str| {
        if mods.is_empty() {
            out.push_str(empty_label);
            out.push('\n');
        } else {
            for m in mods {
                out.push_str(&m.name);
                if let Some(ref c) = m.charge {
                    out.push_str(", ");
                    out.push_str(c);
                }
                if !m.online {
                    out.push_str(" /OFFLINE");
                }
                out.push('\n');
            }
        }
        out.push('\n');
    };
    push_slot(&mut out, &fit.low_slots, "[Empty Low slot]");
    push_slot(&mut out, &fit.med_slots, "[Empty Med slot]");
    push_slot(&mut out, &fit.high_slots, "[Empty High slot]");
    push_slot(&mut out, &fit.rig_slots, "[Empty Rig slot]");
    if !fit.sub_slots.is_empty() {
        push_slot(&mut out, &fit.sub_slots, "");
    }
    if !fit.drones.is_empty() {
        for d in &fit.drones {
            out.push_str(&format!("{} x{}\n", d.name, d.qty));
        }
        out.push('\n');
    }
    if !fit.cargo.is_empty() {
        for (c, q) in &fit.cargo {
            out.push_str(&format!("{} x{}\n", c, q));
        }
    }
    out.trim_end().to_string()
}

fn is_small_hull_for_weather(hull: &str) -> bool {
    if let Some((_, info)) = ships_data().lookup_ship(hull) {
        let cls = info.ship_class.to_ascii_lowercase();
        if cls.contains("frigate")
            || cls.contains("destroyer")
            || cls.contains("interceptor")
            || cls.contains("interdictor")
            || cls.contains("covert ops")
            || cls.contains("electronic attack")
            || cls.contains("stealth bomber")
            || cls.contains("corvette")
        {
            return true;
        }
        return false;
    }
    let sde = dogma_sde();
    sde.resolve_type(hull, Some(CAT_SHIP))
        .is_some_and(|st| sde.attr_value(st, ATTR_SIG_RADIUS) < 100.0)
}

pub fn calculate_fit_stats(fit: &ShipFit) -> FitStats {
    let slot_total = fit.low_slots.len()
        + fit.med_slots.len()
        + fit.high_slots.len()
        + fit.rig_slots.len()
        + fit.sub_slots.len();
    let mut mods_in: Vec<EngineModuleInput> = Vec::with_capacity(slot_total);
    for fm in fit
        .low_slots
        .iter()
        .chain(fit.med_slots.iter())
        .chain(fit.high_slots.iter())
        .chain(fit.rig_slots.iter())
        .chain(fit.sub_slots.iter())
    {
        let state = if !fm.online {
            Some(ModState::Offline)
        } else if fm.overheated {
            Some(ModState::Overheated)
        } else if fm.inactive_online {
            Some(ModState::Online)
        } else {
            None // Auto: active for active modules, online/passive for passive/rig/sub
        };
        mods_in.push(EngineModuleInput {
            name: fm.name.clone(),
            charge: fm.charge.clone(),
            state,
        });
    }

    let drones_in: Vec<EngineDroneInput> = fit
        .drones
        .iter()
        .map(|d| EngineDroneInput {
            name: d.name.clone(),
            qty: d.qty,
            active: None,
        })
        .collect();

    // Expand implant sets + custom implants + boosters into real SDE `CAT_IMPLANT` names
    let mut implants = expand_implant_set(&fit.implant_set);
    implants.extend(fit.custom_implants.iter().cloned());
    let boosters = expand_booster(&fit.booster);

    // Fetch Wormhole weather once so capacitor simulation runs in a single pass
    let wh_weather = if fit.weather_effect != "None" {
        crate::subsystems::wormhole::WormholeChain::weather_effects(
            &fit.weather_effect,
            &fit.weather_class,
        )
    } else {
        None
    };

    let mut cap_scale = WeatherCapScale::default();
    if let Some((_, mods)) = wh_weather {
        if let Some(&v) = mods.get("cap_capacity")
            && v.is_finite()
        {
            cap_scale.cap_capacity_mult = (1.0 + v).max(0.1);
        }
        if let Some(&v) = mods.get("cap_recharge")
            && v.is_finite()
        {
            cap_scale.cap_recharge_mult = (1.0 - v).max(0.2);
        }
    }

    let res = evaluate_dogma_fit_with_weather(
        &fit.hull,
        &FitBuildInputs {
            modules: &mods_in,
            drones: &drones_in,
            implants: &implants,
            boosters: &boosters,
            skill_level: fit.skill_level,
            skill_overrides: &fit.skill_overrides,
        },
        &cap_scale,
    );

    let mut shield_hp = res.shield_hp;
    let mut armor_hp = res.armor_hp;
    let hull_hp = res.hull_hp;
    let mut shield_resists = res.shield_resists;
    let mut armor_resists = res.armor_resists;
    let mut max_velocity = res.max_velocity;
    let mut cold_velocity = res.cold_velocity;
    let mut align_time_s = res.align_time_s;
    let mut sig_radius = res.sig_radius;
    let mut lock_range_km = res.lock_range_km;
    let mut passive_shield_hps = res.passive_shield_hps;
    let mut active_shield_hps = res.active_shield_hps;
    let mut active_armor_hps = res.active_armor_hps;
    let mut turret_dps = res.turret_dps;
    let mut missile_dps = res.missile_dps;
    let mut drone_dps = res.drone_dps;
    let mut turret_volley = res.turret_volley;
    let mut missile_volley = res.missile_volley;
    let mut drone_volley = res.drone_volley;
    let mut alpha_volley = res.alpha_volley;
    let mut hp_or_res_scaled = false;

    // J-Space Wormhole Weather effects (all 6 phenomena across C1–C6)
    if let Some((_, mods)) = wh_weather {
        // 1. Hull/Layer HP & Resists (Wolf-Rayet, Pulsar)
        if let Some(&v) = mods.get("armor_hp")
            && v.is_finite()
        {
            armor_hp *= (1.0 + v).max(0.1);
            hp_or_res_scaled = true;
        }
        if let Some(&v) = mods.get("shield_hp")
            && v.is_finite()
        {
            let f = (1.0 + v).max(0.1);
            shield_hp *= f;
            passive_shield_hps *= f;
            hp_or_res_scaled = true;
        }
        if let Some(&v) = mods.get("shield_resist") {
            scale_resist_profile(&mut shield_resists, v);
            hp_or_res_scaled = true;
        }
        if let Some(&v) = mods.get("armor_resist") {
            scale_resist_profile(&mut armor_resists, v);
            hp_or_res_scaled = true;
        }
        // 3. Repairs (Cataclysmic Variable)
        if let Some(&v) = mods.get("local_repair")
            && v.is_finite()
        {
            let f = (1.0 + v).max(0.1);
            active_shield_hps *= f;
            active_armor_hps *= f;
        }
        // 4. Offense (Magnetar, Wolf-Rayet, Red Giant)
        let mut offense_scaled = false;
        if let Some(&v) = mods.get("damage")
            && v.is_finite()
        {
            let f = (1.0 + v).max(0.1);
            turret_dps *= f;
            missile_dps *= f;
            drone_dps *= f;
            turret_volley *= f;
            missile_volley *= f;
            drone_volley *= f;
            offense_scaled = true;
        }
        if let Some(&v) = mods
            .get("small_weapon_dmg")
            .or_else(|| mods.get("small_energy_dmg"))
            && v.is_finite()
            && is_small_hull_for_weather(&fit.hull)
        {
            let f = (1.0 + v).max(0.1);
            turret_dps *= f;
            turret_volley *= f;
            offense_scaled = true;
        }
        if let Some(&v) = mods.get("overheat_bonus")
            && v.is_finite()
            && fit.high_slots.iter().any(|m| m.overheated)
        {
            let f = (1.0 + v * 0.15).max(0.1);
            turret_dps *= f;
            missile_dps *= f;
            turret_volley *= f;
            missile_volley *= f;
            offense_scaled = true;
        }
        if offense_scaled {
            alpha_volley = turret_volley + missile_volley + drone_volley;
        }
        // 5. Mobility & Targeting (Black Hole, Wolf-Rayet, Pulsar)
        if let Some(&v) = mods.get("velocity")
            && v.is_finite()
        {
            let f = (1.0 + v).max(0.1);
            max_velocity *= f;
            cold_velocity *= f;
        }
        if let Some(&v) = mods.get("inertia")
            && v.is_finite()
        {
            align_time_s *= (1.0 + v).max(0.1);
        }
        if let Some(&v) = mods.get("sig_radius")
            && v.is_finite()
        {
            sig_radius *= (1.0 + v).max(0.1);
        }
        if let Some(&v) = mods.get("lock_range")
            && v.is_finite()
        {
            lock_range_km *= (1.0 + v).max(0.1);
        }
    }

    let shield_ehp = if hp_or_res_scaled {
        calculate_layer_ehp(shield_hp, &shield_resists)
    } else {
        res.shield_ehp
    };
    let armor_ehp = if hp_or_res_scaled {
        calculate_layer_ehp(armor_hp, &armor_resists)
    } else {
        res.armor_ehp
    };
    let hull_ehp = res.hull_ehp;
    let total_ehp = shield_ehp + armor_ehp + hull_ehp;

    let lowest_ehp = if hp_or_res_scaled {
        let ehp_dt = |rs: f64, ra: f64, rh: f64| {
            shield_hp / (1.0 - rs).max(0.0001)
                + armor_hp / (1.0 - ra).max(0.0001)
                + hull_hp / (1.0 - rh).max(0.0001)
        };
        ehp_dt(shield_resists.em, armor_resists.em, res.hull_resists.em)
            .min(ehp_dt(
                shield_resists.thermal,
                armor_resists.thermal,
                res.hull_resists.thermal,
            ))
            .min(ehp_dt(
                shield_resists.kinetic,
                armor_resists.kinetic,
                res.hull_resists.kinetic,
            ))
            .min(ehp_dt(
                shield_resists.explosive,
                armor_resists.explosive,
                res.hull_resists.explosive,
            ))
    } else {
        res.lowest_ehp
    };

    let shield_mult = avg_resist_multiplier(&shield_resists);
    let armor_mult = avg_resist_multiplier(&armor_resists);
    let passive_shield_ehps = passive_shield_hps * shield_mult;
    let active_shield_ehps = active_shield_hps * shield_mult;
    let active_armor_ehps = active_armor_hps * armor_mult;
    let active_rep_hps = active_shield_hps + active_armor_hps;

    let weapon_dps = turret_dps + missile_dps;
    let total_dps = weapon_dps + drone_dps;
    let total_tank_ehps = passive_shield_ehps + active_shield_ehps + active_armor_ehps;

    let mut warnings = res.warnings;
    if res.hull_found {
        if fit.low_slots.len() > res.low_slots_max {
            warnings.push(format!(
                "Low slots exceeded: {} / {}",
                fit.low_slots.len(),
                res.low_slots_max
            ));
        }
        if fit.med_slots.len() > res.med_slots_max {
            warnings.push(format!(
                "Med slots exceeded: {} / {}",
                fit.med_slots.len(),
                res.med_slots_max
            ));
        }
        if fit.high_slots.len() > res.high_slots_max {
            warnings.push(format!(
                "High slots exceeded: {} / {}",
                fit.high_slots.len(),
                res.high_slots_max
            ));
        }
        if fit.rig_slots.len() > res.rig_slots_max {
            warnings.push(format!(
                "Rig slots exceeded: {} / {}",
                fit.rig_slots.len(),
                res.rig_slots_max
            ));
        }
        if fit.sub_slots.len() > res.sub_slots_max {
            warnings.push(format!(
                "Subsystem slots exceeded: {} / {}",
                fit.sub_slots.len(),
                res.sub_slots_max
            ));
        }
    }

    FitStats {
        hull_found: res.hull_found,
        high_slots_max: res.high_slots_max,
        med_slots_max: res.med_slots_max,
        low_slots_max: res.low_slots_max,
        rig_slots_max: res.rig_slots_max,
        sub_slots_max: res.sub_slots_max,
        cpu_used: res.cpu_used,
        cpu_max: res.cpu_max,
        pg_used: res.pg_used,
        pg_max: res.pg_max,
        cal_used: res.cal_used,
        cal_max: res.cal_max,
        turrets_used: res.turrets_used,
        turrets_max: res.turrets_max,
        launchers_used: res.launchers_used,
        launchers_max: res.launchers_max,
        shield_hp,
        armor_hp,
        hull_hp,
        shield_resists,
        armor_resists,
        hull_resists: res.hull_resists,
        shield_ehp,
        armor_ehp,
        hull_ehp,
        total_ehp,
        lowest_ehp,
        passive_shield_hps,
        passive_shield_ehps,
        active_shield_ehps,
        active_armor_ehps,
        total_tank_ehps,
        cap_capacity: res.cap_capacity,
        cap_recharge_s: res.cap_recharge_s,
        cap_peak_gj_s: res.cap_peak_gj_s,
        cap_drain_gj_s: res.cap_drain_gj_s,
        cap_inject_gj_s: res.cap_inject_gj_s,
        cap_stable: res.cap_stable,
        cap_stable_pct: res.cap_stable_pct,
        cap_lasts_seconds: res.cap_lasts_seconds,
        turret_dps,
        missile_dps,
        weapon_dps,
        drone_dps,
        total_dps,
        turret_volley,
        missile_volley,
        drone_volley,
        alpha_volley,
        active_rep_hps,
        active_drones_count: res.active_drones_count,
        drone_bw_used: res.drone_bw_used,
        drone_bw_max: res.drone_bw_max,
        drone_bay_used: res.drone_bay_used,
        drone_bay_max: res.drone_bay_max,
        cold_velocity,
        max_velocity,
        align_time_s,
        warp_speed: res.warp_speed,
        sig_radius,
        lock_range_km,
        scan_resolution: res.scan_resolution,
        max_locked_targets: res.max_locked_targets,
        sensor_type: res.sensor_type,
        sensor_strength: res.sensor_strength,
        modules: res.modules,
        warnings,
    }
}

/// Validates whether `mod_name` can be fitted onto `fit` given its current Dogma-evaluated
/// `stats`: exact SDE unrecognized module check, rack slot counts, Turret/Launcher hardpoints,
/// Rig size matching (`ATTR_RIG_SIZE`), and `maxGroupFitted` (`ATTR_MAX_GROUP_FITTED`).
pub fn validate_module_addition(
    fit: &ShipFit,
    stats: &FitStats,
    mod_name: &str,
) -> Result<&'static str, String> {
    let sde = dogma_sde();
    let sde_type = sde.resolve_module_or_subsystem(mod_name);

    // 0. Reject unrecognized modules cleanly using exact SDE lookups only (no substring fallback)
    let slot_kind: &'static str = if let Some(mt) = sde_type {
        sde.slot_type(mt).unwrap_or("Low")
    } else if let Some((_, m)) = modules_data().lookup_module_exact(mod_name) {
        if m.slot.eq_ignore_ascii_case("high") {
            "High"
        } else if m.slot.eq_ignore_ascii_case("med")
            || m.slot.eq_ignore_ascii_case("medium")
            || m.slot.eq_ignore_ascii_case("mid")
        {
            "Med"
        } else if m.slot.eq_ignore_ascii_case("rig") {
            "Rig"
        } else if m.slot.eq_ignore_ascii_case("subsystem") || m.slot.eq_ignore_ascii_case("sub") {
            "Subsystem"
        } else {
            "Low"
        }
    } else {
        return Err(format!("Unrecognized EVE Online module: '{}'.", mod_name));
    };

    if !stats.hull_found {
        return Ok(slot_kind);
    }

    let hull = if fit.hull.trim().is_empty() {
        "this hull"
    } else {
        fit.hull.trim()
    };

    // 1. Check rack slot limit for the target slot kind
    let (used, max, rack_label) = match slot_kind {
        "High" => (fit.high_slots.len(), stats.high_slots_max, "High"),
        "Med" => (fit.med_slots.len(), stats.med_slots_max, "Med"),
        "Low" => (fit.low_slots.len(), stats.low_slots_max, "Low"),
        "Rig" => (fit.rig_slots.len(), stats.rig_slots_max, "Rig"),
        "Subsystem" => (fit.sub_slots.len(), stats.sub_slots_max, "Subsystem"),
        _ => (fit.low_slots.len(), stats.low_slots_max, "Low"),
    };

    if max == 0 {
        return Err(format!(
            "No {} slots available on {} (0/0).",
            rack_label, hull
        ));
    }
    if used >= max {
        return Err(format!(
            "No more {} slots available on {} ({}/{} fitted).",
            rack_label, hull, used, max
        ));
    }

    if let Some(mt) = sde_type {
        // 2. Check Turret / Launcher hardpoint limits
        if sde.is_turret(mt) {
            if stats.turrets_max == 0 {
                return Err(format!(
                    "{} has no Turret hardpoints available (0/0) for {}.",
                    hull, mod_name
                ));
            }
            if stats.turrets_used >= stats.turrets_max {
                return Err(format!(
                    "No more Turret hardpoints available on {} ({}/{} fitted).",
                    hull, stats.turrets_used, stats.turrets_max
                ));
            }
        }
        if sde.is_launcher(mt) {
            if stats.launchers_max == 0 {
                return Err(format!(
                    "{} has no Launcher hardpoints available (0/0) for {}.",
                    hull, mod_name
                ));
            }
            if stats.launchers_used >= stats.launchers_max {
                return Err(format!(
                    "No more Launcher hardpoints available on {} ({}/{} fitted).",
                    hull, stats.launchers_used, stats.launchers_max
                ));
            }
        }

        // 3. Check Rig Size compatibility (`ATTR_RIG_SIZE` 1547)
        if slot_kind == "Rig"
            && let Some(mod_rig_size) = sde.type_attr_opt(mt, ATTR_RIG_SIZE)
            && let Some(ship_t) = sde.resolve_type(&fit.hull, Some(CAT_SHIP))
            && let Some(ship_rig_size) = sde.type_attr_opt(ship_t, ATTR_RIG_SIZE)
            && (mod_rig_size - ship_rig_size).abs() > 0.1
        {
            let sz_label = |v: f64| match v.round() as i32 {
                1 => "Small",
                2 => "Medium",
                3 => "Large",
                4 => "Capital",
                _ => "Unknown",
            };
            return Err(format!(
                "Rig size mismatch: {} is {} but {} requires {} rigs.",
                mod_name,
                sz_label(mod_rig_size),
                hull,
                sz_label(ship_rig_size)
            ));
        }

        // 4. Check `maxGroupFitted` limits (`ATTR_MAX_GROUP_FITTED` 1544: e.g. 1 Damage Control / Prop Mod / Cloak)
        if let Some(max_grp) = sde.type_attr_opt(mt, ATTR_MAX_GROUP_FITTED) {
            let max_allowed = max_grp.round() as usize;
            if max_allowed > 0 {
                let same_grp_count = fit
                    .low_slots
                    .iter()
                    .chain(fit.med_slots.iter())
                    .chain(fit.high_slots.iter())
                    .chain(fit.rig_slots.iter())
                    .chain(fit.sub_slots.iter())
                    .filter(|fm| {
                        sde.resolve_module_or_subsystem(&fm.name)
                            .is_some_and(|ft| ft.group_id == mt.group_id)
                    })
                    .count();
                if same_grp_count >= max_allowed {
                    return Err(format!(
                        "Module group limit reached: cannot fit more than {} module(s) of this group ({}).",
                        max_allowed, mod_name
                    ));
                }
            }
        }
    }

    Ok(slot_kind)
}
