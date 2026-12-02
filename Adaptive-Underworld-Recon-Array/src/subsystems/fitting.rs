// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Fitting Lab & Full EVE Online Dogma Calculation Engine (Official CCP SDE):
// - Backed 100% by official CCP Static Data Export (data/eve_dogma.json)
// - EFT import/export parser ([Ship, Fit Name], Low/Med/High/Rig/Sub/Drone/Cargo)
// - Full CCP Dogma modifier graph, stacking penalties, skill profiles (All V / IV / 0)
// - Event-driven closed-form capacitor simulation, DPS/Volley, Tank EHP/s, Mobility & Targeting
// - Pirate implant sets, Combat boosters, and J-Space Wormhole Weather

use crate::core::eve_data::ResistProfile;
use crate::subsystems::dogma_engine::{
    dogma_sde, evaluate_dogma_fit, EngineDroneInput, EngineModuleInput, ModState, CAT_DRONE,
    CAT_MODULE, CAT_SUBSYSTEM,
};

#[derive(Debug, Clone)]
pub struct FittedModule {
    pub name: String,
    pub charge: Option<String>,
    pub online: bool,
    pub overheated: bool,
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
    pub implant_set: String,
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
            implant_set: "None".to_string(),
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
    if hp <= 0.0 {
        return 0.0;
    }
    let avg_res = ((1.0 - r.em) + (1.0 - r.thermal) + (1.0 - r.kinetic) + (1.0 - r.explosive)) / 4.0;
    if avg_res <= 0.0001 {
        hp * 10000.0
    } else {
        hp / avg_res
    }
}

/// Maximum EFT import payload size (1 MiB) to prevent UI stalls on huge pastes.
pub const MAX_EFT_BYTES: usize = 1_048_576;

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

    for raw_line in bounded.lines() {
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

        let online = !line.to_uppercase().contains("/OFFLINE");
        let cleaned_line = line
            .replace("/OFFLINE", "")
            .replace("/offline", "")
            .trim()
            .to_string();

        // Check for "Item xN" (drones or cargo) using real CCP SDE category
        if let Some((item_part, qty_part)) = cleaned_line.rsplit_once(" x") {
            if let Ok(qty) = qty_part.trim().parse::<usize>() {
                let item_name = item_part.trim().to_string();
                let is_drone = sde.resolve_type(&item_name, Some(CAT_DRONE)).is_some();
                if is_drone {
                    fit.drones.push(DroneStack { name: item_name, qty });
                } else {
                    fit.cargo.push((item_name, qty));
                }
                continue;
            }
        }

        let (mod_name, charge) = if let Some((m, c)) = cleaned_line.split_once(',') {
            (m.trim().to_string(), Some(c.trim().to_string()))
        } else {
            (cleaned_line, None)
        };

        // Determine slot from exact CCP SDE Dogma effects first, fallback to EFT block order
        let slot_kind = if let Some(mt) = sde
            .resolve_type(&mod_name, Some(CAT_MODULE))
            .or_else(|| sde.resolve_type(&mod_name, Some(CAT_SUBSYSTEM)))
        {
            sde.slot_type(mt).unwrap_or("Low")
        } else {
            match section_idx {
                0 => "Low",
                1 => "Med",
                2 => "High",
                3 => "Rig",
                4 => "Subsystem",
                _ => "Rig",
            }
        };

        let fm = FittedModule {
            name: mod_name,
            charge,
            online,
            overheated: false,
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

pub fn export_eft(fit: &ShipFit) -> String {
    let mut out = format!("[{}, {}]\n\n", fit.hull, fit.fit_name);
    let push_slot = |out: &mut String, mods: &[FittedModule]| {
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
        out.push('\n');
    };
    push_slot(&mut out, &fit.low_slots);
    push_slot(&mut out, &fit.med_slots);
    push_slot(&mut out, &fit.high_slots);
    push_slot(&mut out, &fit.rig_slots);
    if !fit.sub_slots.is_empty() {
        push_slot(&mut out, &fit.sub_slots);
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

pub fn calculate_fit_stats(fit: &ShipFit) -> FitStats {
    let mut mods_in: Vec<EngineModuleInput> = Vec::new();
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
        } else {
            None // Auto: active for active modules, online/passive for passive/online/rig/sub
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
        })
        .collect();

    let res = evaluate_dogma_fit(&fit.hull, &mods_in, &drones_in, fit.skill_level);

    let mut shield_hp = res.shield_hp;
    let mut armor_hp = res.armor_hp;
    let hull_hp = res.hull_hp;
    let mut max_velocity = res.max_velocity;
    let mut cold_velocity = res.cold_velocity;
    let mut align_time_s = res.align_time_s;
    let mut active_shield_ehps = res.active_shield_ehps;
    let mut active_armor_ehps = res.active_armor_ehps;
    let mut active_rep_hps = res.active_shield_hps + res.active_armor_hps;
    let mut turret_dps = res.turret_dps;
    let mut missile_dps = res.missile_dps;
    let mut cap_recharge_s = res.cap_recharge_s;
    let mut hp_scaled = false;

    // Pirate Implant sets (canonical 1-6 High-Grade set multipliers)
    match fit.implant_set.as_str() {
        "High-grade Amulet" => {
            armor_hp *= 1.5393;
            hp_scaled = true;
        }
        "High-grade Nirvana" => {
            shield_hp *= 1.5393;
            hp_scaled = true;
        }
        "High-grade Crystal" => {
            active_shield_ehps *= 1.5363;
            active_rep_hps *= 1.5363;
        }
        "High-grade Asklepian" => {
            active_armor_ehps *= 1.5363;
            active_rep_hps *= 1.5363;
        }
        "High-grade Snake" => {
            max_velocity *= 1.2473;
            cold_velocity *= 1.2473;
        }
        "High-grade Nomad" => {
            align_time_s *= 0.779;
        }
        _ => {}
    }

    // Combat Boosters
    match fit.booster.as_str() {
        "Blue Pill (Improved)" => {
            active_shield_ehps *= 1.25;
            active_rep_hps *= 1.25;
        }
        "Exile (Improved)" => {
            active_armor_ehps *= 1.25;
            active_rep_hps *= 1.25;
        }
        "Drop (Improved)" => {
            turret_dps *= 1.10;
        }
        "Quafe Zero" => {
            max_velocity *= 1.05;
            cold_velocity *= 1.05;
        }
        _ => {}
    }

    // J-Space Weather effects
    if fit.weather_effect != "None" {
        if let Some((_, mods)) = crate::subsystems::wormhole::WormholeChain::weather_effects(
            &fit.weather_effect,
            &fit.weather_class,
        ) {
            if let Some(&v) = mods.get("armor_hp") {
                armor_hp *= 1.0 + v;
                hp_scaled = true;
            }
            if let Some(&v) = mods.get("shield_hp") {
                shield_hp *= 1.0 + v;
                hp_scaled = true;
            }
            if let Some(&v) = mods.get("cap_recharge") {
                cap_recharge_s *= (1.0 - v).max(0.2);
            }
            if let Some(&v) = mods.get("damage") {
                turret_dps *= 1.0 + v;
                missile_dps *= 1.0 + v;
            }
        }
    }

    let shield_ehp = if hp_scaled {
        calculate_layer_ehp(shield_hp, &res.shield_resists)
    } else {
        res.shield_ehp
    };
    let armor_ehp = if hp_scaled {
        calculate_layer_ehp(armor_hp, &res.armor_resists)
    } else {
        res.armor_ehp
    };
    let hull_ehp = res.hull_ehp;
    let total_ehp = shield_ehp + armor_ehp + hull_ehp;

    let lowest_ehp = if hp_scaled {
        let ehp_dt = |rs: f64, ra: f64, rh: f64| {
            shield_hp / (1.0 - rs).max(0.0001)
                + armor_hp / (1.0 - ra).max(0.0001)
                + hull_hp / (1.0 - rh).max(0.0001)
        };
        ehp_dt(res.shield_resists.em, res.armor_resists.em, res.hull_resists.em)
            .min(ehp_dt(
                res.shield_resists.thermal,
                res.armor_resists.thermal,
                res.hull_resists.thermal,
            ))
            .min(ehp_dt(
                res.shield_resists.kinetic,
                res.armor_resists.kinetic,
                res.hull_resists.kinetic,
            ))
            .min(ehp_dt(
                res.shield_resists.explosive,
                res.armor_resists.explosive,
                res.hull_resists.explosive,
            ))
    } else {
        res.lowest_ehp
    };

    let weapon_dps = turret_dps + missile_dps;
    let total_dps = weapon_dps + res.drone_dps;
    let total_tank_ehps = res.passive_shield_ehps + active_shield_ehps + active_armor_ehps;

    let mut warnings = res.warnings;
    if res.hull_found {
        if fit.low_slots.len() > res.low_slots_max {
            warnings.push(format!("Low slots exceeded: {} / {}", fit.low_slots.len(), res.low_slots_max));
        }
        if fit.med_slots.len() > res.med_slots_max {
            warnings.push(format!("Med slots exceeded: {} / {}", fit.med_slots.len(), res.med_slots_max));
        }
        if fit.high_slots.len() > res.high_slots_max {
            warnings.push(format!("High slots exceeded: {} / {}", fit.high_slots.len(), res.high_slots_max));
        }
        if fit.rig_slots.len() > res.rig_slots_max {
            warnings.push(format!("Rig slots exceeded: {} / {}", fit.rig_slots.len(), res.rig_slots_max));
        }
        if fit.sub_slots.len() > res.sub_slots_max {
            warnings.push(format!("Subsystem slots exceeded: {} / {}", fit.sub_slots.len(), res.sub_slots_max));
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
        shield_resists: res.shield_resists,
        armor_resists: res.armor_resists,
        hull_resists: res.hull_resists,
        shield_ehp,
        armor_ehp,
        hull_ehp,
        total_ehp,
        lowest_ehp,
        passive_shield_ehps: res.passive_shield_ehps,
        active_shield_ehps,
        active_armor_ehps,
        total_tank_ehps,
        cap_capacity: res.cap_capacity,
        cap_recharge_s,
        cap_peak_gj_s: if cap_recharge_s > 0.0 {
            2.5 * res.cap_capacity / cap_recharge_s
        } else {
            res.cap_peak_gj_s
        },
        cap_drain_gj_s: res.cap_drain_gj_s,
        cap_inject_gj_s: res.cap_inject_gj_s,
        cap_stable: res.cap_stable,
        cap_stable_pct: res.cap_stable_pct,
        cap_lasts_seconds: res.cap_lasts_seconds,
        turret_dps,
        missile_dps,
        weapon_dps,
        drone_dps: res.drone_dps,
        total_dps,
        alpha_volley: res.alpha_volley,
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
        sig_radius: res.sig_radius,
        lock_range_km: res.lock_range_km,
        scan_resolution: res.scan_resolution,
        max_locked_targets: res.max_locked_targets,
        sensor_type: res.sensor_type,
        sensor_strength: res.sensor_strength,
        warnings,
    }
}

/// Validates whether `mod_name` can be fitted onto `fit` given its current Dogma-evaluated
/// `stats` (slot counts and Turret/Launcher hardpoints).
///
/// Returns `Ok(slot_kind)` ("High", "Med", "Low", "Rig", or "Subsystem") if allowed,
/// or `Err(alert_message)` explaining which hull slot or hardpoint limit has been reached.
pub fn validate_module_addition(
    fit: &ShipFit,
    stats: &FitStats,
    mod_name: &str,
) -> Result<&'static str, String> {
    let sde = dogma_sde();
    let sde_type = sde
        .resolve_type(mod_name, Some(CAT_MODULE))
        .or_else(|| sde.resolve_type(mod_name, Some(CAT_SUBSYSTEM)));

    let slot_kind: &'static str = if let Some(mt) = sde_type {
        sde.slot_type(mt).unwrap_or("Low")
    } else {
        crate::core::eve_data::eve_data()
            .lookup_module(mod_name)
            .map(|(_, m)| match m.slot.to_lowercase().as_str() {
                "high" => "High",
                "med" | "medium" | "mid" => "Med",
                "low" => "Low",
                "rig" => "Rig",
                "subsystem" | "sub" => "Subsystem",
                _ => "Low",
            })
            .unwrap_or("Low")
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

    // 2. Check Turret / Launcher hardpoint limits
    if let Some(mt) = sde_type {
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
    }

    Ok(slot_kind)
}
