// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Fitting Lab & EVE Online Dogma Mathematical Engine:
// - EFT import/export parser ([Ship, Fit Name], Low/Med/High/Rig/Drone/Cargo)
// - Stacking penalty formula S(n) = exp(-(n-1)^2 / 7.1289)
// - Shield/Armor/Hull HP, resistances & omni EHP
// - Capacitor peak recharge, drain, stability % and cap-empty duration
// - CPU / Powergrid / Calibration & hardpoint / single-module constraint checks
// - Sub-warp mobility (align time, max velocity, sig radius)
// - Turret/Missile/Drone DPS & volley, Pirate implants, Combat boosters, J-Space weather

use crate::core::eve_data::{eve_data, ExactShipProfile, ResistProfile};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct FittedModule {
    pub name: String,
    pub charge: Option<String>,
    pub online: bool,
    pub slot_kind: String, // "Low", "Med", "High", "Rig"
}

#[derive(Debug, Clone)]
pub struct DroneStack {
    pub name: String,
    pub qty: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ShipFit {
    pub hull: String,
    pub fit_name: String,
    pub low_slots: Vec<FittedModule>,
    pub med_slots: Vec<FittedModule>,
    pub high_slots: Vec<FittedModule>,
    pub rig_slots: Vec<FittedModule>,
    pub drones: Vec<DroneStack>,
    pub cargo: Vec<(String, usize)>,
    pub implant_set: String,
    pub booster: String,
    pub weather_effect: String,
    pub weather_class: String,
}

#[derive(Debug, Clone, Default)]
pub struct FitStats {
    pub hull_found: bool,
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
    pub cap_capacity: f64,
    pub cap_recharge_s: f64,
    pub cap_peak_gj_s: f64,
    pub cap_drain_gj_s: f64,
    pub cap_stable: bool,
    pub cap_stable_pct: f64,
    pub cap_lasts_seconds: Option<f64>,
    pub weapon_dps: f64,
    pub drone_dps: f64,
    pub total_dps: f64,
    pub alpha_volley: f64,
    pub active_rep_hps: f64,
    pub max_velocity: f64,
    pub align_time_s: f64,
    pub sig_radius: f64,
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
    if avg_res <= 0.001 {
        hp * 1000.0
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
    let data = eve_data();
    let mut fit = ShipFit {
        implant_set: "None".to_string(),
        booster: "None".to_string(),
        weather_effect: "None".to_string(),
        weather_class: "C3".to_string(),
        ..Default::default()
    };

    let mut section_idx = 0usize; // 0=low, 1=med, 2=high, 3=rig, 4+=drones/cargo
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

        // Check for "Item xN" (drones or cargo)
        if let Some((item_part, qty_part)) = cleaned_line.rsplit_once(" x") {
            if let Ok(qty) = qty_part.trim().parse::<usize>() {
                let item_name = item_part.trim().to_string();
                if item_name.to_lowercase().contains("hobgoblin")
                    || item_name.to_lowercase().contains("hammerhead")
                    || item_name.to_lowercase().contains("ogre")
                    || item_name.to_lowercase().contains("warrior")
                    || item_name.to_lowercase().contains("valkyrie")
                    || item_name.to_lowercase().contains("hornet")
                    || item_name.to_lowercase().contains("vespa")
                    || item_name.to_lowercase().contains("wasp")
                    || item_name.to_lowercase().contains("acolyte")
                    || item_name.to_lowercase().contains("infiltrator")
                    || item_name.to_lowercase().contains("praetor")
                    || item_name.to_lowercase().contains("gecko")
                    || item_name.to_lowercase().contains("warden")
                    || item_name.to_lowercase().contains("bouncer")
                    || item_name.to_lowercase().contains("curator")
                    || item_name.to_lowercase().contains("garde")
                    || section_idx == 4
                {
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

        // Determine slot from canonical_modules first, else section order
        let slot_kind = if let Some((_, info)) = data.lookup_module(&mod_name) {
            match info.slot.to_lowercase().as_str() {
                "low" => "Low",
                "med" | "medium" | "mid" => "Med",
                "high" => "High",
                "rig" => "Rig",
                _ => match section_idx {
                    0 => "Low",
                    1 => "Med",
                    2 => "High",
                    _ => "Rig",
                },
            }
        } else {
            match section_idx {
                0 => "Low",
                1 => "Med",
                2 => "High",
                _ => "Rig",
            }
        };

        let fm = FittedModule {
            name: mod_name,
            charge,
            online,
            slot_kind: slot_kind.to_string(),
        };

        match slot_kind {
            "Low" => fit.low_slots.push(fm),
            "Med" => fit.med_slots.push(fm),
            "High" => fit.high_slots.push(fm),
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

fn drone_dps_estimate(name: &str) -> f64 {
    let low = name.to_lowercase();
    let t2_mult = if low.contains(" ii") { 1.2 } else { 1.0 };
    if low.contains("gecko") {
        118.0
    } else if low.contains("ogre") || low.contains("wasp") || low.contains("praetor") || low.contains("berserker") {
        68.0 * t2_mult
    } else if low.contains("warden") || low.contains("bouncer") || low.contains("curator") || low.contains("garde") {
        56.0 * t2_mult
    } else if low.contains("hammerhead") || low.contains("vespa") || low.contains("infiltrator") || low.contains("valkyrie") {
        38.0 * t2_mult
    } else {
        22.0 * t2_mult
    }
}

pub fn calculate_fit_stats(fit: &ShipFit) -> FitStats {
    let data = eve_data();
    let mut stats = FitStats::default();

    let base: ExactShipProfile = if let Some((_, prof)) = data.lookup_ship_profile(&fit.hull) {
        stats.hull_found = true;
        prof.clone()
    } else {
        stats.hull_found = false;
        ExactShipProfile {
            cpu: 350.0,
            powergrid: 900.0,
            capacitor: 1800.0,
            cap_recharge: 420.0,
            shield_hp: 2500.0,
            armor_hp: 2500.0,
            hull_hp: 2000.0,
            shield_resists: ResistProfile { em: 0.0, thermal: 0.2, kinetic: 0.4, explosive: 0.5 },
            armor_resists: ResistProfile { em: 0.5, thermal: 0.35, kinetic: 0.25, explosive: 0.1 },
            hull_resists: ResistProfile { em: 0.33, thermal: 0.33, kinetic: 0.33, explosive: 0.33 },
            max_velocity: 260.0,
            mass: 11_000_000.0,
            inertia: 0.5,
            sig_radius: 135.0,
            high_slots: 6,
            med_slots: 4,
            low_slots: 4,
            rig_slots: 3,
            calibration: 400.0,
            turret_hardpoints: 4,
            launcher_hardpoints: 4,
            drone_bandwidth: 50.0,
            drone_bay: 50.0,
        }
    };

    // Assume All-V baseline pilot skill multipliers (+25% CPU/PG/Cap, +25% Shield/Armor/Hull HP)
    stats.cpu_max = base.cpu * 1.25;
    stats.pg_max = base.powergrid * 1.25;
    stats.cal_max = if base.calibration > 0.0 { base.calibration } else { 400.0 };
    stats.turrets_max = base.turret_hardpoints;
    stats.launchers_max = base.launcher_hardpoints;

    let mut shield_hp = base.shield_hp * 1.25;
    let mut armor_hp = base.armor_hp * 1.25;
    let mut hull_hp = base.hull_hp * 1.25;
    let mut cap_capacity = base.capacitor * 1.25;
    let mut cap_recharge = (base.cap_recharge * 0.75).max(10.0);
    let mut max_velocity = base.max_velocity * 1.25;
    let mut mass = base.mass.max(100_000.0);
    let mut inertia = (base.inertia * 0.75).max(0.05);
    let mut sig_radius = base.sig_radius.max(25.0);

    // Collect resistance bonuses per layer: (em, th, kin, exp, penalized)
    let mut shield_res_mods: Vec<(f64, f64, f64, f64, bool)> = Vec::new();
    let mut armor_res_mods: Vec<(f64, f64, f64, f64, bool)> = Vec::new();
    let mut hull_res_mods: Vec<(f64, f64, f64, f64, bool)> = Vec::new();
    let mut dmg_mods: Vec<f64> = Vec::new();

    let mut dcu_count = 0usize;
    let mut prop_count = 0usize;

    let all_mods = fit
        .low_slots
        .iter()
        .chain(fit.med_slots.iter())
        .chain(fit.high_slots.iter())
        .chain(fit.rig_slots.iter());

    for fm in all_mods {
        if !fm.online {
            continue;
        }
        let low_name = fm.name.to_lowercase();
        if low_name.contains("damage control") {
            dcu_count += 1;
            shield_res_mods.push((0.125, 0.125, 0.125, 0.125, false));
            armor_res_mods.push((0.15, 0.15, 0.15, 0.15, false));
            hull_res_mods.push((0.60, 0.60, 0.60, 0.60, false));
        }
        if low_name.contains("microwarpdrive") {
            prop_count += 1;
            max_velocity *= 5.0;
            sig_radius *= 5.0;
            cap_capacity *= 0.75;
        } else if low_name.contains("afterburner") {
            prop_count += 1;
            max_velocity *= 2.35;
        }
        if low_name.contains("nanofiber") || low_name.contains("inertial stabilizer") {
            inertia *= 0.80;
        }
        if low_name.contains("gyrostabilizer")
            || low_name.contains("heat sink")
            || low_name.contains("magnetic field stabilizer")
            || low_name.contains("ballistic control")
        {
            dmg_mods.push(0.11);
        }

        if let Some((_, cm)) = data.lookup_module(&fm.name) {
            stats.cpu_used += cm.cpu;
            stats.pg_used += cm.powergrid;
            stats.cal_used += cm.calibration;
            if cm.duration > 0.0 && cm.cap_need > 0.0 {
                stats.cap_drain_gj_s += cm.cap_need / cm.duration;
            }
            if cm.dps > 0.0 {
                stats.weapon_dps += cm.dps;
                stats.alpha_volley += cm.volley.max(cm.dps * cm.duration.max(1.0));
            }
            if cm.rep_amount > 0.0 && cm.duration > 0.0 {
                stats.active_rep_hps += cm.rep_amount / cm.duration;
            }
            if cm.cpu_bonus_pct > 0.0 {
                stats.cpu_max *= 1.0 + cm.cpu_bonus_pct;
            }
            if cm.pg_bonus_pct > 0.0 {
                stats.pg_max *= 1.0 + cm.pg_bonus_pct;
            }
            if cm.shield_hp_pct > 0.0 {
                shield_hp *= 1.0 + cm.shield_hp_pct;
            }
            if cm.armor_hp_pct > 0.0 {
                armor_hp *= 1.0 + cm.armor_hp_pct;
            }
            let cat_low = cm.category.to_lowercase();
            let is_launcher = cat_low.contains("launcher")
                || cat_low.contains("missile")
                || low_name.contains("breacher pod launcher");
            let is_turret_excluded = low_name.contains("tuning system") || low_name.contains("radiation sink");
            let is_turret = !is_turret_excluded
                && !is_launcher
                && (cat_low.contains("turret")
                    || cat_low.contains("laser")
                    || cat_low.contains("blaster")
                    || cat_low.contains("railgun")
                    || cat_low.contains("projectile")
                    || cat_low.contains("vorton"));
            if is_turret {
                stats.turrets_used += 1;
            } else if is_launcher {
                stats.launchers_used += 1;
            }

            if cm.hp_bonus > 0.0 {
                if cat_low.contains("shield") {
                    shield_hp += cm.hp_bonus;
                } else if cat_low.contains("armor") {
                    armor_hp += cm.hp_bonus;
                    mass += 500_000.0;
                } else if cat_low.contains("hull") || cat_low.contains("bulkhead") {
                    hull_hp += cm.hp_bonus;
                }
            }
            if cm.hp_mult > 1.0 {
                if cat_low.contains("shield") {
                    shield_hp *= cm.hp_mult;
                } else if cat_low.contains("armor") {
                    armor_hp *= cm.hp_mult;
                }
            }
            if !cm.resist_bonus.is_empty() {
                let extract_layer = |map: &serde_json::Map<String, serde_json::Value>| {
                    let em = map.get("em").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let th = map.get("thermal").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let ki = map.get("kinetic").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let ex = map.get("explosive").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    (em, th, ki, ex)
                };
                if let Some(serde_json::Value::Object(m)) = cm.resist_bonus.get("shield") {
                    let (em, th, ki, ex) = extract_layer(m);
                    shield_res_mods.push((em, th, ki, ex, !low_name.contains("damage control")));
                }
                if let Some(serde_json::Value::Object(m)) = cm.resist_bonus.get("armor") {
                    let (em, th, ki, ex) = extract_layer(m);
                    armor_res_mods.push((em, th, ki, ex, !low_name.contains("damage control")));
                }
                if let Some(serde_json::Value::Object(m)) = cm.resist_bonus.get("hull") {
                    let (em, th, ki, ex) = extract_layer(m);
                    hull_res_mods.push((em, th, ki, ex, !low_name.contains("damage control")));
                }
                // Flat resist map fallback (e.g. {"em": 0.2, ...})
                if cm.resist_bonus.values().any(|v| v.is_number()) {
                    let em = cm.resist_bonus.get("em").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let th = cm.resist_bonus.get("thermal").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let ki = cm.resist_bonus.get("kinetic").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let ex = cm.resist_bonus.get("explosive").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    if cat_low.contains("shield") {
                        shield_res_mods.push((em, th, ki, ex, true));
                    } else if cat_low.contains("armor") {
                        armor_res_mods.push((em, th, ki, ex, true));
                    }
                }
            }
        }
    }

    // Apply damage mod stacking penalties
    dmg_mods.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let mut dmg_mult = 1.0;
    for (idx, b) in dmg_mods.iter().enumerate() {
        dmg_mult *= 1.0 + b * stacking_penalty_factor(idx + 1);
    }
    stats.weapon_dps *= dmg_mult;
    stats.alpha_volley *= dmg_mult;

    // Pirate Implant sets
    match fit.implant_set.as_str() {
        "High-grade Amulet" => armor_hp *= 1.54,
        "High-grade Nirvana" => shield_hp *= 1.54,
        "High-grade Crystal" => stats.active_rep_hps *= 1.54,
        "High-grade Asklepian" => stats.active_rep_hps *= 1.54,
        "High-grade Snake" => max_velocity *= 1.25,
        "High-grade Nomad" => inertia *= 0.78,
        _ => {}
    }

    // Combat Boosters
    match fit.booster.as_str() {
        "Blue Pill (Improved)" => stats.active_rep_hps *= 1.25,
        "Exile (Improved)" => stats.active_rep_hps *= 1.25,
        "Drop (Improved)" => stats.weapon_dps *= 1.10,
        "Quafe Zero" => max_velocity *= 1.05,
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
            }
            if let Some(&v) = mods.get("shield_hp") {
                shield_hp *= 1.0 + v;
            }
            if let Some(&v) = mods.get("cap_recharge") {
                cap_recharge *= (1.0 - v).max(0.2);
            }
            if let Some(&v) = mods.get("damage") {
                stats.weapon_dps *= 1.0 + v;
            }
        }
    }

    // Drone DPS
    for d in &fit.drones {
        stats.drone_dps += drone_dps_estimate(&d.name) * d.qty as f64;
    }
    stats.total_dps = stats.weapon_dps + stats.drone_dps;

    // Resistances with stacking penalties
    let apply_resists = |base_r: &ResistProfile, mods: &[(f64, f64, f64, f64, bool)]| -> ResistProfile {
        let calc_one = |b: f64, idx_field: usize| -> f64 {
            let mut mult = 1.0;
            let mut pen: Vec<f64> = Vec::new();
            for m in mods {
                let val = match idx_field {
                    0 => m.0,
                    1 => m.1,
                    2 => m.2,
                    _ => m.3,
                };
                if val <= 0.0 {
                    continue;
                }
                if m.4 {
                    pen.push(val);
                } else {
                    mult *= 1.0 - val;
                }
            }
            pen.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
            for (i, v) in pen.iter().enumerate() {
                mult *= 1.0 - v * stacking_penalty_factor(i + 1);
            }
            (1.0 - (1.0 - b) * mult).clamp(0.0, 0.999)
        };
        ResistProfile {
            em: calc_one(base_r.em, 0),
            thermal: calc_one(base_r.thermal, 1),
            kinetic: calc_one(base_r.kinetic, 2),
            explosive: calc_one(base_r.explosive, 3),
        }
    };

    stats.shield_hp = shield_hp;
    stats.armor_hp = armor_hp;
    stats.hull_hp = hull_hp;
    stats.shield_resists = apply_resists(&base.shield_resists, &shield_res_mods);
    stats.armor_resists = apply_resists(&base.armor_resists, &armor_res_mods);
    stats.hull_resists = apply_resists(&base.hull_resists, &hull_res_mods);
    stats.shield_ehp = calculate_layer_ehp(shield_hp, &stats.shield_resists);
    stats.armor_ehp = calculate_layer_ehp(armor_hp, &stats.armor_resists);
    stats.hull_ehp = calculate_layer_ehp(hull_hp, &stats.hull_resists);
    stats.total_ehp = stats.shield_ehp + stats.armor_ehp + stats.hull_ehp;

    // Capacitor peak recharge = 2.5 * C / tau (at 25% cap)
    stats.cap_capacity = cap_capacity;
    stats.cap_recharge_s = cap_recharge;
    stats.cap_peak_gj_s = 2.5 * cap_capacity / cap_recharge;
    if stats.cap_drain_gj_s <= stats.cap_peak_gj_s {
        stats.cap_stable = true;
        // Equilibrium level: solve 10 * C/tau * (sqrt(x) - x) = drain => x = ((1 + sqrt(1 - drain/peak))/2)^2
        let ratio = (stats.cap_drain_gj_s / stats.cap_peak_gj_s.max(0.001)).clamp(0.0, 1.0);
        let root = (1.0 + (1.0 - ratio).sqrt()) / 2.0;
        stats.cap_stable_pct = (root * root * 100.0).clamp(25.0, 100.0);
        stats.cap_lasts_seconds = None;
    } else {
        stats.cap_stable = false;
        stats.cap_stable_pct = 0.0;
        let net_drain = (stats.cap_drain_gj_s - stats.cap_peak_gj_s * 0.72).max(0.1);
        stats.cap_lasts_seconds = Some(cap_capacity / net_drain);
    }

    // Mobility: align_time = -ln(0.25) * inertia * mass / 500_000
    stats.max_velocity = max_velocity;
    stats.align_time_s = (-(0.25f64.ln()) * inertia * mass) / 500_000.0;
    stats.sig_radius = sig_radius;

    // Constraint warnings
    if stats.cpu_used > stats.cpu_max {
        stats.warnings.push(format!(
            "CPU Overloaded: {:.1} / {:.1} tf",
            stats.cpu_used, stats.cpu_max
        ));
    }
    if stats.pg_used > stats.pg_max {
        stats.warnings.push(format!(
            "Powergrid Overloaded: {:.1} / {:.1} MW",
            stats.pg_used, stats.pg_max
        ));
    }
    if stats.cal_used > stats.cal_max {
        stats.warnings.push(format!(
            "Calibration Overloaded: {:.0} / {:.0}",
            stats.cal_used, stats.cal_max
        ));
    }
    if stats.turrets_max > 0 && stats.turrets_used > stats.turrets_max {
        stats.warnings.push(format!(
            "Turret Hardpoints Exceeded: {} / {}",
            stats.turrets_used, stats.turrets_max
        ));
    }
    if stats.launchers_max > 0 && stats.launchers_used > stats.launchers_max {
        stats.warnings.push(format!(
            "Launcher Hardpoints Exceeded: {} / {}",
            stats.launchers_used, stats.launchers_max
        ));
    }
    if dcu_count > 1 {
        stats.warnings.push("Single-module constraint: Only 1 Damage Control allowed.".to_string());
    }
    if prop_count > 1 {
        stats.warnings.push("Single-module constraint: Only 1 Propulsion Module (MWD/AB) allowed.".to_string());
    }
    if fit.low_slots.len() > base.low_slots && base.low_slots > 0 {
        stats.warnings.push(format!("Low slots exceeded: {} / {}", fit.low_slots.len(), base.low_slots));
    }
    if fit.med_slots.len() > base.med_slots && base.med_slots > 0 {
        stats.warnings.push(format!("Med slots exceeded: {} / {}", fit.med_slots.len(), base.med_slots));
    }
    if fit.high_slots.len() > base.high_slots && base.high_slots > 0 {
        stats.warnings.push(format!("High slots exceeded: {} / {}", fit.high_slots.len(), base.high_slots));
    }

    // Keep HashMap import cleanly used via weather/resist helper
    let _ = HashMap::<String, f64>::new();

    stats
}
