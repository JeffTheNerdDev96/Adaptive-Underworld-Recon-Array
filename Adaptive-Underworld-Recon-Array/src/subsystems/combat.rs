// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Combat & Threat HUD Subsystem (100% Pure Rust):
// - UTF-16/UTF-8 safe Gamelog tailer with truncation recovery & stale pruning
// - Damage evaluated BEFORE EWAR (prevents EWAR-named NPCs from hijacking DPS)
// - Incoming `"X to You - Attacker [Hull] - Weapon - Type - Quality"` support
// - Explicit damage-type parsing (`EM`/`Thermal`/`Kinetic`/`Explosive`) + keywords
// - 6-pattern EWAR actor/ship/target/intensity extraction + GJ neut dual-routing
// - 15s deduplicated Active EWAR table, Peak DPS, lifetime totals, outgoing profile
// - EVE UTC timestamp rolling 10s/30s/60s DPS windows & 2,000-entry volley dedup
// - Structured 7-column color-coded event stream + Mining Ledger & CSV export

//! EVE Online gamelog tailer and parser for damage volleys, rolling DPS, EWAR debuffs, repairs, capacitor warfare, kills, and mining cycles.

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{
    IncrementalLogDecoder, detect_file_encoding_and_align, is_safe_log_file_under,
    parse_float_safe, parse_int_eu_safe,
};
use crate::subsystems::intel::read_listener_from_log_header;
use chrono::{NaiveDateTime, Utc};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DamageType {
    Em,
    Thermal,
    Kinetic,
    Explosive,
}

impl DamageType {
    pub fn as_str(&self) -> &'static str {
        match self {
            DamageType::Em => "EM",
            DamageType::Thermal => "Thermal",
            DamageType::Kinetic => "Kinetic",
            DamageType::Explosive => "Explosive",
        }
    }

    pub fn from_explicit_token(tok: &str) -> Option<Self> {
        match tok.trim().to_ascii_lowercase().as_str() {
            "em" | "electromagnetic" => Some(Self::Em),
            "thermal" | "therm" => Some(Self::Thermal),
            "kinetic" | "kin" => Some(Self::Kinetic),
            "explosive" | "exp" => Some(Self::Explosive),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DamageVolley {
    pub recorded_at: Instant,
    /// Parsed EVE UTC epoch seconds (falls back to `Utc::now()` if unparseable).
    pub event_ts_secs: f64,
    pub time_str: String,
    pub amount: u64,
    pub is_incoming: bool,
    pub target: String,
    pub attacker: String,
    pub attacker_ship: String,
    pub weapon: String,
    pub damage_type: DamageType,
    pub quality: String,
}

#[derive(Debug, Clone)]
pub struct EwarAction {
    pub recorded_at: Instant,
    pub event_ts_secs: f64,
    pub time_str: String,
    pub ewar_type: String,
    pub attacker: String,
    pub attacker_ship: String,
    pub target: String,
    pub intensity: String,
    pub is_incoming: bool,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct ActiveEwarRow {
    pub attacker: String,
    pub ship: String,
    pub ewar_type: String,
    pub intensity: String,
    pub age_secs: u64,
}

#[derive(Debug, Clone)]
pub struct ShipDestruction {
    pub recorded_at: Instant,
    pub time_str: String,
    pub victim: String,
    pub ship: String,
    pub is_self: bool,
}

#[derive(Debug, Clone)]
pub struct MiningCycle {
    pub recorded_at: Instant,
    pub time_str: String,
    pub ore_name: String,
    pub units: u64,
    pub volume_m3: f64,
}

#[derive(Debug, Clone)]
pub struct RepairEvent {
    pub recorded_at: Instant,
    pub event_ts_secs: f64,
    pub time_str: String,
    pub amount_hp: u64,
    pub layer: String,
    pub is_incoming: bool,
    pub actor: String,
}

#[derive(Debug, Clone)]
pub struct CapEvent {
    pub recorded_at: Instant,
    pub event_ts_secs: f64,
    pub time_str: String,
    pub amount_gj: u64,
    pub kind: String,
    pub is_incoming: bool,
    pub actor: String,
    pub actor_ship: String,
}

#[derive(Debug, Clone)]
pub struct CombatFeedRow {
    pub time_str: String,
    pub direction: String,
    pub amount: String,
    pub source: String,
    pub weapon: String,
    pub kind: String,
    pub quality: String,
    pub is_incoming: bool,
    pub is_ewar: bool,
    pub is_repair: bool,
}

#[derive(Debug, Clone)]
pub enum CombatEvent {
    Damage(DamageVolley),
    Ewar(EwarAction),
    Repair(RepairEvent),
    Cap(CapEvent),
    Destruction(ShipDestruction),
    Mining(MiningCycle),
}

struct CombatRegexes {
    html: Regex,
    ts: Regex,
    dmg_to: Regex,
    dmg_from: Regex,
    dmg_split: Regex,
    actor_ship: Regex,
    destroy_self: Regex,
    destroy_belong: Regex,
    destroy_poss: Regex,
    mined_1: Regex,
    mined_2: Regex,
    repair: Regex,
    cap_gj: Regex,
    ewar_from_by: Regex,
    ewar_by_from: Regex,
    ewar_from_to: Regex,
    ewar_to_from: Regex,
    ewar_attempts: Regex,
    ewar_fallback_from: Regex,
}

static COMBAT_RE: OnceLock<CombatRegexes> = OnceLock::new();

fn re() -> &'static CombatRegexes {
    COMBAT_RE.get_or_init(|| CombatRegexes {
        html: Regex::new(r"<[^>]+>").expect("valid static regex"),
        ts: Regex::new(
            r"^\[\s*(\d{4}\.\d{2}\.\d{2}\s+\d{2}:\d{2}:\d{2})\s*\]\s*(?:\(([^)]+)\)\s*)?(.*)$",
        ).expect("valid static regex"),
        dmg_to: Regex::new(r"^([\d,.\s\u{00a0}\u{202f}]+?)\s+to\s+(.+)$").expect("valid static regex"),
        dmg_from: Regex::new(r"^([\d,.\s\u{00a0}\u{202f}]+?)\s+(?:damage\s+)?from\s+(.+)$").expect("valid static regex"),
        dmg_split: Regex::new(r"\s+-\s+").expect("valid static regex"),
        actor_ship: Regex::new(r"^([^\[]+)(?:\[([^\]]+)\])?").expect("valid static regex"),
        destroy_self: Regex::new(r"(?i)your\s+(.+?)\s+(?:was\s+)?destroyed").expect("valid static regex"),
        destroy_belong: Regex::new(r"(?i)(.+?)\s+belonging\s+to\s+(.+?)\s+(?:was\s+)?destroyed").expect("valid static regex"),
        destroy_poss: Regex::new(r"(?i)(?:^|\s)(.+?)'s\s+(.+?)\s+(?:was\s+)?destroyed").expect("valid static regex"),
        mined_1: Regex::new(
            r"(?i)mined\s+([\d,.\s\u{00a0}\u{202f}]+?)\s+units\s+of\s+(.+?)(?:\s+from|[.!]\s*|\s*$)",
        ).expect("valid static regex"),
        mined_2: Regex::new(
            r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s+units\s+of\s+(.+?)\s+mined(?:\s+from|[.!]\s*|\s*$)",
        ).expect("valid static regex"),
        repair: Regex::new(
            r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s+(?:remote\s+)?(shield|armor|hull)\s+(?:boosted|repaired)\s+(?:to|by|from)\s+(.+?)(?:\s+-\s+|$)",
        ).expect("valid static regex"),
        cap_gj: Regex::new(
            r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*GJ\s+energy\s+(neutralized|drained|transmitted)\s+(.+?)(?:\s+-\s+|$)",
        ).expect("valid static regex"),
        // 6 ordered EWAR actor-extraction patterns matching Python `subsystems/combat/parser.py`
        ewar_from_by: Regex::new(r"(?i)\bfrom\s+(.+?)\s+by\s+(.+?)(?:\s+-\s+|\s*$)").expect("valid static regex"),
        ewar_by_from: Regex::new(r"(?i)\bby\s+(.+?)\s+from\s+(.+?)(?:\s+-\s+|\s*$)").expect("valid static regex"),
        ewar_from_to: Regex::new(r"(?i)\b(?:from|by)\s+(.+?)\s+(?:to|on)\s+(.+?)(?:\s+-\s+|\s*$)").expect("valid static regex"),
        ewar_to_from: Regex::new(r"(?i)\b(?:to|on)\s+(.+?)\s+(?:from|by)\s+(.+?)(?:\s+-\s+|\s*$)").expect("valid static regex"),
        ewar_attempts: Regex::new(
            r"(?i)^(.+?)\s+(?:attempts?\s+to|tries?\s+to)\s+.+?(?:to|on)\s+(.+?)(?:\s+-\s+|\s*$)",
        ).expect("valid static regex"),
        ewar_fallback_from: Regex::new(r"(?i)\b(?:from|by)\s+(.+?)(?:\s+-\s+|\s*$)").expect("valid static regex"),
    })
}

const EM_KW: &[&str] = &[
    "laser",
    "pulse",
    "beam",
    "conflagration",
    "scorch",
    "multifrequency",
    "microwave",
    "infrared",
    "radio",
    "gamma",
    "xray",
    "x-ray",
    "ultraviolet",
    "aurora",
    "gleam",
    "mjolnir",
    "curie",
    "tesla",
    "standard",
    "crystals",
    "emp",
];
const THERMAL_KW: &[&str] = &[
    "blaster",
    "neutron",
    "ion",
    "electron",
    "void",
    "null",
    "antimatter",
    "plutonium",
    "uranium",
    "thorium",
    "inferno",
];
const EXPLOSIVE_KW: &[&str] = &[
    "autocannon",
    "repeating",
    "artillery",
    "howitzer",
    "hail",
    "barrage",
    "fusion",
    "phased plasma",
    "titanium sabot",
    "nova",
];
const KINETIC_KW: &[&str] = &[
    "railgun",
    "rail",
    "spike",
    "javelin",
    "iron",
    "lead",
    "scourge",
    "caldari navy",
];

fn ore_unit_volume(name: &str) -> f64 {
    let low = name.to_lowercase();
    let table: &[(&str, f64)] = &[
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
    for &(k, v) in table {
        if low.contains(k) {
            return v;
        }
    }
    0.1
}

/// Parse an EVE UTC timestamp `YYYY.MM.DD HH:MM:SS` into UNIX epoch seconds.
fn parse_eve_ts_secs(ts: &str) -> f64 {
    if let Ok(ndt) = NaiveDateTime::parse_from_str(ts.trim(), "%Y.%m.%d %H:%M:%S") {
        ndt.and_utc().timestamp() as f64
    } else {
        Utc::now().timestamp() as f64
    }
}

fn split_actor_ship(raw: &str) -> (String, String) {
    let cleaned = raw.trim().trim_end_matches(['.', '!']);
    if let Some(ac) = re().actor_ship.captures(cleaned) {
        (
            ac[1].trim().to_string(),
            ac.get(2)
                .map(|x| x.as_str().trim().to_string())
                .unwrap_or_default(),
        )
    } else {
        (cleaned.to_string(), String::new())
    }
}

pub fn infer_damage_type(weapon: &str) -> DamageType {
    let low = weapon.to_lowercase();
    if EM_KW.iter().any(|k| low.contains(k)) {
        DamageType::Em
    } else if THERMAL_KW.iter().any(|k| low.contains(k)) {
        DamageType::Thermal
    } else if EXPLOSIVE_KW.iter().any(|k| low.contains(k)) {
        DamageType::Explosive
    } else {
        let _ = KINETIC_KW;
        DamageType::Kinetic
    }
}

/// Extract `(weapon, damage_type, quality)` from trailing `-`-delimited damage segments.
fn extract_weapon_type_quality(segments: &[&str]) -> (String, DamageType, String) {
    let weapon = segments
        .first()
        .copied()
        .unwrap_or("Unknown")
        .trim()
        .to_string();
    let mut explicit_type: Option<DamageType> = None;
    let mut quality = "Hits".to_string();

    for &seg in segments.iter().skip(1) {
        let s = seg.trim();
        if s.is_empty() {
            continue;
        }
        if let Some(dt) = DamageType::from_explicit_token(s) {
            explicit_type = Some(dt);
        } else {
            quality = s.to_string();
        }
    }
    let damage_type = explicit_type.unwrap_or_else(|| infer_damage_type(&weapon));
    (weapon, damage_type, quality)
}

/// Parse a single EVE Gamelog line into a typed `CombatEvent`.
/// Order is strictly: Mining -> Destruction -> Repair -> Cap GJ -> Damage -> EWAR
/// so EWAR-named NPCs (e.g. `Sansha's Neutralizer Sentry`) are never hijacked from DPS.
struct ParsedLineCtx<'a> {
    rx: &'a CombatRegexes,
    channel: &'a str,
    body: &'a str,
    body_low: &'a str,
    time_str: &'a str,
    event_ts_secs: f64,
    now: Instant,
}

fn parse_mining_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if ctx.channel != "mining" && !ctx.body_low.contains("mined") {
        return None;
    }
    let m = ctx
        .rx
        .mined_1
        .captures(ctx.body)
        .or_else(|| ctx.rx.mined_2.captures(ctx.body))?;
    let units = parse_int_eu_safe(&m[1]).unwrap_or(0).max(1);
    let ore_name = m[2].trim().to_string();
    let vol = units as f64 * ore_unit_volume(&ore_name);
    Some(CombatEvent::Mining(MiningCycle {
        recorded_at: ctx.now,
        time_str: ctx.time_str.to_string(),
        ore_name,
        units,
        volume_m3: vol,
    }))
}

fn parse_destruction_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if !ctx.body_low.contains("destroyed") {
        return None;
    }
    if let Some(m) = ctx.rx.destroy_self.captures(ctx.body) {
        return Some(CombatEvent::Destruction(ShipDestruction {
            recorded_at: ctx.now,
            time_str: ctx.time_str.to_string(),
            victim: "You".to_string(),
            ship: m[1].trim().to_string(),
            is_self: true,
        }));
    }
    if let Some(m) = ctx.rx.destroy_belong.captures(ctx.body) {
        return Some(CombatEvent::Destruction(ShipDestruction {
            recorded_at: ctx.now,
            time_str: ctx.time_str.to_string(),
            victim: m[2].trim().to_string(),
            ship: m[1].trim().to_string(),
            is_self: false,
        }));
    }
    let m = ctx.rx.destroy_poss.captures(ctx.body)?;
    Some(CombatEvent::Destruction(ShipDestruction {
        recorded_at: ctx.now,
        time_str: ctx.time_str.to_string(),
        victim: m[1].trim().to_string(),
        ship: m[2].trim().to_string(),
        is_self: false,
    }))
}

fn parse_repair_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if !ctx.body_low.contains("repaired") && !ctx.body_low.contains("boosted") {
        return None;
    }
    let m = ctx.rx.repair.captures(ctx.body)?;
    let amount_hp = parse_int_eu_safe(&m[1]).unwrap_or(0);
    if amount_hp == 0 {
        return None;
    }
    let layer = m[2].trim().to_uppercase();
    let actor = m[3].trim().to_string();
    let is_incoming = ctx.body_low.contains(" to you")
        || ctx.body_low.contains(" by ")
        || actor.eq_ignore_ascii_case("you");
    Some(CombatEvent::Repair(RepairEvent {
        recorded_at: ctx.now,
        event_ts_secs: ctx.event_ts_secs,
        time_str: ctx.time_str.to_string(),
        amount_hp,
        layer,
        is_incoming,
        actor,
    }))
}

fn parse_cap_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if !ctx.body_low.contains("gj")
        || !(ctx.body_low.contains("neutralized")
            || ctx.body_low.contains("drained")
            || ctx.body_low.contains("transmitted"))
    {
        return None;
    }
    let m = ctx.rx.cap_gj.captures(ctx.body)?;
    let amount_gj = parse_int_eu_safe(&m[1]).unwrap_or(0);
    if amount_gj == 0 {
        return None;
    }
    let kind = m[2].trim().to_uppercase();
    let rest = m[3].trim();
    let (actor_raw, is_incoming) = if let Some(c) = ctx.rx.ewar_from_by.captures(ctx.body) {
        (
            c[2].trim().to_string(),
            c[1].trim().eq_ignore_ascii_case("you"),
        )
    } else if let Some(c) = ctx.rx.ewar_to_from.captures(ctx.body) {
        (
            c[2].trim().to_string(),
            c[1].trim().eq_ignore_ascii_case("you"),
        )
    } else {
        let inc = ((ctx.body_low.contains(" from ") || ctx.body_low.contains(" by "))
            && !ctx.body_low.contains(" to "))
            || ctx.body_low.contains("from you");
        let cleaned = rest
            .strip_prefix("from ")
            .or_else(|| rest.strip_prefix("to "))
            .or_else(|| rest.strip_prefix("by "))
            .unwrap_or(rest);
        (cleaned.to_string(), inc)
    };
    let (actor, actor_ship) = split_actor_ship(&actor_raw);
    Some(CombatEvent::Cap(CapEvent {
        recorded_at: ctx.now,
        event_ts_secs: ctx.event_ts_secs,
        time_str: ctx.time_str.to_string(),
        amount_gj,
        kind,
        is_incoming,
        actor,
        actor_ship,
    }))
}

fn parse_damage_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if ctx.channel != "combat" && !ctx.body_low.contains(" from ") && !ctx.body_low.contains(" to ")
    {
        return None;
    }
    if let Some(m) = ctx.rx.dmg_to.captures(ctx.body) {
        let amount = parse_float_safe(&m[1]).unwrap_or(0.0).round() as u64;
        let parts: Vec<&str> = ctx.rx.dmg_split.split(&m[2]).collect();
        let first = parts.first().copied().unwrap_or("Unknown").trim();
        let first_low = first.to_ascii_lowercase();

        if first_low == "you" || first_low.starts_with("you from ") {
            let (attacker_raw, trail_start) = if let Some(rest) = first_low
                .strip_prefix("you from ")
                .map(|_| &first["you from ".len()..])
            {
                (rest.trim(), 1usize)
            } else if parts.len() >= 3 {
                (parts[1].trim(), 2usize)
            } else {
                ("Hostile", 1usize)
            };
            let (attacker, attacker_ship) = split_actor_ship(attacker_raw);
            let (weapon, damage_type, quality) =
                extract_weapon_type_quality(parts.get(trail_start..).unwrap_or(&[]));
            return Some(CombatEvent::Damage(DamageVolley {
                recorded_at: ctx.now,
                event_ts_secs: ctx.event_ts_secs,
                time_str: ctx.time_str.to_string(),
                amount,
                is_incoming: true,
                target: "You".to_string(),
                attacker,
                attacker_ship,
                weapon,
                damage_type,
                quality,
            }));
        }

        let (weapon, damage_type, quality) =
            extract_weapon_type_quality(parts.get(1..).unwrap_or(&[]));
        return Some(CombatEvent::Damage(DamageVolley {
            recorded_at: ctx.now,
            event_ts_secs: ctx.event_ts_secs,
            time_str: ctx.time_str.to_string(),
            amount,
            is_incoming: false,
            target: first.to_string(),
            attacker: "You".to_string(),
            attacker_ship: String::new(),
            weapon,
            damage_type,
            quality,
        }));
    }
    let m = ctx.rx.dmg_from.captures(ctx.body)?;
    let amount = parse_float_safe(&m[1]).unwrap_or(0.0).round() as u64;
    let parts: Vec<&str> = ctx.rx.dmg_split.split(&m[2]).collect();
    let actor_raw = parts.first().copied().unwrap_or("Unknown").trim();
    let (attacker, attacker_ship) = split_actor_ship(actor_raw);
    let (weapon, damage_type, quality) = extract_weapon_type_quality(parts.get(1..).unwrap_or(&[]));
    Some(CombatEvent::Damage(DamageVolley {
        recorded_at: ctx.now,
        event_ts_secs: ctx.event_ts_secs,
        time_str: ctx.time_str.to_string(),
        amount,
        is_incoming: true,
        target: "You".to_string(),
        attacker,
        attacker_ship,
        weapon,
        damage_type,
        quality,
    }))
}

fn parse_ewar_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    let (kind, default_intensity) = if ctx.body_low.contains("warp scramble") {
        ("SCRAMBLE", "Scram (-2/+)")
    } else if ctx.body_low.contains("warp disrupt") {
        ("DISRUPT", "Point")
    } else if ctx.body_low.contains("webif") || ctx.body_low.contains("stasis web") {
        ("WEB", "-60% Speed")
    } else if ctx.body_low.contains("energy neutraliz") || ctx.body_low.contains("neutralized") {
        ("NEUT", "Cap Neut")
    } else if ctx.body_low.contains("nosferatu") || ctx.body_low.contains("drained") {
        ("NOS", "Cap Drain")
    } else if ctx.body_low.contains("target paint") {
        ("PAINT", "+Sig Radius")
    } else if ctx.body_low.contains("sensor damp") {
        ("DAMP", "-Lock/Scan")
    } else if ctx.body_low.contains("ecm") || ctx.body_low.contains("jam") {
        ("ECM", "Target Lock Lost")
    } else {
        return None;
    };

    let (raw_attacker, raw_target) = if let Some(c) = ctx.rx.ewar_from_by.captures(ctx.body) {
        (c[2].trim().to_string(), c[1].trim().to_string())
    } else if let Some(c) = ctx.rx.ewar_by_from.captures(ctx.body) {
        (c[1].trim().to_string(), c[2].trim().to_string())
    } else if let Some(c) = ctx.rx.ewar_from_to.captures(ctx.body) {
        (c[1].trim().to_string(), c[2].trim().to_string())
    } else if let Some(c) = ctx.rx.ewar_to_from.captures(ctx.body) {
        (c[2].trim().to_string(), c[1].trim().to_string())
    } else if let Some(c) = ctx.rx.ewar_attempts.captures(ctx.body) {
        (c[1].trim().to_string(), c[2].trim().to_string())
    } else if let Some(c) = ctx.rx.ewar_fallback_from.captures(ctx.body) {
        (c[1].trim().to_string(), "You".to_string())
    } else {
        ("Hostile".to_string(), "You".to_string())
    };

    let is_incoming = raw_target.eq_ignore_ascii_case("you")
        || raw_target.to_ascii_lowercase().contains("your ship")
        || ctx.body_low.contains("to you")
        || ctx.body_low.contains("on you")
        || (ctx.body_low.contains("from ") && !ctx.body_low.contains("from you"));

    let (attacker, attacker_ship) = if is_incoming {
        split_actor_ship(&raw_attacker)
    } else {
        ("You".to_string(), String::new())
    };
    let target = if is_incoming {
        "You".to_string()
    } else {
        split_actor_ship(&raw_target).0
    };

    Some(CombatEvent::Ewar(EwarAction {
        recorded_at: ctx.now,
        event_ts_secs: ctx.event_ts_secs,
        time_str: ctx.time_str.to_string(),
        ewar_type: kind.to_string(),
        attacker,
        attacker_ship,
        target,
        intensity: default_intensity.to_string(),
        is_incoming,
        detail: ctx.body.to_string(),
    }))
}

pub fn parse_combat_line(raw_line: &str) -> Option<CombatEvent> {
    let clean_raw = raw_line.replace(['\0', '\u{feff}'], "");
    if !clean_raw.contains('[') {
        return None;
    }
    let rx = re();
    let cap = rx.ts.captures(clean_raw.trim())?;
    let time_str = cap[1].trim();
    let event_ts_secs = parse_eve_ts_secs(time_str);
    let channel = cap
        .get(2)
        .map(|m| m.as_str().to_lowercase())
        .unwrap_or_default();
    let body = rx.html.replace_all(&cap[3], "").trim().to_string();
    let body_low = body.to_lowercase();
    let ctx = ParsedLineCtx {
        rx,
        channel: &channel,
        body: &body,
        body_low: &body_low,
        time_str,
        event_ts_secs,
        now: Instant::now(),
    };

    parse_mining_event(&ctx)
        .or_else(|| parse_destruction_event(&ctx))
        .or_else(|| parse_repair_event(&ctx))
        .or_else(|| parse_cap_event(&ctx))
        .or_else(|| parse_damage_event(&ctx))
        .or_else(|| parse_ewar_event(&ctx))
}

#[derive(Debug, Clone)]
pub struct AttackerThreat {
    pub attacker: String,
    pub ship: String,
    pub weapon: String,
    pub total_dmg: u64,
    pub dps_60s: f64,
}

#[derive(Debug, Clone, Default)]
pub struct MiningLedgerSummary {
    pub total_units: u64,
    pub total_m3: f64,
    pub total_isk: f64,
    pub m3_per_hour: f64,
    pub isk_per_hour: f64,
    pub elapsed_minutes: f64,
    /// `(ore, units, m3, isk, cycles)`
    pub by_ore: Vec<(String, u64, f64, f64, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct CombatMetrics {
    pub in_dps_10s: f64,
    pub in_dps_30s: f64,
    pub in_dps_60s: f64,
    pub out_dps_10s: f64,
    pub out_dps_30s: f64,
    pub out_dps_60s: f64,
    pub peak_in_dps: f64,
    pub peak_out_dps: f64,
    pub is_engaged: bool,
    pub in_rep_10s: f64,
    pub out_rep_10s: f64,
    pub in_neut_10s: f64,
    pub out_neut_10s: f64,
    pub total_in_dmg: u64,
    pub total_out_dmg: u64,
    pub em_pct: f32,
    pub thermal_pct: f32,
    pub kinetic_pct: f32,
    pub explosive_pct: f32,
    pub out_em_pct: f32,
    pub out_thermal_pct: f32,
    pub out_kinetic_pct: f32,
    pub out_explosive_pct: f32,
    pub active_incoming_ewar: Vec<String>,
    pub active_ewar_rows: Vec<ActiveEwarRow>,
    pub dps_series_in: Vec<f32>,
    pub dps_series_out: Vec<f32>,
    pub top_attackers: Vec<AttackerThreat>,
}

struct TailedGamelog {
    path: PathBuf,
    listener: Option<String>,
    offset: u64,
    last_activity: Instant,
    decoder: IncrementalLogDecoder,
}

/// Output of a single disk-polling pass from `CombatLogTailer`.
pub struct CombatPollBatch {
    pub events: Vec<CombatEvent>,
    pub discovered_characters: Vec<String>,
}

/// Stateful filesystem scanner & file tailer for EVE Gamelogs.
/// Designed to run either on a background worker thread (in the desktop UI)
/// or synchronously inside `CombatService::poll_gamelogs` (in tests).
pub struct CombatLogTailer {
    tailed_gamelogs: HashMap<PathBuf, TailedGamelog>,
    last_scan: Option<Instant>,
    discovered_characters: Vec<String>,
}

impl Default for CombatLogTailer {
    fn default() -> Self {
        Self::new()
    }
}

impl CombatLogTailer {
    pub fn new() -> Self {
        Self {
            tailed_gamelogs: HashMap::new(),
            last_scan: None,
            discovered_characters: Vec::new(),
        }
    }

    pub fn poll(
        &mut self,
        gamelogs_dir: &Path,
        monitored_character: &str,
        max_multibox_clients: usize,
    ) -> CombatPollBatch {
        if !gamelogs_dir.is_dir() {
            return CombatPollBatch {
                events: Vec::new(),
                discovered_characters: Vec::new(),
            };
        }
        let max_clients = max_multibox_clients.clamp(1, 32);
        let filter_char = monitored_character.trim();
        let restrict_char = !filter_char.is_empty() && !filter_char.eq_ignore_ascii_case("Auto");

        let needs_scan = self
            .last_scan
            .map(|t| t.elapsed() >= Duration::from_secs(4))
            .unwrap_or(true);
        if needs_scan {
            self.last_scan = Some(Instant::now());
            if let Ok(entries) = fs::read_dir(gamelogs_dir) {
                let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                        continue;
                    }
                    if let Ok(meta) = entry.metadata()
                        && let Ok(mt) = meta.modified()
                    {
                        files.push((mt, path));
                    }
                }
                files.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (_, path) in files.into_iter().take(max_clients) {
                    if !self.tailed_gamelogs.contains_key(&path) {
                        if !is_safe_log_file_under(&path, gamelogs_dir) {
                            crate::core::error_handler::log_diagnostic_error(
                                crate::core::error_handler::AuraErrorCode::LogPathBlocked,
                                "CombatLogTailer::poll",
                                &format!("Blocked unsafe gamelog path: {}", path.display()),
                            );
                            continue;
                        }
                        let listener = read_listener_from_log_header(&path);
                        if let Some(ref pilot) = listener
                            && !self
                                .discovered_characters
                                .iter()
                                .any(|c| c.eq_ignore_ascii_case(pilot))
                        {
                            self.discovered_characters.push(pilot.clone());
                        }
                        let mut decoder = IncrementalLogDecoder::new();
                        let initial_offset = if let Ok(mut file) = File::open(&path) {
                            let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                            let (enc, aligned) = detect_file_encoding_and_align(&mut file, len);
                            decoder.set_encoding(enc);
                            aligned
                        } else {
                            0
                        };
                        self.tailed_gamelogs.insert(
                            path.clone(),
                            TailedGamelog {
                                path,
                                listener,
                                offset: initial_offset,
                                last_activity: Instant::now(),
                                decoder,
                            },
                        );
                    }
                }
            }
            // Prune stale gamelogs untouched for > 2 hours
            let now = Instant::now();
            self.tailed_gamelogs
                .retain(|_, tg| now.duration_since(tg.last_activity) < Duration::from_secs(7200));
        }

        let mut events = Vec::new();
        for tg in self.tailed_gamelogs.values_mut() {
            if restrict_char
                && let Some(ref pilot) = tg.listener
                && !pilot.eq_ignore_ascii_case(filter_char)
            {
                continue;
            }
            // Path was canonicalized & verified under gamelogs_dir at registration time;
            // only do a lightweight symlink check here instead of calling fs::canonicalize() twice.
            let Ok(sym_meta) = fs::symlink_metadata(&tg.path) else {
                continue;
            };
            if !sym_meta.is_file() || sym_meta.file_type().is_symlink() {
                continue;
            }
            if let Ok(mut file) = File::open(&tg.path)
                && let Ok(meta) = file.metadata()
            {
                let len = meta.len();
                if len < tg.offset {
                    tg.offset = 0;
                    tg.decoder.reset();
                }
                if len > tg.offset && file.seek(SeekFrom::Start(tg.offset)).is_ok() {
                    let to_read = (len - tg.offset).min(131_072) as usize;
                    let mut buf = vec![0u8; to_read];
                    if let Ok(n) = file.read(&mut buf) {
                        buf.truncate(n);
                        tg.offset += n as u64;
                        tg.last_activity = Instant::now();
                        for line in tg.decoder.feed(&buf) {
                            if let Some(ev) = parse_combat_line(&line) {
                                events.push(ev);
                            }
                        }
                    }
                }
            }
        }

        CombatPollBatch {
            events,
            discovered_characters: self.discovered_characters.clone(),
        }
    }
}

type VolleyDedupKey = (
    String,
    u64,
    String,
    String,
    String,
    DamageType,
    String,
    bool,
);

pub struct CombatService {
    pub volleys: VecDeque<DamageVolley>,
    pub ewar_log: VecDeque<EwarAction>,
    pub repair_log: VecDeque<RepairEvent>,
    pub cap_log: VecDeque<CapEvent>,
    pub destructions: VecDeque<ShipDestruction>,
    pub mining_cycles: VecDeque<MiningCycle>,
    pub event_feed: VecDeque<String>,
    pub structured_feed: VecDeque<CombatFeedRow>,
    pub monitoring_active: bool,
    pub discovered_characters: Vec<String>,
    /// Deduplicated active incoming EWAR keyed by `(attacker, ewar_type)` (15s TTL).
    active_ewar_map: HashMap<(String, String), EwarAction>,
    /// Sliding 2,000-entry volley deduplication cache.
    volley_dedup_set: HashSet<VolleyDedupKey>,
    volley_dedup_order: VecDeque<VolleyDedupKey>,
    /// Lifetime cumulative damage totals & peak 10s DPS surviving ring-buffer eviction.
    lifetime_in_dmg: u64,
    lifetime_out_dmg: u64,
    peak_in_dps: f64,
    peak_out_dps: f64,
    tailer: CombatLogTailer,
}

impl Default for CombatService {
    fn default() -> Self {
        Self::new()
    }
}

impl CombatService {
    pub fn new() -> Self {
        Self {
            volleys: VecDeque::with_capacity(1000),
            ewar_log: VecDeque::with_capacity(200),
            repair_log: VecDeque::with_capacity(400),
            cap_log: VecDeque::with_capacity(400),
            destructions: VecDeque::with_capacity(50),
            mining_cycles: VecDeque::with_capacity(200),
            event_feed: VecDeque::with_capacity(300),
            structured_feed: VecDeque::with_capacity(300),
            monitoring_active: false,
            discovered_characters: Vec::new(),
            active_ewar_map: HashMap::new(),
            volley_dedup_set: HashSet::new(),
            volley_dedup_order: VecDeque::with_capacity(2000),
            lifetime_in_dmg: 0,
            lifetime_out_dmg: 0,
            peak_in_dps: 0.0,
            peak_out_dps: 0.0,
            tailer: CombatLogTailer::new(),
        }
    }

    pub fn clear(&mut self) {
        self.volleys.clear();
        self.ewar_log.clear();
        self.repair_log.clear();
        self.cap_log.clear();
        self.destructions.clear();
        self.event_feed.clear();
        self.structured_feed.clear();
        self.active_ewar_map.clear();
        self.volley_dedup_set.clear();
        self.volley_dedup_order.clear();
        self.lifetime_in_dmg = 0;
        self.lifetime_out_dmg = 0;
        self.peak_in_dps = 0.0;
        self.peak_out_dps = 0.0;
    }

    pub fn clear_mining_ledger(&mut self) {
        self.mining_cycles.clear();
    }

    pub fn mining_ledger_summary(&self) -> MiningLedgerSummary {
        let mut summary = MiningLedgerSummary::default();
        if self.mining_cycles.is_empty() {
            return summary;
        }
        let data = eve_data();
        let mut by_ore: BTreeMap<String, (u64, f64, f64, usize)> = BTreeMap::new();
        let mut earliest = Instant::now();

        for cycle in &self.mining_cycles {
            if cycle.recorded_at < earliest {
                earliest = cycle.recorded_at;
            }
            let unit_isk = data
                .lookup_item_price(&cycle.ore_name)
                .map(|(_, p, _)| p)
                .unwrap_or(0.0);
            let isk = unit_isk * cycle.units as f64;
            summary.total_units += cycle.units;
            summary.total_m3 += cycle.volume_m3;
            summary.total_isk += isk;
            let entry = by_ore
                .entry(cycle.ore_name.clone())
                .or_insert((0, 0.0, 0.0, 0));
            entry.0 += cycle.units;
            entry.1 += cycle.volume_m3;
            entry.2 += isk;
            entry.3 += 1;
        }

        let elapsed_secs = earliest.elapsed().as_secs_f64().max(60.0);
        summary.elapsed_minutes = elapsed_secs / 60.0;
        summary.m3_per_hour = summary.total_m3 / (elapsed_secs / 3600.0);
        summary.isk_per_hour = summary.total_isk / (elapsed_secs / 3600.0);
        summary.by_ore = by_ore
            .into_iter()
            .map(|(ore, (u, m3, isk, cycles))| (ore, u, m3, isk, cycles))
            .collect();
        summary
            .by_ore
            .sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal));
        summary
    }

    pub fn export_session_csv(&self) -> String {
        let mut out = String::from("time,direction,amount,damage_type,actor,ship,weapon,quality\n");
        for v in &self.volleys {
            let dir = if v.is_incoming { "IN" } else { "OUT" };
            let actor = if v.is_incoming {
                &v.attacker
            } else {
                &v.target
            };
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{}\n",
                v.time_str,
                dir,
                v.amount,
                v.damage_type.as_str(),
                actor.replace(',', ";"),
                v.attacker_ship.replace(',', ";"),
                v.weapon.replace(',', ";"),
                v.quality.replace(',', ";"),
            ));
        }
        out
    }

    pub fn ingest_event(&mut self, ev: CombatEvent) {
        match ev {
            CombatEvent::Damage(v) => {
                // Volley deduplication (2,000-entry sliding window)
                let key: VolleyDedupKey = (
                    v.time_str.clone(),
                    v.amount,
                    v.attacker.clone(),
                    v.target.clone(),
                    v.weapon.clone(),
                    v.damage_type,
                    v.quality.clone(),
                    v.is_incoming,
                );
                if !self.volley_dedup_set.insert(key.clone()) {
                    return;
                }
                self.volley_dedup_order.push_back(key);
                while self.volley_dedup_order.len() > 2000 {
                    if let Some(old) = self.volley_dedup_order.pop_front() {
                        self.volley_dedup_set.remove(&old);
                    }
                }

                if v.is_incoming {
                    self.lifetime_in_dmg = self.lifetime_in_dmg.saturating_add(v.amount);
                } else {
                    self.lifetime_out_dmg = self.lifetime_out_dmg.saturating_add(v.amount);
                }

                let dir = if v.is_incoming { "IN" } else { "OUT" };
                let actor = if v.is_incoming {
                    &v.attacker
                } else {
                    &v.target
                };
                let time_short = v
                    .time_str
                    .split_whitespace()
                    .last()
                    .unwrap_or(&v.time_str)
                    .to_string();
                self.push_feed(
                    format!(
                        "[{}] {:3} {:>5} ({}) {} — {} ({})",
                        v.time_str,
                        dir,
                        v.amount,
                        v.damage_type.as_str(),
                        actor,
                        v.weapon,
                        v.quality
                    ),
                    CombatFeedRow {
                        time_str: time_short,
                        direction: dir.to_string(),
                        amount: v.amount.to_string(),
                        source: if v.attacker_ship.is_empty() {
                            actor.clone()
                        } else {
                            format!("{} [{}]", actor, v.attacker_ship)
                        },
                        weapon: v.weapon.clone(),
                        kind: v.damage_type.as_str().to_string(),
                        quality: v.quality.clone(),
                        is_incoming: v.is_incoming,
                        is_ewar: false,
                        is_repair: false,
                    },
                );
                self.volleys.push_back(v);
                while self.volleys.len() > 2000 {
                    self.volleys.pop_front();
                }

                // Update Peak 10s DPS snapshot
                let m = self.metrics();
                if m.in_dps_10s > self.peak_in_dps {
                    self.peak_in_dps = m.in_dps_10s;
                }
                if m.out_dps_10s > self.peak_out_dps {
                    self.peak_out_dps = m.out_dps_10s;
                }
            }
            CombatEvent::Ewar(e) => {
                let dir = if e.is_incoming { "EWAR IN" } else { "EWAR OUT" };
                let time_short = e
                    .time_str
                    .split_whitespace()
                    .last()
                    .unwrap_or(&e.time_str)
                    .to_string();
                self.push_feed(
                    format!("[{}] {} [{}]: {}", e.time_str, dir, e.ewar_type, e.detail),
                    CombatFeedRow {
                        time_str: time_short,
                        direction: dir.to_string(),
                        amount: e.intensity.clone(),
                        source: if e.attacker_ship.is_empty() {
                            e.attacker.clone()
                        } else {
                            format!("{} [{}]", e.attacker, e.attacker_ship)
                        },
                        weapon: e.ewar_type.clone(),
                        kind: "EWAR".to_string(),
                        quality: e.target.clone(),
                        is_incoming: e.is_incoming,
                        is_ewar: true,
                        is_repair: false,
                    },
                );
                if e.is_incoming {
                    self.active_ewar_map
                        .insert((e.attacker.clone(), e.ewar_type.clone()), e.clone());
                }
                self.ewar_log.push_back(e);
                while self.ewar_log.len() > 200 {
                    self.ewar_log.pop_front();
                }
            }
            CombatEvent::Repair(r) => {
                let dir = if r.is_incoming { "REP IN" } else { "REP OUT" };
                let time_short = r
                    .time_str
                    .split_whitespace()
                    .last()
                    .unwrap_or(&r.time_str)
                    .to_string();
                self.push_feed(
                    format!(
                        "[{}] {} +{} {} ({})",
                        r.time_str, dir, r.amount_hp, r.layer, r.actor
                    ),
                    CombatFeedRow {
                        time_str: time_short,
                        direction: dir.to_string(),
                        amount: format!("+{}", r.amount_hp),
                        source: r.actor.clone(),
                        weapon: r.layer.clone(),
                        kind: "REP".to_string(),
                        quality: "Boost".to_string(),
                        is_incoming: r.is_incoming,
                        is_ewar: false,
                        is_repair: true,
                    },
                );
                self.repair_log.push_back(r);
                while self.repair_log.len() > 600 {
                    self.repair_log.pop_front();
                }
            }
            CombatEvent::Cap(c) => {
                let dir = if c.is_incoming { "CAP IN" } else { "CAP OUT" };
                let time_short = c
                    .time_str
                    .split_whitespace()
                    .last()
                    .unwrap_or(&c.time_str)
                    .to_string();
                self.push_feed(
                    format!(
                        "[{}] {} {} GJ {} ({})",
                        c.time_str, dir, c.amount_gj, c.kind, c.actor
                    ),
                    CombatFeedRow {
                        time_str: time_short,
                        direction: dir.to_string(),
                        amount: format!("{} GJ", c.amount_gj),
                        source: if c.actor_ship.is_empty() {
                            c.actor.clone()
                        } else {
                            format!("{} [{}]", c.actor, c.actor_ship)
                        },
                        weapon: c.kind.clone(),
                        kind: "CAP".to_string(),
                        quality: if c.is_incoming { "Hostile" } else { "Outgoing" }.to_string(),
                        is_incoming: c.is_incoming,
                        is_ewar: c.is_incoming,
                        is_repair: false,
                    },
                );
                // Dual-route incoming GJ neut/drain into Active EWAR table as well
                if c.is_incoming && (c.kind == "NEUTRALIZED" || c.kind == "DRAINED") {
                    let ewar_type = if c.kind == "NEUTRALIZED" {
                        "NEUT".to_string()
                    } else {
                        "NOS".to_string()
                    };
                    let ewar_ev = EwarAction {
                        recorded_at: c.recorded_at,
                        event_ts_secs: c.event_ts_secs,
                        time_str: c.time_str.clone(),
                        ewar_type: ewar_type.clone(),
                        attacker: c.actor.clone(),
                        attacker_ship: c.actor_ship.clone(),
                        target: "You".to_string(),
                        intensity: format!("{} GJ", c.amount_gj),
                        is_incoming: true,
                        detail: format!("{} GJ {} from {}", c.amount_gj, c.kind, c.actor),
                    };
                    self.active_ewar_map
                        .insert((c.actor.clone(), ewar_type), ewar_ev.clone());
                    self.ewar_log.push_back(ewar_ev);
                    while self.ewar_log.len() > 200 {
                        self.ewar_log.pop_front();
                    }
                }
                self.cap_log.push_back(c);
                while self.cap_log.len() > 600 {
                    self.cap_log.pop_front();
                }
            }
            CombatEvent::Destruction(d) => {
                let time_short = d
                    .time_str
                    .split_whitespace()
                    .last()
                    .unwrap_or(&d.time_str)
                    .to_string();
                self.push_feed(
                    format!("[{}] DESTROYED: {}'s {}", d.time_str, d.victim, d.ship),
                    CombatFeedRow {
                        time_str: time_short,
                        direction: if d.is_self { "LOSS" } else { "KILL" }.to_string(),
                        amount: "DESTROYED".to_string(),
                        source: d.victim.clone(),
                        weapon: d.ship.clone(),
                        kind: "KILL".to_string(),
                        quality: "-".to_string(),
                        is_incoming: d.is_self,
                        is_ewar: false,
                        is_repair: false,
                    },
                );
                self.destructions.push_back(d);
                while self.destructions.len() > 50 {
                    self.destructions.pop_front();
                }
            }
            CombatEvent::Mining(m) => {
                let time_short = m
                    .time_str
                    .split_whitespace()
                    .last()
                    .unwrap_or(&m.time_str)
                    .to_string();
                self.push_feed(
                    format!(
                        "[{}] MINED: {} units {} ({:.1} m³)",
                        m.time_str, m.units, m.ore_name, m.volume_m3
                    ),
                    CombatFeedRow {
                        time_str: time_short,
                        direction: "MINE".to_string(),
                        amount: format!("{}", m.units),
                        source: m.ore_name.clone(),
                        weapon: format!("{:.1} m³", m.volume_m3),
                        kind: "ORE".to_string(),
                        quality: "-".to_string(),
                        is_incoming: false,
                        is_ewar: false,
                        is_repair: true,
                    },
                );
                self.mining_cycles.push_back(m);
                while self.mining_cycles.len() > 1000 {
                    self.mining_cycles.pop_front();
                }
            }
        }
    }

    fn push_feed(&mut self, msg: String, row: CombatFeedRow) {
        self.event_feed.push_front(msg);
        while self.event_feed.len() > 250 {
            self.event_feed.pop_back();
        }
        self.structured_feed.push_front(row);
        while self.structured_feed.len() > 250 {
            self.structured_feed.pop_back();
        }
    }

    pub fn ingest_text_block(&mut self, text: &str) -> usize {
        let mut count = 0;
        for line in text.lines() {
            if let Some(ev) = parse_combat_line(line) {
                self.ingest_event(ev);
                count += 1;
            }
        }
        count
    }

    /// Compute rolling DPS, Peak DPS, lifetime totals, damage profiles, Top Attackers,
    /// and live 15s Active EWAR rows using EVE UTC timestamps for accurate windowing.
    pub fn metrics(&self) -> CombatMetrics {
        let now = Instant::now();
        let mut m = CombatMetrics {
            dps_series_in: vec![0.0f32; 30],
            dps_series_out: vec![0.0f32; 30],
            peak_in_dps: self.peak_in_dps,
            peak_out_dps: self.peak_out_dps,
            total_in_dmg: self.lifetime_in_dmg,
            total_out_dmg: self.lifetime_out_dmg,
            ..Default::default()
        };

        // Determine reference clock for EVE UTC timestamps:
        // If the most recent volley was recorded within the last 60s of wall clock,
        // anchor to max(latest_event_ts) + wall_elapsed_since_latest so both live
        // streams AND pasted historical logs compute exact 10s/30s/60s windows!
        let ref_ts: f64 = self
            .volleys
            .back()
            .map(|last| last.event_ts_secs + now.duration_since(last.recorded_at).as_secs_f64())
            .unwrap_or_else(|| Utc::now().timestamp() as f64);

        let mut in_by_type: HashMap<DamageType, u64> = HashMap::new();
        let mut out_by_type: HashMap<DamageType, u64> = HashMap::new();
        let mut total_in_for_profile: u64 = 0;
        let mut total_out_for_profile: u64 = 0;
        let mut attacker_map: HashMap<String, (String, String, u64, u64)> = HashMap::new();

        for v in &self.volleys {
            let age = (ref_ts - v.event_ts_secs).max(0.0);
            let bucket = if age < 60.0 {
                Some((29usize).saturating_sub((age / 2.0) as usize))
            } else {
                None
            };
            if v.is_incoming {
                if age <= 10.0 {
                    m.in_dps_10s += v.amount as f64;
                }
                if age <= 30.0 {
                    m.in_dps_30s += v.amount as f64;
                }
                if age <= 60.0 {
                    m.in_dps_60s += v.amount as f64;
                    *in_by_type.entry(v.damage_type).or_insert(0) += v.amount;
                    total_in_for_profile += v.amount;
                }
                if let Some(b) = bucket {
                    m.dps_series_in[b] += (v.amount as f32) / 2.0;
                }
                let entry = attacker_map
                    .entry(v.attacker.clone())
                    .or_insert_with(|| (v.attacker_ship.clone(), v.weapon.clone(), 0, 0));
                if entry.0.is_empty() && !v.attacker_ship.is_empty() {
                    entry.0 = v.attacker_ship.clone();
                }
                entry.2 += v.amount;
                if age <= 60.0 {
                    entry.3 += v.amount;
                }
            } else {
                if age <= 10.0 {
                    m.out_dps_10s += v.amount as f64;
                }
                if age <= 30.0 {
                    m.out_dps_30s += v.amount as f64;
                }
                if age <= 60.0 {
                    m.out_dps_60s += v.amount as f64;
                    *out_by_type.entry(v.damage_type).or_insert(0) += v.amount;
                    total_out_for_profile += v.amount;
                }
                if let Some(b) = bucket {
                    m.dps_series_out[b] += (v.amount as f32) / 2.0;
                }
            }
        }

        for r in &self.repair_log {
            if now.duration_since(r.recorded_at).as_secs_f64() <= 10.0 {
                if r.is_incoming {
                    m.in_rep_10s += r.amount_hp as f64;
                } else {
                    m.out_rep_10s += r.amount_hp as f64;
                }
            }
        }
        for c in &self.cap_log {
            if now.duration_since(c.recorded_at).as_secs_f64() <= 10.0 {
                if c.is_incoming {
                    m.in_neut_10s += c.amount_gj as f64;
                } else {
                    m.out_neut_10s += c.amount_gj as f64;
                }
            }
        }

        m.in_dps_10s /= 10.0;
        m.in_dps_30s /= 30.0;
        m.in_dps_60s /= 60.0;
        m.out_dps_10s /= 10.0;
        m.out_dps_30s /= 30.0;
        m.out_dps_60s /= 60.0;
        m.in_rep_10s /= 10.0;
        m.out_rep_10s /= 10.0;
        m.in_neut_10s /= 10.0;
        m.out_neut_10s /= 10.0;
        m.peak_in_dps = m.peak_in_dps.max(m.in_dps_10s);
        m.peak_out_dps = m.peak_out_dps.max(m.out_dps_10s);

        if total_in_for_profile > 0 {
            let t = total_in_for_profile as f32;
            m.em_pct = *in_by_type.get(&DamageType::Em).unwrap_or(&0) as f32 / t;
            m.thermal_pct = *in_by_type.get(&DamageType::Thermal).unwrap_or(&0) as f32 / t;
            m.kinetic_pct = *in_by_type.get(&DamageType::Kinetic).unwrap_or(&0) as f32 / t;
            m.explosive_pct = *in_by_type.get(&DamageType::Explosive).unwrap_or(&0) as f32 / t;
        }
        if total_out_for_profile > 0 {
            let t = total_out_for_profile as f32;
            m.out_em_pct = *out_by_type.get(&DamageType::Em).unwrap_or(&0) as f32 / t;
            m.out_thermal_pct = *out_by_type.get(&DamageType::Thermal).unwrap_or(&0) as f32 / t;
            m.out_kinetic_pct = *out_by_type.get(&DamageType::Kinetic).unwrap_or(&0) as f32 / t;
            m.out_explosive_pct = *out_by_type.get(&DamageType::Explosive).unwrap_or(&0) as f32 / t;
        }

        let mut attackers: Vec<AttackerThreat> = attacker_map
            .into_iter()
            .map(
                |(attacker, (ship, weapon, total_dmg, dmg_60s))| AttackerThreat {
                    attacker,
                    ship,
                    weapon,
                    total_dmg,
                    dps_60s: dmg_60s as f64 / 60.0,
                },
            )
            .collect();
        attackers.sort_by_key(|a| std::cmp::Reverse(a.total_dmg));
        attackers.truncate(12);
        m.top_attackers = attackers;

        // Live 15s Active Incoming EWAR rows (deduplicated per attacker + ewar_type)
        let mut active_rows = Vec::new();
        for e in self.active_ewar_map.values() {
            let age = now.duration_since(e.recorded_at);
            if age <= Duration::from_secs(15) && e.is_incoming {
                if !m.active_incoming_ewar.contains(&e.ewar_type) {
                    m.active_incoming_ewar.push(e.ewar_type.clone());
                }
                active_rows.push(ActiveEwarRow {
                    attacker: e.attacker.clone(),
                    ship: e.attacker_ship.clone(),
                    ewar_type: e.ewar_type.clone(),
                    intensity: e.intensity.clone(),
                    age_secs: age.as_secs(),
                });
            }
        }
        active_rows.sort_by_key(|r| r.age_secs);
        m.active_ewar_rows = active_rows;
        m.is_engaged = m.in_dps_10s > 0.0 || m.out_dps_10s > 0.0 || !m.active_ewar_rows.is_empty();

        m
    }

    /// Apply a batch produced by `CombatLogTailer` (either from a background worker
    /// thread or synchronously via `poll_gamelogs`) onto in-memory combat state.
    pub fn apply_poll_batch(&mut self, batch: CombatPollBatch) {
        let now = Instant::now();
        self.active_ewar_map
            .retain(|_, e| now.duration_since(e.recorded_at) <= Duration::from_secs(20));
        for pilot in batch.discovered_characters {
            if !self
                .discovered_characters
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&pilot))
            {
                self.discovered_characters.push(pilot);
            }
        }
        for ev in batch.events {
            self.ingest_event(ev);
        }
    }

    pub fn poll_gamelogs(
        &mut self,
        gamelogs_dir: &Path,
        monitored_character: &str,
        max_multibox_clients: usize,
    ) {
        if !self.monitoring_active {
            return;
        }
        let batch = self
            .tailer
            .poll(gamelogs_dir, monitored_character, max_multibox_clients);
        self.apply_poll_batch(batch);
    }
}
