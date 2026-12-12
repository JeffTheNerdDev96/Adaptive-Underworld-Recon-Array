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
    ATTR_BOOSTER_SLOT, ATTR_MAX_GROUP_FITTED, ATTR_RIG_SIZE, ATTR_SIG_RADIUS, CAT_DRONE,
    CAT_IMPLANT, CAT_SHIP, DogmaFitResult, DogmaSde, EngineDroneInput, EngineModuleInput,
    EveDogmaType, FitBuildInputs, ModState, ModuleDogmaSummary, WeatherCapScale, dogma_sde,
    evaluate_dogma_fit_with_weather,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// A single module, rig, or subsystem fitted onto a [`ShipFit`].
#[derive(Debug, Clone)]
pub struct FittedModule {
    /// Canonical EVE Online module name.
    pub name: String,
    /// Optional loaded ammunition, script, or paste name.
    pub charge: Option<String>,
    /// Whether the module is online (`false` corresponds to `/OFFLINE` in EFT).
    pub online: bool,
    /// Whether the module is running overheated.
    pub overheated: bool,
    /// When `true` and `online == true`, active modules are kept online but deactivated (`ModState::Online`).
    pub inactive_online: bool,
    /// Target rack name: `"Low"`, `"Med"`, `"High"`, `"Rig"`, or `"Subsystem"`.
    pub slot_kind: String,
}

/// A stack of identical drones carried in the ship's drone bay.
#[derive(Debug, Clone)]
pub struct DroneStack {
    /// Canonical EVE Online drone type name.
    pub name: String,
    /// Number of drones in the stack.
    pub qty: usize,
}

/// Complete EVE Online ship fitting configuration including racks, drones, cargo, skills, implants, boosters, and wormhole weather.
#[derive(Debug, Clone)]
pub struct ShipFit {
    /// Ship hull name (e.g. `"Caracal"`).
    pub hull: String,
    /// User-defined fitting title.
    pub fit_name: String,
    /// Fitted low-power modules.
    pub low_slots: Vec<FittedModule>,
    /// Fitted medium-power modules.
    pub med_slots: Vec<FittedModule>,
    /// Fitted high-power modules.
    pub high_slots: Vec<FittedModule>,
    /// Fitted rig modifications.
    pub rig_slots: Vec<FittedModule>,
    /// Fitted Tech 3 strategic cruiser subsystems.
    pub sub_slots: Vec<FittedModule>,
    /// Drone stacks in the drone bay.
    pub drones: Vec<DroneStack>,
    /// Cargo hold items as `(item_name, quantity)` pairs.
    pub cargo: Vec<(String, usize)>,
    /// Global baseline skill level (`5` = All V default, `4` = All IV, `0` = Base Hull).
    pub skill_level: u8,
    /// Per-skill level overrides keyed by skill name.
    pub skill_overrides: HashMap<String, u8>,
    /// Selected pirate implant set name (or `"None"`).
    pub implant_set: String,
    /// Additional individual implant names.
    pub custom_implants: Vec<String>,
    /// Selected combat booster preset names.
    pub boosters: Vec<String>,
    /// Active wormhole weather phenomenon name (or `"None"`).
    pub weather_effect: String,
    /// Wormhole class tier (`"C1"` through `"C6"`).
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
            boosters: Vec::new(),
            weather_effect: "None".to_string(),
            weather_class: "C3".to_string(),
        }
    }
}

/// Aggregated Dogma evaluation output for a [`ShipFit`], including post-fit wormhole weather adjustments.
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

/// Standard EVE Online stacking penalty: `S(n) = exp(-(n-1)^2 / 7.1289)` for 1-indexed `n`.
pub fn stacking_penalty_factor(rank_1_based: usize) -> f64 {
    if rank_1_based <= 1 {
        return 1.0;
    }
    let n = (rank_1_based - 1) as f64;
    (-(n * n) / 7.1289).exp()
}

/// Calculate omni-damage effective hit points (EHP) for a single defense layer.
pub fn calculate_layer_ehp(hp: f64, r: &ResistProfile) -> f64 {
    if !hp.is_finite() || hp <= 0.0 {
        return 0.0;
    }
    hp * avg_resist_multiplier(r)
}

/// Compute the omni-damage EHP multiplier (`1 / avg_damage_taken`) for a resistance profile.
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

/// Apply a wormhole weather resistance modifier delta to all four damage types in `r`.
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

/// Expand a pirate implant set name into its official CCP SDE `CAT_IMPLANT` names.
fn expand_implant_set(set_name: &str) -> Vec<String> {
    if set_name == "Genolution Core Augmentation" {
        return vec![
            "Genolution Core Augmentation CA-1".to_string(),
            "Genolution Core Augmentation CA-2".to_string(),
            "Genolution Core Augmentation CA-3".to_string(),
            "Genolution Core Augmentation CA-4".to_string(),
            "Genolution 'Auroral' AU-79".to_string(),
        ];
    }
    let Some((grade, base_set)) = set_name.split_once(' ') else {
        return Vec::new();
    };
    let grade_ok = matches!(grade, "High-grade" | "Mid-grade" | "Low-grade");
    let base_ok = matches!(
        base_set,
        "Amulet" | "Nirvana" | "Crystal" | "Asklepian" | "Snake" | "Nomad"
    );
    if !grade_ok || !base_ok {
        return Vec::new();
    }
    ["Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Omega"]
        .iter()
        .map(|slot| format!("{} {}", set_name, slot))
        .collect()
}

/// Returns every standard-slot booster from the embedded SDE, sorted by slot then name.
///
/// Includes all `CAT_IMPLANT` types whose `ATTR_BOOSTER_SLOT` value rounds to
/// `1`, `2`, `3`, or `11`, as `(slot, name)` pairs de-duplicated case-insensitively
/// by name. The list is built once and cached for the lifetime of the process.
pub fn standard_booster_options() -> &'static [(u8, String)] {
    static CACHE: OnceLock<Vec<(u8, String)>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let sde = dogma_sde();
            let mut options: Vec<(u8, String)> = Vec::new();
            for t in &sde.types {
                if t.category_id != CAT_IMPLANT {
                    continue;
                }
                let Some(value) = sde.type_attr_opt(t, ATTR_BOOSTER_SLOT) else {
                    continue;
                };
                let slot = value.round() as i32;
                if matches!(slot, 1 | 2 | 3 | 11)
                    && let Ok(slot) = u8::try_from(slot)
                {
                    options.push((slot, t.name.clone()));
                }
            }
            options.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut seen: HashSet<String> = HashSet::new();
            options.retain(|(_, name)| seen.insert(name.to_lowercase()));
            options
        })
        .as_slice()
}

/// Returns the standard booster slot (`1`, `2`, `3`, or `11`) occupied by `name`, if any.
///
/// Resolves `name` against `CAT_IMPLANT` types in the embedded SDE and reads
/// `ATTR_BOOSTER_SLOT`, rounded; returns `None` for non-boosters and non-standard slots.
pub fn booster_slot(name: &str) -> Option<u8> {
    let sde = dogma_sde();
    let t = sde.resolve_type(name, Some(CAT_IMPLANT))?;
    let slot = sde.type_attr_opt(t, ATTR_BOOSTER_SLOT)?.round() as i32;
    match slot {
        1 | 2 | 3 | 11 => u8::try_from(slot).ok(),
        _ => None,
    }
}

/// Expand a booster name into the official CCP SDE `CAT_IMPLANT` name(s) to apply.
///
/// Legacy friendly UI presets (e.g. `"Blue Pill (Improved)"`) map to their SDE
/// booster names. Any other non-empty name — including exact SDE booster names
/// such as `"Standard Blue Pill Booster"` — passes through unchanged. The empty
/// string and `"None"` expand to no boosters.
fn expand_booster(booster: &str) -> Vec<String> {
    match booster {
        "" | "None" => Vec::new(),
        "Blue Pill (Improved)" => vec!["Improved Blue Pill Booster".to_string()],
        "Exile (Improved)" => vec!["Improved Exile Booster".to_string()],
        "Drop (Improved)" => vec!["Improved Drop Booster".to_string()],
        "Quafe Zero" => vec!["Quafe Zero Classic".to_string()],
        _ => vec![booster.to_string()],
    }
}

/// Maximum EFT import payload size (1 MiB) to prevent UI stalls on huge pastes.
pub const MAX_EFT_BYTES: usize = 1_048_576;
const MAX_EFT_LINES: usize = 2_000;
const MAX_DRONE_QTY: usize = 10_000;

/// Small-hull class keywords used to determine whether small-weapon wormhole bonuses apply.
const SMALL_HULL_CLASS_KEYWORDS: &[&str] = &[
    "frigate",
    "destroyer",
    "interceptor",
    "interdictor",
    "covert ops",
    "electronic attack",
    "stealth bomber",
    "corvette",
];

/// Strip all case-insensitive `/offline` markers from an EFT line, returning the cleaned text and online status.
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

/// Truncate an EFT input string to at most [`MAX_EFT_BYTES`] along a valid UTF-8 character boundary.
fn bound_eft_input(raw_text: &str) -> &str {
    if raw_text.len() <= MAX_EFT_BYTES {
        return raw_text;
    }
    let mut end = MAX_EFT_BYTES;
    while !raw_text.is_char_boundary(end) && end > 0 {
        end -= 1;
    }
    &raw_text[..end]
}

/// Parse an EFT header line (`[Hull, Fit Name]` or `[Hull]`) into `(hull, fit_name)`.
fn parse_eft_header(line: &str) -> Option<(String, String)> {
    if !(line.starts_with('[') && line.ends_with(']') && line.len() >= 2) {
        return None;
    }
    let inner = &line[1..line.len() - 1];
    if let Some((hull, name)) = inner.split_once(',') {
        Some((hull.trim().to_string(), name.trim().to_string()))
    } else {
        Some((inner.trim().to_string(), "Unnamed Fit".to_string()))
    }
}

/// Parse an EFT quantity line of the form `"Item Name xN"` into `(item_name, quantity)`.
fn parse_quantity_line(cleaned_line: &str) -> Option<(&str, usize)> {
    let (item_part, qty_part) = cleaned_line.rsplit_once(" x")?;
    let qty = qty_part.trim().parse::<usize>().ok()?;
    Some((item_part.trim(), qty))
}

/// Split an EFT module line into `(module_name, optional_charge_name)`.
fn parse_module_and_charge(cleaned_line: &str) -> (String, Option<String>) {
    if let Some((m, c)) = cleaned_line.split_once(',') {
        (m.trim().to_string(), Some(c.trim().to_string()))
    } else {
        (cleaned_line.to_string(), None)
    }
}

/// Resolve the target slot rack for a module from the CCP SDE first, falling back to EFT block order.
/// Returns `None` for unrecognized entries beyond the subsystem section so they route to cargo.
fn resolve_eft_slot_kind(
    sde: &DogmaSde,
    mod_name: &str,
    section_idx: usize,
) -> Option<&'static str> {
    if let Some(mt) = sde.resolve_module_or_subsystem(mod_name) {
        return Some(sde.slot_type(mt).unwrap_or("Low"));
    }
    match section_idx {
        0 => Some("Low"),
        1 => Some("Med"),
        2 => Some("High"),
        3 => Some("Rig"),
        4 => Some("Subsystem"),
        _ => None,
    }
}

/// Append a [`FittedModule`] to the matching rack vector on `fit`.
fn push_fitted_module(fit: &mut ShipFit, fm: FittedModule) {
    match fm.slot_kind.as_str() {
        "Low" => fit.low_slots.push(fm),
        "Med" => fit.med_slots.push(fm),
        "High" => fit.high_slots.push(fm),
        "Subsystem" => fit.sub_slots.push(fm),
        _ => fit.rig_slots.push(fm),
    }
}

/// Parse and route a single non-header, non-empty EFT line into `fit`.
fn process_eft_entry(sde: &DogmaSde, fit: &mut ShipFit, line: &str, section_idx: usize) {
    let (cleaned_cow, online) = strip_offline_flag(line);
    let cleaned_line = cleaned_cow.as_ref();

    // Check for "Item xN" (drones or cargo) using real CCP SDE category
    if let Some((item_name, qty)) = parse_quantity_line(cleaned_line) {
        if let Some(dt) = sde.resolve_type(item_name, Some(CAT_DRONE)) {
            fit.drones.push(DroneStack {
                name: dt.name.clone(),
                qty: qty.min(MAX_DRONE_QTY),
            });
        } else {
            fit.cargo.push((item_name.to_string(), qty));
        }
        return;
    }

    // Single-quantity drone without `xN` in drone/cargo sections
    if section_idx >= 4
        && !cleaned_line.contains(',')
        && let Some(dt) = sde.resolve_type(cleaned_line, Some(CAT_DRONE))
    {
        fit.drones.push(DroneStack {
            name: dt.name.clone(),
            qty: 1,
        });
        return;
    }

    let (mod_name, charge) = parse_module_and_charge(cleaned_line);
    let Some(slot_kind) = resolve_eft_slot_kind(sde, &mod_name, section_idx) else {
        // Never fall unrecognized cargo/misc lines into rig_slots!
        fit.cargo.push((mod_name, 1));
        return;
    };

    push_fitted_module(
        fit,
        FittedModule {
            name: mod_name,
            charge,
            online,
            overheated: false,
            inactive_online: false,
            slot_kind: slot_kind.to_string(),
        },
    );
}

/// Parse an EFT-formatted fitting string into a [`ShipFit`], using the CCP SDE to classify slots, drones, and cargo.
pub fn parse_eft(raw_text: &str) -> ShipFit {
    let bounded = bound_eft_input(raw_text);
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

        if !seen_header && let Some((hull, fit_name)) = parse_eft_header(line) {
            fit.hull = hull;
            fit.fit_name = fit_name;
            seen_header = true;
            continue;
        }

        if line.starts_with("[Empty ") {
            continue;
        }

        process_eft_entry(sde, &mut fit, line, section_idx);
    }

    fit
}

/// Append a single rack block (or its `[Empty ... slot]` placeholder) to an EFT export buffer.
fn write_eft_slot_section(out: &mut String, mods: &[FittedModule], empty_label: &str) {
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
}

/// Export a [`ShipFit`] to canonical EFT format with `[Empty ... slot]` placeholders
/// for empty racks so positional EFT blocks stay aligned in external tools.
pub fn export_eft(fit: &ShipFit) -> String {
    let mut out = format!("[{}, {}]\n\n", fit.hull, fit.fit_name);
    write_eft_slot_section(&mut out, &fit.low_slots, "[Empty Low slot]");
    write_eft_slot_section(&mut out, &fit.med_slots, "[Empty Med slot]");
    write_eft_slot_section(&mut out, &fit.high_slots, "[Empty High slot]");
    write_eft_slot_section(&mut out, &fit.rig_slots, "[Empty Rig slot]");
    if !fit.sub_slots.is_empty() {
        write_eft_slot_section(&mut out, &fit.sub_slots, "");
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

/// Determine whether `hull` qualifies as a small hull for small-weapon wormhole weather bonuses.
fn is_small_hull_for_weather(hull: &str) -> bool {
    if let Some((_, info)) = ships_data().lookup_ship(hull) {
        let cls = info.ship_class.to_ascii_lowercase();
        return SMALL_HULL_CLASS_KEYWORDS.iter().any(|kw| cls.contains(kw));
    }
    let sde = dogma_sde();
    sde.resolve_type(hull, Some(CAT_SHIP))
        .is_some_and(|st| sde.attr_value(st, ATTR_SIG_RADIUS) < 100.0)
}

/// Collect all fitted modules across all five racks into Dogma engine inputs.
fn collect_engine_modules(fit: &ShipFit) -> Vec<EngineModuleInput> {
    let slot_total = fit.low_slots.len()
        + fit.med_slots.len()
        + fit.high_slots.len()
        + fit.rig_slots.len()
        + fit.sub_slots.len();
    let mut mods_in = Vec::with_capacity(slot_total);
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
    mods_in
}

/// Convert fitted drone stacks into Dogma engine inputs.
fn collect_engine_drones(fit: &ShipFit) -> Vec<EngineDroneInput> {
    fit.drones
        .iter()
        .map(|d| EngineDroneInput {
            name: d.name.clone(),
            qty: d.qty,
            active: None,
        })
        .collect()
}

/// Look up active wormhole weather modifiers for `fit`, returning `None` when weather is `"None"`.
fn lookup_weather_mods(fit: &ShipFit) -> Option<&'static HashMap<String, f64>> {
    if fit.weather_effect == "None" {
        return None;
    }
    crate::subsystems::wormhole::WormholeChain::weather_effects(
        &fit.weather_effect,
        &fit.weather_class,
    )
    .map(|(_, mods)| mods)
}

/// Extract a finite `(1.0 + v).max(0.1)` multiplier for `key` from wormhole weather modifiers.
fn finite_weather_mult(mods: &HashMap<String, f64>, key: &str) -> Option<f64> {
    mods.get(key)
        .copied()
        .filter(|v| v.is_finite())
        .map(|v| (1.0 + v).max(0.1))
}

/// Build the single-pass capacitor weather scaling factors passed into the Dogma engine.
fn build_weather_cap_scale(weather_mods: Option<&HashMap<String, f64>>) -> WeatherCapScale {
    let mut cap_scale = WeatherCapScale::default();
    let Some(mods) = weather_mods else {
        return cap_scale;
    };
    if let Some(f) = finite_weather_mult(mods, "cap_capacity") {
        cap_scale.cap_capacity_mult = f;
    }
    if let Some(&v) = mods.get("cap_recharge")
        && v.is_finite()
    {
        cap_scale.cap_recharge_mult = (1.0 - v).max(0.2);
    }
    cap_scale
}

/// Defense HP, resistances, EHP, and tank repair rates after applying wormhole weather modifiers.
struct DefenseWeatherStats {
    shield_hp: f64,
    armor_hp: f64,
    hull_hp: f64,
    shield_resists: ResistProfile,
    armor_resists: ResistProfile,
    shield_ehp: f64,
    armor_ehp: f64,
    hull_ehp: f64,
    total_ehp: f64,
    lowest_ehp: f64,
    passive_shield_hps: f64,
    passive_shield_ehps: f64,
    active_shield_ehps: f64,
    active_armor_ehps: f64,
    active_rep_hps: f64,
    total_tank_ehps: f64,
}

/// Compute worst-case single-damage-type EHP across EM, Thermal, Kinetic, and Explosive damage.
fn compute_lowest_ehp(
    shield_hp: f64,
    armor_hp: f64,
    hull_hp: f64,
    sr: &ResistProfile,
    ar: &ResistProfile,
    hr: &ResistProfile,
) -> f64 {
    let ehp_dt = |rs: f64, ra: f64, rh: f64| {
        shield_hp / (1.0 - rs).max(0.0001)
            + armor_hp / (1.0 - ra).max(0.0001)
            + hull_hp / (1.0 - rh).max(0.0001)
    };
    ehp_dt(sr.em, ar.em, hr.em)
        .min(ehp_dt(sr.thermal, ar.thermal, hr.thermal))
        .min(ehp_dt(sr.kinetic, ar.kinetic, hr.kinetic))
        .min(ehp_dt(sr.explosive, ar.explosive, hr.explosive))
}

/// Compute post-weather defense HP, resistances, EHP, and active/passive tank rates.
fn compute_defense_stats(
    res: &DogmaFitResult,
    weather_mods: Option<&HashMap<String, f64>>,
) -> DefenseWeatherStats {
    let mut shield_hp = res.shield_hp;
    let mut armor_hp = res.armor_hp;
    let hull_hp = res.hull_hp;
    let mut shield_resists = res.shield_resists.clone();
    let mut armor_resists = res.armor_resists.clone();
    let mut passive_shield_hps = res.passive_shield_hps;
    let mut active_shield_hps = res.active_shield_hps;
    let mut active_armor_hps = res.active_armor_hps;
    let mut hp_or_res_scaled = false;

    if let Some(mods) = weather_mods {
        if let Some(f) = finite_weather_mult(mods, "armor_hp") {
            armor_hp *= f;
            hp_or_res_scaled = true;
        }
        if let Some(f) = finite_weather_mult(mods, "shield_hp") {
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
        if let Some(f) = finite_weather_mult(mods, "local_repair") {
            active_shield_hps *= f;
            active_armor_hps *= f;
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
    let lowest_ehp = if hp_or_res_scaled {
        compute_lowest_ehp(
            shield_hp,
            armor_hp,
            hull_hp,
            &shield_resists,
            &armor_resists,
            &res.hull_resists,
        )
    } else {
        res.lowest_ehp
    };

    let shield_mult = avg_resist_multiplier(&shield_resists);
    let armor_mult = avg_resist_multiplier(&armor_resists);
    let passive_shield_ehps = passive_shield_hps * shield_mult;
    let active_shield_ehps = active_shield_hps * shield_mult;
    let active_armor_ehps = active_armor_hps * armor_mult;

    DefenseWeatherStats {
        shield_hp,
        armor_hp,
        hull_hp,
        shield_resists,
        armor_resists,
        shield_ehp,
        armor_ehp,
        hull_ehp,
        total_ehp: shield_ehp + armor_ehp + hull_ehp,
        lowest_ehp,
        passive_shield_hps,
        passive_shield_ehps,
        active_shield_ehps,
        active_armor_ehps,
        active_rep_hps: active_shield_hps + active_armor_hps,
        total_tank_ehps: passive_shield_ehps + active_shield_ehps + active_armor_ehps,
    }
}

/// Offense DPS and alpha volley metrics after applying wormhole weather modifiers.
struct OffenseWeatherStats {
    turret_dps: f64,
    missile_dps: f64,
    weapon_dps: f64,
    drone_dps: f64,
    total_dps: f64,
    turret_volley: f64,
    missile_volley: f64,
    drone_volley: f64,
    alpha_volley: f64,
}

/// Compute post-weather weapon/drone DPS and volley metrics.
fn compute_offense_stats(
    fit: &ShipFit,
    res: &DogmaFitResult,
    weather_mods: Option<&HashMap<String, f64>>,
) -> OffenseWeatherStats {
    let mut turret_dps = res.turret_dps;
    let mut missile_dps = res.missile_dps;
    let mut drone_dps = res.drone_dps;
    let mut turret_volley = res.turret_volley;
    let mut missile_volley = res.missile_volley;
    let mut drone_volley = res.drone_volley;
    let mut alpha_volley = res.alpha_volley;

    if let Some(mods) = weather_mods {
        let mut offense_scaled = false;
        if let Some(f) = finite_weather_mult(mods, "damage") {
            turret_dps *= f;
            missile_dps *= f;
            drone_dps *= f;
            turret_volley *= f;
            missile_volley *= f;
            drone_volley *= f;
            offense_scaled = true;
        }
        if let Some(f) = finite_weather_mult(mods, "small_weapon_dmg")
            .or_else(|| finite_weather_mult(mods, "small_energy_dmg"))
            && is_small_hull_for_weather(&fit.hull)
        {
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
    }

    let weapon_dps = turret_dps + missile_dps;
    OffenseWeatherStats {
        turret_dps,
        missile_dps,
        weapon_dps,
        drone_dps,
        total_dps: weapon_dps + drone_dps,
        turret_volley,
        missile_volley,
        drone_volley,
        alpha_volley,
    }
}

/// Mobility, signature radius, and targeting range metrics after applying wormhole weather modifiers.
struct MobilityWeatherStats {
    cold_velocity: f64,
    max_velocity: f64,
    align_time_s: f64,
    sig_radius: f64,
    lock_range_km: f64,
}

/// Compute post-weather velocity, align time, signature radius, and lock range.
fn compute_mobility_stats(
    res: &DogmaFitResult,
    weather_mods: Option<&HashMap<String, f64>>,
) -> MobilityWeatherStats {
    let mut cold_velocity = res.cold_velocity;
    let mut max_velocity = res.max_velocity;
    let mut align_time_s = res.align_time_s;
    let mut sig_radius = res.sig_radius;
    let mut lock_range_km = res.lock_range_km;

    if let Some(mods) = weather_mods {
        if let Some(f) = finite_weather_mult(mods, "velocity") {
            max_velocity *= f;
            cold_velocity *= f;
        }
        if let Some(f) = finite_weather_mult(mods, "inertia") {
            align_time_s *= f;
        }
        if let Some(f) = finite_weather_mult(mods, "sig_radius") {
            sig_radius *= f;
        }
        if let Some(f) = finite_weather_mult(mods, "lock_range") {
            lock_range_km *= f;
        }
    }

    MobilityWeatherStats {
        cold_velocity,
        max_velocity,
        align_time_s,
        sig_radius,
        lock_range_km,
    }
}

/// Append warning messages whenever any fitted rack exceeds the hull's maximum slot count.
fn append_slot_overflow_warnings(fit: &ShipFit, res: &DogmaFitResult, warnings: &mut Vec<String>) {
    if !res.hull_found {
        return;
    }
    let racks = [
        ("Low", fit.low_slots.len(), res.low_slots_max),
        ("Med", fit.med_slots.len(), res.med_slots_max),
        ("High", fit.high_slots.len(), res.high_slots_max),
        ("Rig", fit.rig_slots.len(), res.rig_slots_max),
        ("Subsystem", fit.sub_slots.len(), res.sub_slots_max),
    ];
    for (label, used, max) in racks {
        if used > max {
            warnings.push(format!("{} slots exceeded: {} / {}", label, used, max));
        }
    }
}

/// Assemble the final [`FitStats`] struct from the base Dogma result and post-weather stage outputs.
fn assemble_fit_stats(
    res: DogmaFitResult,
    defense: DefenseWeatherStats,
    offense: OffenseWeatherStats,
    mobility: MobilityWeatherStats,
    warnings: Vec<String>,
) -> FitStats {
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
        shield_hp: defense.shield_hp,
        armor_hp: defense.armor_hp,
        hull_hp: defense.hull_hp,
        shield_resists: defense.shield_resists,
        armor_resists: defense.armor_resists,
        hull_resists: res.hull_resists,
        shield_ehp: defense.shield_ehp,
        armor_ehp: defense.armor_ehp,
        hull_ehp: defense.hull_ehp,
        total_ehp: defense.total_ehp,
        lowest_ehp: defense.lowest_ehp,
        passive_shield_hps: defense.passive_shield_hps,
        passive_shield_ehps: defense.passive_shield_ehps,
        active_shield_ehps: defense.active_shield_ehps,
        active_armor_ehps: defense.active_armor_ehps,
        total_tank_ehps: defense.total_tank_ehps,
        cap_capacity: res.cap_capacity,
        cap_recharge_s: res.cap_recharge_s,
        cap_peak_gj_s: res.cap_peak_gj_s,
        cap_drain_gj_s: res.cap_drain_gj_s,
        cap_inject_gj_s: res.cap_inject_gj_s,
        cap_stable: res.cap_stable,
        cap_stable_pct: res.cap_stable_pct,
        cap_lasts_seconds: res.cap_lasts_seconds,
        turret_dps: offense.turret_dps,
        missile_dps: offense.missile_dps,
        weapon_dps: offense.weapon_dps,
        drone_dps: offense.drone_dps,
        total_dps: offense.total_dps,
        turret_volley: offense.turret_volley,
        missile_volley: offense.missile_volley,
        drone_volley: offense.drone_volley,
        alpha_volley: offense.alpha_volley,
        active_rep_hps: defense.active_rep_hps,
        active_drones_count: res.active_drones_count,
        drone_bw_used: res.drone_bw_used,
        drone_bw_max: res.drone_bw_max,
        drone_bay_used: res.drone_bay_used,
        drone_bay_max: res.drone_bay_max,
        cold_velocity: mobility.cold_velocity,
        max_velocity: mobility.max_velocity,
        align_time_s: mobility.align_time_s,
        warp_speed: res.warp_speed,
        sig_radius: mobility.sig_radius,
        lock_range_km: mobility.lock_range_km,
        scan_resolution: res.scan_resolution,
        max_locked_targets: res.max_locked_targets,
        sensor_type: res.sensor_type,
        sensor_strength: res.sensor_strength,
        modules: res.modules,
        warnings,
    }
}

/// Evaluate a [`ShipFit`] through the CCP SDE Dogma engine and apply implant, booster, and wormhole weather modifiers.
pub fn calculate_fit_stats(fit: &ShipFit) -> FitStats {
    let mods_in = collect_engine_modules(fit);
    let drones_in = collect_engine_drones(fit);

    // Expand implant sets + custom implants + boosters into real SDE `CAT_IMPLANT` names
    let mut implants = expand_implant_set(&fit.implant_set);
    implants.extend(fit.custom_implants.iter().cloned());
    let mut boosters: Vec<String> = Vec::new();
    for booster in &fit.boosters {
        for expanded in expand_booster(booster) {
            if !boosters.contains(&expanded) {
                boosters.push(expanded);
            }
        }
    }

    // Fetch Wormhole weather once so capacitor simulation runs in a single pass
    let weather_mods = lookup_weather_mods(fit);
    let cap_scale = build_weather_cap_scale(weather_mods);

    let mut res = evaluate_dogma_fit_with_weather(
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

    let defense = compute_defense_stats(&res, weather_mods);
    let offense = compute_offense_stats(fit, &res, weather_mods);
    let mobility = compute_mobility_stats(&res, weather_mods);

    let mut warnings = std::mem::take(&mut res.warnings);
    append_slot_overflow_warnings(fit, &res, &mut warnings);

    assemble_fit_stats(res, defense, offense, mobility, warnings)
}

/// Resolve the canonical slot rack name for `mod_name` using exact SDE or module-table lookup.
fn resolve_module_slot_kind(
    sde: &DogmaSde,
    sde_type: Option<&EveDogmaType>,
    mod_name: &str,
) -> Result<&'static str, String> {
    if let Some(mt) = sde_type {
        return Ok(sde.slot_type(mt).unwrap_or("Low"));
    }
    if let Some((_, m)) = modules_data().lookup_module_exact(mod_name) {
        let slot_kind = if m.slot.eq_ignore_ascii_case("high") {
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
        };
        return Ok(slot_kind);
    }
    Err(format!("Unrecognized EVE Online module: '{}'.", mod_name))
}

/// Check that the hull has at least one free slot in the target rack.
fn validate_slot_capacity(
    fit: &ShipFit,
    stats: &FitStats,
    slot_kind: &str,
    hull: &str,
) -> Result<(), String> {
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
    Ok(())
}

/// Check turret and launcher hardpoint availability for `mt`.
fn validate_hardpoints(
    sde: &DogmaSde,
    mt: &EveDogmaType,
    stats: &FitStats,
    hull: &str,
    mod_name: &str,
) -> Result<(), String> {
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
    Ok(())
}

/// Convert a numeric `ATTR_RIG_SIZE` value (`1..=4`) into its human-readable size label.
fn rig_size_label(v: f64) -> &'static str {
    match v.round() as i32 {
        1 => "Small",
        2 => "Medium",
        3 => "Large",
        4 => "Capital",
        _ => "Unknown",
    }
}

/// Verify that a rig module's `ATTR_RIG_SIZE` matches the fitted hull's rig size.
fn validate_rig_size(
    sde: &DogmaSde,
    mt: &EveDogmaType,
    fit: &ShipFit,
    hull: &str,
    mod_name: &str,
) -> Result<(), String> {
    if let Some(mod_rig_size) = sde.type_attr_opt(mt, ATTR_RIG_SIZE)
        && let Some(ship_t) = sde.resolve_type(&fit.hull, Some(CAT_SHIP))
        && let Some(ship_rig_size) = sde.type_attr_opt(ship_t, ATTR_RIG_SIZE)
        && (mod_rig_size - ship_rig_size).abs() > 0.1
    {
        return Err(format!(
            "Rig size mismatch: {} is {} but {} requires {} rigs.",
            mod_name,
            rig_size_label(mod_rig_size),
            hull,
            rig_size_label(ship_rig_size)
        ));
    }
    Ok(())
}

/// Enforce `ATTR_MAX_GROUP_FITTED` limits across all racks (e.g. 1 Damage Control, prop mod, or cloak).
fn validate_max_group_fitted(
    sde: &DogmaSde,
    mt: &EveDogmaType,
    fit: &ShipFit,
    mod_name: &str,
) -> Result<(), String> {
    let Some(max_grp) = sde.type_attr_opt(mt, ATTR_MAX_GROUP_FITTED) else {
        return Ok(());
    };
    let max_allowed = max_grp.round() as usize;
    if max_allowed == 0 {
        return Ok(());
    }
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
    Ok(())
}

/// Resolve a user-entered drone name to its canonical CCP SDE name.
pub fn resolve_drone_name(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    dogma_sde()
        .resolve_type(trimmed, Some(CAT_DRONE))
        .map(|t| t.name.clone())
}

/// Canonicalize `raw_name` against the SDE and append or merge a drone stack on `fit`.
/// Returns the canonical drone name on success, or a descriptive error for unknown drones.
/// Quantity is clamped to `MAX_DRONE_QTY`; an existing stack of the same canonical drone
/// is merged (case-insensitive match), otherwise a new `DroneStack` is pushed.
pub fn add_drone_stack(fit: &mut ShipFit, raw_name: &str, qty: usize) -> Result<String, String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err("Drone name is empty".to_string());
    }
    let Some(canonical) = resolve_drone_name(trimmed) else {
        return Err(format!("Unrecognized EVE Online drone: {}", trimmed));
    };
    let clamped_qty = qty.clamp(1, MAX_DRONE_QTY);
    if let Some(existing) = fit
        .drones
        .iter_mut()
        .find(|d| d.name.eq_ignore_ascii_case(&canonical))
    {
        existing.qty = existing
            .qty
            .saturating_add(clamped_qty)
            .clamp(1, MAX_DRONE_QTY);
    } else {
        fit.drones.push(DroneStack {
            name: canonical.clone(),
            qty: clamped_qty,
        });
    }
    Ok(canonical)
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
    let slot_kind = resolve_module_slot_kind(sde, sde_type, mod_name)?;

    if !stats.hull_found {
        return Ok(slot_kind);
    }

    let hull = if fit.hull.trim().is_empty() {
        "this hull"
    } else {
        fit.hull.trim()
    };

    // 1. Check rack slot limit for the target slot kind
    validate_slot_capacity(fit, stats, slot_kind, hull)?;

    if let Some(mt) = sde_type {
        // 2. Check Turret / Launcher hardpoint limits
        validate_hardpoints(sde, mt, stats, hull, mod_name)?;

        // 3. Check Rig Size compatibility (`ATTR_RIG_SIZE` 1547)
        if slot_kind == "Rig" {
            validate_rig_size(sde, mt, fit, hull, mod_name)?;
        }

        // 4. Check `maxGroupFitted` limits (`ATTR_MAX_GROUP_FITTED` 1544)
        validate_max_group_fitted(sde, mt, fit, mod_name)?;
    }

    Ok(slot_kind)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn stacking_penalty_and_layer_ehp_math() {
        assert!((stacking_penalty_factor(0) - 1.0).abs() < 1e-12);
        assert!((stacking_penalty_factor(1) - 1.0).abs() < 1e-12);
        assert!((stacking_penalty_factor(2) - (-1.0_f64 / 7.1289).exp()).abs() < 1e-12);
        assert!(stacking_penalty_factor(3) < stacking_penalty_factor(2));

        let resists = ResistProfile {
            em: 0.5,
            thermal: 0.5,
            kinetic: 0.5,
            explosive: 0.5,
        };
        assert!((calculate_layer_ehp(1000.0, &resists) - 2000.0).abs() < 1e-9);
        assert_eq!(calculate_layer_ehp(0.0, &resists), 0.0);
        assert_eq!(calculate_layer_ehp(-10.0, &resists), 0.0);
        assert_eq!(calculate_layer_ehp(f64::NAN, &resists), 0.0);
    }

    #[allow(clippy::cognitive_complexity)]
    #[test]
    fn parse_eft_handles_headers_racks_charges_offline_drones_and_cargo() {
        let eft = "\
[Caracal, Test RLML]

Damage Control II
Ballistic Control System II /OFFLINE

Large Shield Extender II
[Empty Med slot]

Rapid Light Missile Launcher II, Scourge Light Missile

Medium Core Defense Field Extender I


Hobgoblin II x2
Hobgoblin II
Nanite Repair Paste x50
";
        let fit = parse_eft(eft);
        assert_eq!(fit.hull, "Caracal");
        assert_eq!(fit.fit_name, "Test RLML");
        assert_eq!(fit.low_slots.len(), 2);
        assert!(fit.low_slots[0].online);
        assert!(!fit.low_slots[1].online);
        assert_eq!(fit.low_slots[1].name, "Ballistic Control System II");
        assert_eq!(fit.med_slots.len(), 1);
        assert_eq!(fit.high_slots.len(), 1);
        assert_eq!(
            fit.high_slots[0].charge.as_deref(),
            Some("Scourge Light Missile")
        );
        assert_eq!(fit.rig_slots.len(), 1);
        assert_eq!(fit.drones.len(), 2);
        assert_eq!(fit.drones[0].name, "Hobgoblin II");
        assert_eq!(fit.drones[0].qty, 2);
        assert_eq!(fit.drones[1].qty, 1);
        assert_eq!(fit.cargo, vec![("Nanite Repair Paste".to_string(), 50)]);

        let exported = export_eft(&fit);
        assert!(exported.starts_with("[Caracal, Test RLML]"));
        assert!(exported.contains("Ballistic Control System II /OFFLINE"));
        assert!(exported.contains("Rapid Light Missile Launcher II, Scourge Light Missile"));
    }

    #[test]
    fn parse_eft_unnamed_header_and_drone_qty_clamp() {
        let eft = "[Rifter]\n\n\n\n\n\nHobgoblin II x999999\n";
        let fit = parse_eft(eft);
        assert_eq!(fit.hull, "Rifter");
        assert_eq!(fit.fit_name, "Unnamed Fit");
        assert_eq!(fit.drones.len(), 1);
        assert_eq!(fit.drones[0].qty, MAX_DRONE_QTY);
    }

    #[test]
    fn validate_module_addition_enforces_sde_slots_hardpoints_rigs_and_group_limits() {
        let mut fit = ShipFit {
            hull: "Rifter".to_string(),
            fit_name: "Validation".to_string(),
            ..Default::default()
        };
        let stats = calculate_fit_stats(&fit);
        assert!(stats.hull_found);

        // Unrecognized module rejected cleanly
        let err = validate_module_addition(&fit, &stats, "Totally Fake Module 9000").unwrap_err();
        assert!(err.contains("Unrecognized EVE Online module"));

        // Valid low-slot module accepted
        assert_eq!(
            validate_module_addition(&fit, &stats, "Damage Control II").unwrap(),
            "Low"
        );

        // Rig size mismatch rejected (Medium rig on Small-rig frigate)
        let rig_err =
            validate_module_addition(&fit, &stats, "Medium Core Defense Field Extender I")
                .unwrap_err();
        assert!(rig_err.contains("Rig size mismatch"));

        // Small rig accepted on Rifter
        assert_eq!(
            validate_module_addition(&fit, &stats, "Small Core Defense Field Extender I").unwrap(),
            "Rig"
        );

        // maxGroupFitted = 1 enforced on Damage Control II
        fit.low_slots.push(FittedModule {
            name: "Damage Control II".to_string(),
            charge: None,
            online: true,
            overheated: false,
            inactive_online: false,
            slot_kind: "Low".to_string(),
        });
        let stats_with_dcu = calculate_fit_stats(&fit);
        let grp_err =
            validate_module_addition(&fit, &stats_with_dcu, "Damage Control II").unwrap_err();
        assert!(grp_err.contains("Module group limit reached"));

        // Fill remaining low slots to trigger slot capacity rejection
        while fit.low_slots.len() < stats_with_dcu.low_slots_max {
            fit.low_slots.push(FittedModule {
                name: "Gyrostabilizer II".to_string(),
                charge: None,
                online: true,
                overheated: false,
                inactive_online: false,
                slot_kind: "Low".to_string(),
            });
        }
        let full_stats = calculate_fit_stats(&fit);
        let cap_err = validate_module_addition(&fit, &full_stats, "Gyrostabilizer II").unwrap_err();
        assert!(cap_err.contains("No more Low slots available"));

        // Hull with 0 launcher hardpoints rejects launchers (or test hardpoint cap via stats)
        let mut zero_launcher_stats = stats.clone();
        zero_launcher_stats.launchers_max = 0;
        let hp_err = validate_module_addition(
            &ShipFit {
                hull: "Rifter".to_string(),
                ..Default::default()
            },
            &zero_launcher_stats,
            "Light Missile Launcher II",
        )
        .unwrap_err();
        assert!(hp_err.contains("Launcher hardpoints"));
    }

    #[test]
    fn calculate_fit_stats_evaluates_hull_modules_warnings_and_weather() {
        let unknown = calculate_fit_stats(&ShipFit {
            hull: "Nonexistent Ship Hull".to_string(),
            ..Default::default()
        });
        assert!(!unknown.hull_found);

        let base_fit = parse_eft(
            "\
[Caracal, Base]

Damage Control II

Large Shield Extender II

Rapid Light Missile Launcher II, Scourge Light Missile
",
        );
        let base_stats = calculate_fit_stats(&base_fit);
        assert!(base_stats.hull_found);
        assert!(base_stats.total_ehp > 0.0);
        assert!(base_stats.missile_dps > 0.0);
        assert!(base_stats.total_dps >= base_stats.missile_dps);
        assert!(base_stats.cpu_used > 0.0);

        // Pulsar C3 increases shield HP and reduces armor resists
        let mut pulsar_fit = base_fit.clone();
        pulsar_fit.weather_effect = "Pulsar".to_string();
        pulsar_fit.weather_class = "C3".to_string();
        let pulsar_stats = calculate_fit_stats(&pulsar_fit);
        assert!(pulsar_stats.shield_hp > base_stats.shield_hp);
        assert!(pulsar_stats.armor_resists.em < base_stats.armor_resists.em);

        // Magnetar C3 increases weapon DPS and alpha volley
        let mut magnetar_fit = base_fit.clone();
        magnetar_fit.weather_effect = "Magnetar".to_string();
        magnetar_fit.weather_class = "C3".to_string();
        let magnetar_stats = calculate_fit_stats(&magnetar_fit);
        assert!(magnetar_stats.missile_dps > base_stats.missile_dps);
        assert!(magnetar_stats.alpha_volley > base_stats.alpha_volley);

        // Exceeding rack slot counts produces an overflow warning
        let mut overflow_fit = base_fit;
        for _ in 0..=base_stats.low_slots_max {
            overflow_fit.low_slots.push(FittedModule {
                name: "Ballistic Control System II".to_string(),
                charge: None,
                online: true,
                overheated: false,
                inactive_online: false,
                slot_kind: "Low".to_string(),
            });
        }
        let overflow_stats = calculate_fit_stats(&overflow_fit);
        assert!(
            overflow_stats
                .warnings
                .iter()
                .any(|w| w.contains("Low slots exceeded"))
        );
    }

    #[test]
    fn expand_implant_set_mid_grade_snake() {
        let expanded = expand_implant_set("Mid-grade Snake");
        assert_eq!(expanded.len(), 6);
        assert!(expanded.iter().any(|n| n == "Mid-grade Snake Omega"));
    }

    #[test]
    fn expand_implant_set_low_grade_crystal() {
        let expanded = expand_implant_set("Low-grade Crystal");
        assert_eq!(expanded.len(), 6);
        assert!(expanded.iter().any(|n| n == "Low-grade Crystal Alpha"));
    }

    #[test]
    fn expand_implant_set_genolution() {
        let expanded = expand_implant_set("Genolution Core Augmentation");
        assert_eq!(expanded.len(), 5);
        assert!(
            expanded
                .iter()
                .any(|n| n == "Genolution Core Augmentation CA-1")
        );
        assert!(expanded.iter().any(|n| n == "Genolution 'Auroral' AU-79"));
    }

    #[test]
    fn standard_booster_options_cover_standard_slots() {
        let options = standard_booster_options();
        assert!(
            options.len() >= 90,
            "expected >= 90 boosters, got {}",
            options.len()
        );
        assert!(
            options
                .iter()
                .all(|(slot, _)| matches!(slot, 1 | 2 | 3 | 11))
        );
        for slot in [1u8, 2, 3, 11] {
            assert!(
                options.iter().any(|(s, _)| *s == slot),
                "missing slot {slot}"
            );
        }
        for expected in [
            "Standard Blue Pill Booster",
            "Standard Drop Booster",
            "Standard Crash Booster",
        ] {
            assert!(
                options.iter().any(|(_, name)| name == expected),
                "missing {expected}"
            );
        }
        assert!(
            options.iter().any(|(_, name)| name.contains("Agency")),
            "missing an Agency booster"
        );
        let sde = dogma_sde();
        for (_, name) in options {
            assert!(
                sde.resolve_type(name, Some(CAT_IMPLANT)).is_some(),
                "unresolvable booster: {name}"
            );
        }
    }

    #[test]
    fn expand_booster_accepts_sde_names_and_legacy_presets() {
        assert_eq!(
            expand_booster("Standard Blue Pill Booster"),
            vec!["Standard Blue Pill Booster".to_string()]
        );
        assert_eq!(
            expand_booster("Blue Pill (Improved)"),
            vec!["Improved Blue Pill Booster".to_string()]
        );
        assert!(expand_booster("None").is_empty());
        assert!(expand_booster("").is_empty());
    }

    #[test]
    fn add_drone_stack_canonicalizes_merges_and_rejects_unknown() {
        let mut fit = ShipFit {
            hull: "Vexor".into(),
            ..Default::default()
        };

        assert_eq!(
            resolve_drone_name("hobgoblin ii"),
            Some("Hobgoblin II".to_string())
        );
        assert_eq!(resolve_drone_name(""), None);

        assert_eq!(
            add_drone_stack(&mut fit, "hobgoblin ii", 3),
            Ok("Hobgoblin II".to_string())
        );
        assert_eq!(
            add_drone_stack(&mut fit, "Hobgoblin II", 2),
            Ok("Hobgoblin II".to_string())
        );
        assert_eq!(fit.drones.len(), 1);
        assert_eq!(fit.drones[0].name, "Hobgoblin II");
        assert_eq!(fit.drones[0].qty, 5);

        let err = add_drone_stack(&mut fit, "Totally Fake Drone 9000", 1).unwrap_err();
        assert!(err.contains("Unrecognized EVE Online drone"));
        assert_eq!(fit.drones.len(), 1);

        assert_eq!(
            add_drone_stack(&mut fit, "", 1).unwrap_err(),
            "Drone name is empty"
        );
        assert_eq!(fit.drones.len(), 1);

        // Quantity clamping: 0 clamps up to 1 (merged), a huge value clamps down to the max.
        add_drone_stack(&mut fit, "Hobgoblin II", 0).unwrap();
        assert!(fit.drones[0].qty >= 1);
        assert!(fit.drones[0].qty <= MAX_DRONE_QTY);

        add_drone_stack(&mut fit, "hobgoblin ii", usize::MAX).unwrap();
        assert!(fit.drones[0].qty >= 1);
        assert!(fit.drones[0].qty <= MAX_DRONE_QTY);
        assert_eq!(fit.drones[0].qty, MAX_DRONE_QTY);
    }

    #[test]
    fn parse_eft_canonicalizes_drone_names_from_any_case() {
        let fit = parse_eft("[Vexor, Canon]\n\nhobgoblin ii x2\n");
        assert_eq!(fit.drones.len(), 1);
        assert_eq!(fit.drones[0].name, "Hobgoblin II");
        assert_eq!(fit.drones[0].qty, 2);

        // Single-quantity drone in a proper drone section (blank-line separated
        // racks advance `section_idx` past the subsystem threshold).
        let fit = parse_eft(
            "[Vexor, Canon]\n\nDrone Damage Amplifier II\n\n[Empty Med slot]\n\n[Empty High slot]\n\n[Empty Rig slot]\n\nhobgoblin ii\n",
        );
        assert_eq!(fit.drones.len(), 1);
        assert_eq!(fit.drones[0].name, "Hobgoblin II");
        assert_eq!(fit.drones[0].qty, 1);
    }

    #[test]
    fn calculate_fit_stats_counts_drone_dps_and_dda_bonus() {
        let fit = parse_eft("[Vexor, Drone DPS]\n\nHobgoblin II x5\n");
        let base = calculate_fit_stats(&fit);
        assert!(base.hull_found);
        assert!(base.drone_dps > 0.0, "base drone_dps = {}", base.drone_dps);
        assert_eq!(base.active_drones_count, 5);
        assert!(
            (base.total_dps - (base.turret_dps + base.missile_dps + base.drone_dps)).abs() < 1e-9,
            "total_dps {} != turret {} + missile {} + drone {}",
            base.total_dps,
            base.turret_dps,
            base.missile_dps,
            base.drone_dps
        );

        let dda_fit =
            parse_eft("[Vexor, Drone DPS]\nDrone Damage Amplifier II\n\nHobgoblin II x5\n");
        let dda = calculate_fit_stats(&dda_fit);
        assert!(dda.hull_found);
        assert!(
            dda.drone_dps > base.drone_dps,
            "Drone Damage Amplifier II should boost drone DPS: base drone_dps = {}, dda drone_dps = {}",
            base.drone_dps,
            dda.drone_dps
        );
    }

    #[test]
    fn calculate_fit_stats_caps_active_drones_by_bandwidth() {
        let fit = parse_eft("[Vexor, Bandwidth]\n\nOgre II x5\n");
        let stats = calculate_fit_stats(&fit);
        assert!(stats.hull_found);
        assert!(
            stats.active_drones_count < 5,
            "active_drones_count = {} (drone_bw_used = {}, drone_bw_max = {})",
            stats.active_drones_count,
            stats.drone_bw_used,
            stats.drone_bw_max
        );
        assert!(stats.drone_bw_used <= stats.drone_bw_max + 0.01);
        assert!(stats.drone_dps > 0.0, "drone_dps = {}", stats.drone_dps);
    }
}
