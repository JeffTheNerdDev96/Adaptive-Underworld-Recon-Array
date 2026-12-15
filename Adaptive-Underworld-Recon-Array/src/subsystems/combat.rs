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

use crate::core::eve_data::market_data;
use crate::core::fast_hash::{FxHashMap, FxHashSet};
use crate::core::input_safety::{
    IncrementalLogDecoder, MAX_SAFE_LOG_BYTES, detect_file_encoding_and_align,
    is_safe_log_file_under, is_safe_log_file_under_canonical, parse_float_safe, parse_int_eu_safe,
};
use crate::subsystems::intel::{read_listener_from_log_header, scan_txt_logs_by_mtime};
use chrono::{NaiveDate, NaiveDateTime, Utc};
use regex::Regex;
use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, VecDeque};
use std::fs::{self, File};
use std::hash::Hasher;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// Elemental damage channel used by EVE Online weapons and resistances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DamageType {
    Em,
    Thermal,
    Kinetic,
    Explosive,
}

impl DamageType {
    /// Return the canonical display label for this damage type.
    pub fn as_str(&self) -> &'static str {
        match self {
            DamageType::Em => "EM",
            DamageType::Thermal => "Thermal",
            DamageType::Kinetic => "Kinetic",
            DamageType::Explosive => "Explosive",
        }
    }

    /// Parse an explicit damage-type token from a gamelog segment (e.g. `"EM"`, `"Thermal"`).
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

/// Single parsed incoming or outgoing damage volley from an EVE gamelog.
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

/// Single parsed electronic warfare (EWAR) action from an EVE gamelog.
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

/// Deduplicated active incoming EWAR entry displayed in the threat HUD.
#[derive(Debug, Clone)]
pub struct ActiveEwarRow {
    pub attacker: String,
    pub ship: String,
    pub ewar_type: String,
    pub intensity: String,
    pub age_secs: u64,
}

/// Parsed ship destruction (kill or loss) event.
#[derive(Debug, Clone)]
pub struct ShipDestruction {
    pub recorded_at: Instant,
    pub time_str: String,
    pub victim: String,
    pub ship: String,
    pub is_self: bool,
}

/// Parsed ore mining cycle event with estimated volume in cubic meters.
#[derive(Debug, Clone)]
pub struct MiningCycle {
    pub recorded_at: Instant,
    pub time_str: String,
    pub ore_name: String,
    pub units: u64,
    pub volume_m3: f64,
}

/// Parsed shield, armor, or hull repair/boost event.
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

/// Parsed capacitor warfare (neutralizer, nosferatu, or cap transfer) event in GJ.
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

/// Structured 7-column row rendered in the live combat feed table.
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

/// Typed domain event parsed from a single EVE Online gamelog line.
#[derive(Debug, Clone)]
pub enum CombatEvent {
    Damage(DamageVolley),
    Ewar(EwarAction),
    Repair(RepairEvent),
    Cap(CapEvent),
    Destruction(ShipDestruction),
    Mining(MiningCycle),
}

/// Compiled static regular expressions shared across all combat log parsing calls.
struct CombatRegexes {
    html: Regex,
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

/// Lazily initialize and return the compiled combat log regex set.
fn re() -> &'static CombatRegexes {
    COMBAT_RE.get_or_init(|| CombatRegexes {
        html: Regex::new(r"<[^>]+>").expect("valid static regex"),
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

/// Case-insensitive ASCII substring search against a pre-lowercased needle.
#[inline]
fn contains_ascii_icase(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.len() < needle_lower.len() {
        return false;
    }
    haystack
        .windows(needle_lower.len())
        .any(|w| w.eq_ignore_ascii_case(needle_lower))
}

/// Check whether `word_lower` appears in `haystack` delimited by non-alphanumeric ASCII boundaries.
#[inline]
fn contains_word_ascii(haystack: &str, word_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let wb = word_lower.as_bytes();
    if wb.is_empty() || hb.len() < wb.len() {
        return false;
    }
    let mut start = 0usize;
    while let Some(rel) = haystack[start..].find(word_lower) {
        let pos = start + rel;
        let left_ok = pos == 0 || !hb[pos - 1].is_ascii_alphanumeric();
        let right = pos + wb.len();
        let right_ok = right >= hb.len() || !hb[right].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

/// Return the approximate volume (m³ per unit) for an EVE Online ore name.
fn ore_unit_volume(name: &str) -> f64 {
    let nb = name.as_bytes();
    const TABLE: &[(&[u8], f64)] = &[
        (b"dark ochre", 8.0),
        (b"veldspar", 0.1),
        (b"scordite", 0.15),
        (b"pyroxeres", 0.3),
        (b"plagioclase", 0.35),
        (b"omber", 0.6),
        (b"kernite", 1.2),
        (b"jaspet", 2.0),
        (b"hemorphite", 3.0),
        (b"hedbergite", 3.0),
        (b"gneiss", 5.0),
        (b"ochre", 8.0),
        (b"spodumain", 16.0),
        (b"crokite", 16.0),
        (b"bistot", 16.0),
        (b"arkonor", 16.0),
        (b"mercoxit", 40.0),
    ];
    for &(k, v) in TABLE {
        if contains_ascii_icase(nb, k) {
            return v;
        }
    }
    0.1
}

/// Parse exactly two ASCII decimal digits into a `u32`.
#[inline]
fn parse_2_digits(b: &[u8]) -> Option<u32> {
    if b.len() != 2 || !b[0].is_ascii_digit() || !b[1].is_ascii_digit() {
        return None;
    }
    Some(u32::from(b[0] - b'0') * 10 + u32::from(b[1] - b'0'))
}

/// Parse exactly four ASCII decimal digits into an `i32`.
#[inline]
fn parse_4_digits(b: &[u8]) -> Option<i32> {
    if b.len() != 4 || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(
        i32::from(b[0] - b'0') * 1000
            + i32::from(b[1] - b'0') * 100
            + i32::from(b[2] - b'0') * 10
            + i32::from(b[3] - b'0'),
    )
}

/// Fast-path parser for standard 19-byte `YYYY.MM.DD HH:MM:SS` EVE timestamps.
fn parse_eve_timestamp_fast(tb: &[u8]) -> Option<f64> {
    let y = parse_4_digits(&tb[0..4])?;
    let mo = parse_2_digits(&tb[5..7])?;
    let d = parse_2_digits(&tb[8..10])?;
    let h = parse_2_digits(&tb[11..13])?;
    let mi = parse_2_digits(&tb[14..16])?;
    let s = parse_2_digits(&tb[17..19])?;
    let ts = NaiveDate::from_ymd_opt(y, mo, d)
        .and_then(|date| date.and_hms_opt(h, mi, s))
        .map(|dt| dt.and_utc().timestamp() as f64)
        .unwrap_or_else(|| Utc::now().timestamp() as f64);
    Some(ts)
}

/// Fallback parser for EVE timestamps with multiple whitespace characters between date and time.
fn parse_eve_timestamp_flexible(time_str: &str, tb: &[u8]) -> Option<f64> {
    if tb.len() < 19 || tb[4] != b'.' || tb[7] != b'.' {
        return None;
    }
    let _ = parse_4_digits(&tb[0..4])?;
    let _ = parse_2_digits(&tb[5..7])?;
    let _ = parse_2_digits(&tb[8..10])?;
    let mut pos = 10usize;
    let mut ws_count = 0usize;
    while pos < tb.len() && tb[pos].is_ascii_whitespace() {
        pos += 1;
        ws_count += 1;
    }
    if ws_count == 0 || tb.len() - pos != 8 || tb[pos + 2] != b':' || tb[pos + 5] != b':' {
        return None;
    }
    let _ = parse_2_digits(&tb[pos..pos + 2])?;
    let _ = parse_2_digits(&tb[pos + 3..pos + 5])?;
    let _ = parse_2_digits(&tb[pos + 6..pos + 8])?;
    let ts = NaiveDateTime::parse_from_str(time_str, "%Y.%m.%d %H:%M:%S")
        .map(|ndt| ndt.and_utc().timestamp() as f64)
        .unwrap_or_else(|_| Utc::now().timestamp() as f64);
    Some(ts)
}

/// Split an optional `(channel)` prefix from the remainder of a gamelog line.
fn split_channel_and_body(after: &str) -> (&str, &str) {
    if let Some(rest) = after.strip_prefix('(')
        && let Some(close_paren) = rest.find(')')
        && close_paren > 0
    {
        return (&rest[..close_paren], rest[close_paren + 1..].trim_start());
    }
    ("", after)
}

/// Fast ASCII byte parser for `[ YYYY.MM.DD HH:MM:SS ] (channel) body` lines.
fn parse_ts_channel_body(trimmed: &str) -> Option<(&str, f64, &str, &str)> {
    if !trimmed.starts_with('[') {
        return None;
    }
    let close_bracket = trimmed[1..].find(']')?;
    let time_str = trimmed[1..1 + close_bracket].trim();
    let tb = time_str.as_bytes();

    let is_standard_ts = tb.len() == 19
        && tb[4] == b'.'
        && tb[7] == b'.'
        && tb[10] == b' '
        && tb[13] == b':'
        && tb[16] == b':';
    let event_ts_secs = if is_standard_ts {
        parse_eve_timestamp_fast(tb)?
    } else {
        parse_eve_timestamp_flexible(time_str, tb)?
    };

    let after = trimmed[1 + close_bracket + 1..].trim_start();
    let (channel_raw, body_raw) = split_channel_and_body(after);
    Some((time_str, event_ts_secs, channel_raw, body_raw))
}

/// Split `"Pilot [Ship]"` into `(actor, ship)`, stripping trailing punctuation.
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

/// Infer the likely `DamageType` from a weapon or ammo name using keyword tables.
pub fn infer_damage_type(weapon: &str) -> DamageType {
    let wb = weapon.as_bytes();
    if EM_KW.iter().any(|k| contains_ascii_icase(wb, k.as_bytes())) {
        DamageType::Em
    } else if THERMAL_KW
        .iter()
        .any(|k| contains_ascii_icase(wb, k.as_bytes()))
    {
        DamageType::Thermal
    } else if EXPLOSIVE_KW
        .iter()
        .any(|k| contains_ascii_icase(wb, k.as_bytes()))
    {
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

/// Shared parsed-line context passed to category-specific gamelog event parsers.
struct ParsedLineCtx<'a> {
    rx: &'a CombatRegexes,
    channel: &'a str,
    body: &'a str,
    body_low: &'a str,
    time_str: &'a str,
    event_ts_secs: f64,
    now: Instant,
}

/// Attempt to parse an ore mining cycle event from the gamelog line context.
fn parse_mining_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if ctx.channel != "mining" && !ctx.body_low.contains("mined") {
        return None;
    }
    let m = ctx
        .rx
        .mined_1
        .captures(ctx.body)
        .or_else(|| ctx.rx.mined_2.captures(ctx.body))?;
    let units = parse_int_eu_safe(&m[1]).filter(|&u| u > 0)?;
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

/// Attempt to parse a ship destruction (kill or loss) event from the gamelog line context.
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

/// Attempt to parse a shield, armor, or hull repair/boost event from the gamelog line context.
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

/// Extract `(actor_raw, is_incoming)` for a capacitor warfare event.
fn extract_cap_actor_and_direction(ctx: &ParsedLineCtx<'_>, rest: &str) -> (String, bool) {
    if let Some(c) = ctx.rx.ewar_from_by.captures(ctx.body) {
        return (
            c[2].trim().to_string(),
            c[1].trim().eq_ignore_ascii_case("you"),
        );
    }
    if let Some(c) = ctx.rx.ewar_to_from.captures(ctx.body) {
        return (
            c[2].trim().to_string(),
            c[1].trim().eq_ignore_ascii_case("you"),
        );
    }
    let inc = ((ctx.body_low.contains(" from ") || ctx.body_low.contains(" by "))
        && !ctx.body_low.contains(" to "))
        || ctx.body_low.contains("from you");
    let cleaned = rest
        .strip_prefix("from ")
        .or_else(|| rest.strip_prefix("to "))
        .or_else(|| rest.strip_prefix("by "))
        .unwrap_or(rest);
    (cleaned.to_string(), inc)
}

/// Attempt to parse a capacitor neutralizer, nosferatu, or transfer event in GJ.
fn parse_cap_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if !ctx.body_low.contains("gj")
        || !(ctx.body_low.contains("neutralized")
            || ctx.body_low.contains("drained")
            || ctx.body_low.contains("transmitted"))
    {
        return None;
    }
    let m = ctx.rx.cap_gj.captures(ctx.body)?;
    let amount_gj = parse_int_eu_safe(&m[1]).filter(|&a| a > 0)?;
    let kind = m[2].trim().to_uppercase();
    let (actor_raw, is_incoming) = extract_cap_actor_and_direction(ctx, m[3].trim());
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

/// Parse a positive finite damage amount from a formatted numeric string.
fn parse_positive_damage_amount(raw: &str) -> Option<u64> {
    let amt_f = parse_float_safe(raw)?;
    if !amt_f.is_finite() || amt_f <= 0.0 {
        return None;
    }
    let amount = amt_f.round() as u64;
    (amount > 0).then_some(amount)
}

/// Parse a `"<amount> to <target/You> - ..."` damage volley capture into a `CombatEvent`.
fn parse_damage_to_event(
    ctx: &ParsedLineCtx<'_>,
    caps: &regex::Captures<'_>,
) -> Option<CombatEvent> {
    let amount = parse_positive_damage_amount(&caps[1])?;
    let parts: Vec<&str> = ctx.rx.dmg_split.split(&caps[2]).collect();
    let first = parts.first().copied().unwrap_or("Unknown").trim();
    let first_low = first.to_ascii_lowercase();

    if first_low == "you" || first_low.starts_with("you from ") {
        let (attacker_raw, trail_start) = if first_low.starts_with("you from ") {
            (first["you from ".len()..].trim(), 1usize)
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

    let (weapon, damage_type, quality) = extract_weapon_type_quality(parts.get(1..).unwrap_or(&[]));
    Some(CombatEvent::Damage(DamageVolley {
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
    }))
}

/// Parse a `"<amount> [damage] from <attacker> - ..."` incoming damage volley capture.
fn parse_damage_from_event(
    ctx: &ParsedLineCtx<'_>,
    caps: &regex::Captures<'_>,
) -> Option<CombatEvent> {
    let amount = parse_positive_damage_amount(&caps[1])?;
    let parts: Vec<&str> = ctx.rx.dmg_split.split(&caps[2]).collect();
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

/// Attempt to parse an incoming or outgoing damage volley from the gamelog line context.
fn parse_damage_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    if ctx.channel != "combat" && !ctx.body_low.contains(" from ") && !ctx.body_low.contains(" to ")
    {
        return None;
    }
    if let Some(m) = ctx.rx.dmg_to.captures(ctx.body) {
        return parse_damage_to_event(ctx, &m);
    }
    let m = ctx.rx.dmg_from.captures(ctx.body)?;
    parse_damage_from_event(ctx, &m)
}

/// Classify a lowercased gamelog body into an EWAR type code and default intensity label.
fn classify_ewar_kind(body_low: &str) -> Option<(&'static str, &'static str)> {
    const SUBSTRING_RULES: &[(&[&str], &str, &str)] = &[
        (&["warp scramble"], "SCRAMBLE", "Scram (-2/+)"),
        (&["warp disrupt"], "DISRUPT", "Point"),
        (&["webif", "stasis web"], "WEB", "-60% Speed"),
        (&["energy neutraliz", "neutralized"], "NEUT", "Cap Neut"),
        (&["nosferatu", "drained"], "NOS", "Cap Drain"),
        (&["target paint"], "PAINT", "+Sig Radius"),
        (&["sensor damp"], "DAMP", "-Lock/Scan"),
    ];
    for &(needles, kind, intensity) in SUBSTRING_RULES {
        if needles.iter().any(|n| body_low.contains(n)) {
            return Some((kind, intensity));
        }
    }
    const ECM_WORDS: &[&str] = &["ecm", "jam", "jammed", "jamming", "jams"];
    if ECM_WORDS.iter().any(|w| contains_word_ascii(body_low, w)) {
        return Some(("ECM", "Target Lock Lost"));
    }
    None
}

/// Extract `(raw_attacker, raw_target)` from an EWAR body using 6 ordered regex patterns.
fn extract_ewar_actors(rx: &CombatRegexes, body: &str) -> (String, String) {
    if let Some(c) = rx.ewar_from_by.captures(body) {
        (c[2].trim().to_string(), c[1].trim().to_string())
    } else if let Some(c) = rx.ewar_by_from.captures(body) {
        (c[1].trim().to_string(), c[2].trim().to_string())
    } else if let Some(c) = rx.ewar_from_to.captures(body) {
        (c[1].trim().to_string(), c[2].trim().to_string())
    } else if let Some(c) = rx.ewar_to_from.captures(body) {
        (c[2].trim().to_string(), c[1].trim().to_string())
    } else if let Some(c) = rx.ewar_attempts.captures(body) {
        (c[1].trim().to_string(), c[2].trim().to_string())
    } else if let Some(c) = rx.ewar_fallback_from.captures(body) {
        (c[1].trim().to_string(), "You".to_string())
    } else {
        ("Hostile".to_string(), "You".to_string())
    }
}

/// Determine whether a parsed EWAR action targets the local pilot.
fn is_incoming_ewar(raw_target: &str, body_low: &str) -> bool {
    raw_target.eq_ignore_ascii_case("you")
        || raw_target.to_ascii_lowercase().contains("your ship")
        || body_low.contains("to you")
        || body_low.contains("on you")
        || (body_low.contains("from ") && !body_low.contains("from you"))
}

/// Attempt to parse an electronic warfare (EWAR) action from the gamelog line context.
fn parse_ewar_event(ctx: &ParsedLineCtx<'_>) -> Option<CombatEvent> {
    let (kind, default_intensity) = classify_ewar_kind(ctx.body_low)?;
    let (raw_attacker, raw_target) = extract_ewar_actors(ctx.rx, ctx.body);
    let is_incoming = is_incoming_ewar(&raw_target, ctx.body_low);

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

/// Normalize a gamelog channel name to lowercase without heap allocation for common ASCII names.
fn normalize_channel_name<'a>(channel_raw: &'a str, stack: &'a mut [u8; 32]) -> Cow<'a, str> {
    const KNOWN_CHANNELS: &[&str] = &["combat", "mining", "bounty", "notify", "none"];
    for &known in KNOWN_CHANNELS {
        if channel_raw.eq_ignore_ascii_case(known) {
            return Cow::Borrowed(known);
        }
    }
    if channel_raw.len() <= stack.len() && channel_raw.is_ascii() {
        for (dst, &src) in stack[..channel_raw.len()]
            .iter_mut()
            .zip(channel_raw.as_bytes())
        {
            *dst = src.to_ascii_lowercase();
        }
        Cow::Borrowed(std::str::from_utf8(&stack[..channel_raw.len()]).unwrap_or(""))
    } else {
        Cow::Owned(channel_raw.to_lowercase())
    }
}

/// Lowercase `input` into `stack` when it fits as ASCII, otherwise allocate a `String`.
fn lowercase_ascii_or_alloc<'a>(input: &'a str, stack: &'a mut [u8; 512]) -> Cow<'a, str> {
    if input.len() <= stack.len() && input.is_ascii() {
        for (dst, &src) in stack[..input.len()].iter_mut().zip(input.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        Cow::Borrowed(std::str::from_utf8(&stack[..input.len()]).unwrap_or(""))
    } else {
        Cow::Owned(input.to_lowercase())
    }
}

/// Parse a single EVE Gamelog line into a typed `CombatEvent`.
///
/// Evaluation order is strictly: Mining -> Destruction -> Repair -> Cap GJ -> Damage -> EWAR
/// so EWAR-named NPCs (e.g. `Sansha's Neutralizer Sentry`) are never hijacked from DPS.
pub fn parse_combat_line(raw_line: &str) -> Option<CombatEvent> {
    let clean_raw: Cow<'_, str> = if raw_line.contains(['\0', '\u{feff}']) {
        Cow::Owned(raw_line.replace(['\0', '\u{feff}'], ""))
    } else {
        Cow::Borrowed(raw_line)
    };
    let trimmed = clean_raw.trim();
    if !trimmed.starts_with('[') {
        return None;
    }

    let (time_str, event_ts_secs, channel_raw, body_raw) = parse_ts_channel_body(trimmed)?;
    let mut ch_stack = [0u8; 32];
    let channel_cow = normalize_channel_name(channel_raw, &mut ch_stack);

    let rx = re();
    let body: Cow<'_, str> = if body_raw.contains('<') {
        Cow::Owned(rx.html.replace_all(body_raw, "").trim().to_string())
    } else {
        Cow::Borrowed(body_raw.trim())
    };
    if body.is_empty() {
        return None;
    }

    let mut low_stack = [0u8; 512];
    let body_low = lowercase_ascii_or_alloc(&body, &mut low_stack);

    let ctx = ParsedLineCtx {
        rx,
        channel: &channel_cow,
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

/// Aggregated damage threat entry for a single hostile attacker.
#[derive(Debug, Clone)]
pub struct AttackerThreat {
    pub attacker: String,
    pub ship: String,
    pub weapon: String,
    pub total_dmg: u64,
    pub dps_60s: f64,
}

/// Aggregated mining session statistics across all recorded ore cycles.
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

/// Snapshot of rolling DPS, repair/cap rates, damage profiles, sparklines, attackers, and active EWAR.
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

/// Per-file tailing state for an active EVE gamelog file.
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

impl CombatPollBatch {
    /// Return `true` when the batch contains neither events nor newly discovered characters.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.discovered_characters.is_empty()
    }
}

/// Stateful filesystem scanner & file tailer for EVE Gamelogs.
/// Designed to run either on a background worker thread (in the desktop UI)
/// or synchronously inside `CombatService::poll_gamelogs` (in tests).
pub struct CombatLogTailer {
    tailed_gamelogs: HashMap<PathBuf, TailedGamelog>,
    last_scan: Option<Instant>,
    last_gamelogs_dir: Option<PathBuf>,
    canon_gamelogs_root: Option<PathBuf>,
    read_buf: Vec<u8>,
    discovered_characters: Vec<String>,
}

impl Default for CombatLogTailer {
    fn default() -> Self {
        Self::new()
    }
}

/// Open a gamelog file, read newly appended bytes, decode lines, and push parsed events.
fn read_and_parse_gamelog(
    tg: &mut TailedGamelog,
    read_buf: &mut Vec<u8>,
    events: &mut Vec<CombatEvent>,
) {
    let Ok(mut file) = File::open(&tg.path) else {
        return;
    };
    let Ok(meta) = file.metadata() else {
        return;
    };
    let len = meta.len();
    if len > MAX_SAFE_LOG_BYTES {
        return;
    }
    if len < tg.offset {
        tg.offset = 0;
        tg.decoder.reset();
    }
    if len <= tg.offset || file.seek(SeekFrom::Start(tg.offset)).is_err() {
        return;
    }
    let to_read = (len - tg.offset).min(131_072) as usize;
    read_buf.resize(to_read, 0);
    let Ok(n) = file.read(&mut read_buf[..to_read]) else {
        return;
    };
    if n == 0 {
        return;
    }
    tg.offset += n as u64;
    tg.last_activity = Instant::now();
    for line in tg.decoder.feed(&read_buf[..n]) {
        if let Some(ev) = parse_combat_line(&line) {
            events.push(ev);
        }
    }
}

/// Stat a single tailed gamelog, handle truncation/filtering, and ingest any newly appended lines.
fn tail_single_gamelog(
    tg: &mut TailedGamelog,
    read_buf: &mut Vec<u8>,
    filter_char: &str,
    restrict_char: bool,
    events: &mut Vec<CombatEvent>,
) {
    if restrict_char
        && let Some(ref pilot) = tg.listener
        && !pilot.eq_ignore_ascii_case(filter_char)
    {
        return;
    }
    // Stat before opening: skip File::open completely when unchanged.
    let Ok(sym_meta) = fs::symlink_metadata(&tg.path) else {
        return;
    };
    if !sym_meta.is_file() || sym_meta.file_type().is_symlink() {
        return;
    }
    let stat_len = sym_meta.len();
    if stat_len > MAX_SAFE_LOG_BYTES {
        return;
    }
    if stat_len < tg.offset {
        tg.offset = 0;
        tg.decoder.reset();
    }
    if stat_len == tg.offset {
        return;
    }
    read_and_parse_gamelog(tg, read_buf, events);
}

impl CombatLogTailer {
    /// Create a new empty `CombatLogTailer` with a pre-allocated 128 KiB read buffer.
    pub fn new() -> Self {
        Self {
            tailed_gamelogs: HashMap::new(),
            last_scan: None,
            last_gamelogs_dir: None,
            canon_gamelogs_root: None,
            read_buf: Vec::with_capacity(131_072),
            discovered_characters: Vec::new(),
        }
    }

    /// Synchronize tracked gamelog state when the configured gamelogs directory changes.
    fn ensure_gamelogs_dir(&mut self, gamelogs_dir: &Path) {
        if self.last_gamelogs_dir.as_deref() != Some(gamelogs_dir) {
            self.tailed_gamelogs.clear();
            self.last_scan = None;
            self.last_gamelogs_dir = Some(gamelogs_dir.to_path_buf());
            self.canon_gamelogs_root = fs::canonicalize(gamelogs_dir).ok();
        } else if self.canon_gamelogs_root.is_none() {
            self.canon_gamelogs_root = fs::canonicalize(gamelogs_dir).ok();
        }
    }

    /// Validate and register a newly discovered gamelog file for incremental tailing.
    fn register_gamelog(
        &mut self,
        gamelogs_dir: &Path,
        path: &Path,
        new_discovered: &mut Vec<String>,
    ) {
        if self.tailed_gamelogs.contains_key(path) {
            return;
        }
        let safe = match self.canon_gamelogs_root.as_deref() {
            Some(cr) => is_safe_log_file_under_canonical(path, cr),
            None => is_safe_log_file_under(path, gamelogs_dir),
        };
        if !safe {
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::LogPathBlocked,
                "CombatLogTailer::poll",
                &format!("Blocked unsafe gamelog path: {}", path.display()),
            );
            return;
        }
        // Retry on transient File::open failure instead of registering offset = 0
        let Ok(mut file) = File::open(path) else {
            return;
        };
        let Ok(meta) = file.metadata() else {
            return;
        };
        let len = meta.len();
        if len > MAX_SAFE_LOG_BYTES {
            return;
        }
        let listener = read_listener_from_log_header(path);
        if let Some(ref pilot) = listener
            && !self
                .discovered_characters
                .iter()
                .any(|c| c.eq_ignore_ascii_case(pilot))
        {
            self.discovered_characters.push(pilot.clone());
            new_discovered.push(pilot.clone());
        }
        let mut decoder = IncrementalLogDecoder::new();
        let (enc, aligned) = detect_file_encoding_and_align(&mut file, len);
        decoder.set_encoding(enc);
        self.tailed_gamelogs.insert(
            path.to_path_buf(),
            TailedGamelog {
                path: path.to_path_buf(),
                listener,
                offset: aligned,
                last_activity: Instant::now(),
                decoder,
            },
        );
    }

    /// Periodically scan `gamelogs_dir` for new log files and prune stale handles (> 30 min idle).
    fn discover_gamelogs(
        &mut self,
        gamelogs_dir: &Path,
        shared_entries: Option<&[(SystemTime, PathBuf)]>,
        max_clients: usize,
    ) -> Vec<String> {
        let mut new_discovered = Vec::new();
        let needs_scan = self
            .last_scan
            .map(|t| t.elapsed() >= Duration::from_secs(4))
            .unwrap_or(true);
        if !needs_scan {
            return new_discovered;
        }
        self.last_scan = Some(Instant::now());
        let owned_files;
        let files: Option<&[(SystemTime, PathBuf)]> = if let Some(shared) = shared_entries {
            Some(shared)
        } else if let Ok(list) = scan_txt_logs_by_mtime(gamelogs_dir) {
            owned_files = list;
            Some(&owned_files)
        } else {
            None
        };
        if let Some(files) = files {
            for (_, path) in files.iter().take(max_clients) {
                self.register_gamelog(gamelogs_dir, path, &mut new_discovered);
            }
        }
        let now = Instant::now();
        self.tailed_gamelogs
            .retain(|_, tg| now.duration_since(tg.last_activity) < Duration::from_secs(1800));
        new_discovered
    }

    /// Scan `gamelogs_dir` and tail active gamelogs, returning newly parsed events and pilots.
    pub fn poll(
        &mut self,
        gamelogs_dir: &Path,
        monitored_character: &str,
        max_multibox_clients: usize,
    ) -> CombatPollBatch {
        self.poll_with_entries(
            gamelogs_dir,
            None,
            monitored_character,
            max_multibox_clients,
        )
    }

    /// Poll using optional pre-scanned `Gamelogs/` directory entries (sorted newest-first).
    pub fn poll_with_entries(
        &mut self,
        gamelogs_dir: &Path,
        shared_entries: Option<&[(SystemTime, PathBuf)]>,
        monitored_character: &str,
        max_multibox_clients: usize,
    ) -> CombatPollBatch {
        if !gamelogs_dir.is_dir() {
            return CombatPollBatch {
                events: Vec::new(),
                discovered_characters: Vec::new(),
            };
        }
        self.ensure_gamelogs_dir(gamelogs_dir);

        let max_clients = max_multibox_clients.clamp(1, 32);
        let filter_char = monitored_character.trim();
        let restrict_char = !filter_char.is_empty() && !filter_char.eq_ignore_ascii_case("Auto");
        let new_discovered_characters =
            self.discover_gamelogs(gamelogs_dir, shared_entries, max_clients);

        let mut events = Vec::new();
        let CombatLogTailer {
            tailed_gamelogs,
            read_buf,
            ..
        } = self;

        for tg in tailed_gamelogs.values_mut() {
            tail_single_gamelog(tg, read_buf, filter_char, restrict_char, &mut events);
        }

        CombatPollBatch {
            events,
            discovered_characters: new_discovered_characters,
        }
    }
}

/// Compact dual-hash fingerprint used to deduplicate damage volleys without heap allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct VolleyFingerprint {
    h1: u64,
    h2: u64,
    amount: u64,
    is_incoming: bool,
    damage_type: DamageType,
}

/// Compute a 128-bit dual-hash (`FxHash` + FNV-1a) deduplication fingerprint for a `DamageVolley`.
fn volley_fingerprint(v: &DamageVolley) -> VolleyFingerprint {
    let mut fx = crate::core::fast_hash::FxHasher::default();
    let mut fnv: u64 = 0xcbf2_9ce4_8422_2325;
    let feed = |fx: &mut crate::core::fast_hash::FxHasher, fnv: &mut u64, s: &[u8]| {
        fx.write_usize(s.len());
        fx.write(s);
        *fnv ^= s.len() as u64;
        *fnv = fnv.wrapping_mul(0x0100_0000_01b3);
        for &b in s {
            *fnv ^= u64::from(b);
            *fnv = fnv.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(&mut fx, &mut fnv, v.time_str.as_bytes());
    feed(&mut fx, &mut fnv, v.attacker.as_bytes());
    feed(&mut fx, &mut fnv, v.target.as_bytes());
    feed(&mut fx, &mut fnv, v.weapon.as_bytes());
    feed(&mut fx, &mut fnv, v.quality.as_bytes());
    fx.write_u64(v.amount);
    fx.write_u8(u8::from(v.is_incoming));
    fx.write_u8(v.damage_type as u8);
    VolleyFingerprint {
        h1: fx.finish(),
        h2: fnv,
        amount: v.amount,
        is_incoming: v.is_incoming,
        damage_type: v.damage_type,
    }
}

/// Min-heap entry for incremental 10-second sliding-window peak DPS tracking.
#[derive(Debug, Clone, Copy)]
struct WindowVolley {
    ts_secs: f64,
    seq: u64,
    amount: u64,
    is_incoming: bool,
}

impl PartialEq for WindowVolley {
    fn eq(&self, other: &Self) -> bool {
        self.ts_secs.to_bits() == other.ts_secs.to_bits() && self.seq == other.seq
    }
}

impl Eq for WindowVolley {}

impl PartialOrd for WindowVolley {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for WindowVolley {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.ts_secs
            .total_cmp(&other.ts_secs)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

/// Short-lived cache for computed `CombatMetrics` snapshots (250 ms TTL).
#[derive(Default)]
struct MetricsCache {
    dirty: bool,
    computed_at: Option<Instant>,
    value: Arc<CombatMetrics>,
}

/// Short-lived cache for computed `MiningLedgerSummary` snapshots (250 ms TTL).
#[derive(Default)]
struct MiningCache {
    dirty: bool,
    computed_at: Option<Instant>,
    value: MiningLedgerSummary,
}

/// Append a CSV cell to `out`, escaping quotes and neutralizing spreadsheet formula prefixes.
fn push_csv_cell(out: &mut String, raw: &str) {
    let needs_formula_prefix = raw.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let needs_quotes = raw.contains([',', '"', '\n', '\r']);
    if needs_quotes {
        out.push('"');
        if needs_formula_prefix {
            out.push('\'');
        }
        for ch in raw.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        if needs_formula_prefix {
            out.push('\'');
        }
        out.push_str(raw);
    }
}

/// Extract the trailing `HH:MM:SS` portion of a timestamp string for compact feed rows.
fn short_time_str(time_str: &str) -> String {
    time_str
        .split_whitespace()
        .last()
        .unwrap_or(time_str)
        .to_string()
}

/// Format an actor name with an optional `[Ship]` suffix for structured feed rows.
fn format_actor_source(actor: &str, ship: &str) -> String {
    if ship.is_empty() {
        actor.to_string()
    } else {
        format!("{actor} [{ship}]")
    }
}

/// In-memory combat telemetry, EWAR threat tracking, and mining ledger service.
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
    /// Sliding 2,000-entry volley deduplication cache (zero-alloc fingerprints).
    volley_dedup_set: FxHashSet<VolleyFingerprint>,
    volley_dedup_order: VecDeque<VolleyFingerprint>,
    /// Incremental 10s sliding window for O(log W) peak DPS tracking in `ingest_event`.
    window_10s: BinaryHeap<Reverse<WindowVolley>>,
    window_10s_in: u64,
    window_10s_out: u64,
    max_volley_ts: Option<f64>,
    next_volley_seq: u64,
    evicted_window_seqs: FxHashSet<u64>,
    /// Lifetime cumulative damage totals & peak 10s DPS surviving ring-buffer eviction.
    lifetime_in_dmg: u64,
    lifetime_out_dmg: u64,
    peak_in_dps: f64,
    peak_out_dps: f64,
    metrics_cache: RefCell<MetricsCache>,
    mining_cache: RefCell<MiningCache>,
    revision: u64,
    tailer: CombatLogTailer,
}

impl Default for CombatService {
    fn default() -> Self {
        Self::new()
    }
}

impl CombatService {
    /// Create a new `CombatService` with empty ring buffers and inactive monitoring.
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
            volley_dedup_set: FxHashSet::default(),
            volley_dedup_order: VecDeque::with_capacity(2000),
            window_10s: BinaryHeap::with_capacity(256),
            window_10s_in: 0,
            window_10s_out: 0,
            max_volley_ts: None,
            next_volley_seq: 0,
            evicted_window_seqs: FxHashSet::default(),
            lifetime_in_dmg: 0,
            lifetime_out_dmg: 0,
            peak_in_dps: 0.0,
            peak_out_dps: 0.0,
            metrics_cache: RefCell::new(MetricsCache {
                dirty: true,
                ..Default::default()
            }),
            mining_cache: RefCell::new(MiningCache {
                dirty: true,
                ..Default::default()
            }),
            revision: 0,
            tailer: CombatLogTailer::new(),
        }
    }

    /// Return a monotonically increasing revision counter bumped on every state mutation.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Reset all combat logs, rolling windows, lifetime totals, and active EWAR state.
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
        self.window_10s.clear();
        self.window_10s_in = 0;
        self.window_10s_out = 0;
        self.max_volley_ts = None;
        self.next_volley_seq = 0;
        self.evicted_window_seqs.clear();
        self.lifetime_in_dmg = 0;
        self.lifetime_out_dmg = 0;
        self.peak_in_dps = 0.0;
        self.peak_out_dps = 0.0;
        self.metrics_cache.borrow_mut().dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Clear all recorded mining cycles and invalidate the cached mining ledger summary.
    pub fn clear_mining_ledger(&mut self) {
        self.mining_cycles.clear();
        self.mining_cache.borrow_mut().dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Compute (or return cached) aggregated mining volume, ISK value, and hourly rates.
    pub fn mining_ledger_summary(&self) -> MiningLedgerSummary {
        {
            let cache = self.mining_cache.borrow();
            if !cache.dirty
                && cache
                    .computed_at
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
            {
                return cache.value.clone();
            }
        }

        let mut summary = MiningLedgerSummary::default();
        if !self.mining_cycles.is_empty() {
            let market = market_data();
            let mut by_ore: BTreeMap<String, (u64, f64, f64, usize)> = BTreeMap::new();
            let mut earliest = Instant::now();

            for cycle in &self.mining_cycles {
                if cycle.recorded_at < earliest {
                    earliest = cycle.recorded_at;
                }
                let unit_isk = market
                    .lookup_item_price(&cycle.ore_name)
                    .map(|(_, p, _)| p)
                    .unwrap_or(0.0);
                let isk = unit_isk * cycle.units as f64;
                summary.total_units = summary.total_units.saturating_add(cycle.units);
                summary.total_m3 += cycle.volume_m3;
                summary.total_isk += isk;
                let entry = by_ore
                    .entry(cycle.ore_name.clone())
                    .or_insert((0, 0.0, 0.0, 0));
                entry.0 = entry.0.saturating_add(cycle.units);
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
            summary.by_ore.sort_by(|a, b| b.3.total_cmp(&a.3));
        }

        let mut cache = self.mining_cache.borrow_mut();
        cache.value = summary.clone();
        cache.computed_at = Some(Instant::now());
        cache.dirty = false;
        summary
    }

    /// Export all retained damage volleys as an RFC 4180 CSV document.
    pub fn export_session_csv(&self) -> String {
        let mut out = String::from("time,direction,amount,damage_type,actor,ship,weapon,quality\n");
        for v in &self.volleys {
            let dir = if v.is_incoming { "IN" } else { "OUT" };
            let actor = if v.is_incoming {
                &v.attacker
            } else {
                &v.target
            };
            push_csv_cell(&mut out, &v.time_str);
            out.push(',');
            out.push_str(dir);
            out.push(',');
            out.push_str(&v.amount.to_string());
            out.push(',');
            out.push_str(v.damage_type.as_str());
            out.push(',');
            push_csv_cell(&mut out, actor);
            out.push(',');
            push_csv_cell(&mut out, &v.attacker_ship);
            out.push(',');
            push_csv_cell(&mut out, &v.weapon);
            out.push(',');
            push_csv_cell(&mut out, &v.quality);
            out.push('\n');
        }
        out
    }

    /// Remove active EWAR entries older than 20 seconds and cap the map at 128 entries.
    fn prune_active_ewar_map(&mut self, now: Instant) {
        self.active_ewar_map
            .retain(|_, e| now.duration_since(e.recorded_at) <= Duration::from_secs(20));
        while self.active_ewar_map.len() > 128 {
            if let Some(oldest) = self
                .active_ewar_map
                .iter()
                .min_by_key(|(_, e)| e.recorded_at)
                .map(|(k, _)| k.clone())
            {
                self.active_ewar_map.remove(&oldest);
            } else {
                break;
            }
        }
    }

    /// Insert `v`'s fingerprint into the 2,000-entry sliding dedup cache; return `false` if seen.
    fn record_volley_dedup(&mut self, v: &DamageVolley) -> bool {
        let key = volley_fingerprint(v);
        if !self.volley_dedup_set.insert(key) {
            return false;
        }
        self.volley_dedup_order.push_back(key);
        while self.volley_dedup_order.len() > 2000 {
            if let Some(old) = self.volley_dedup_order.pop_front() {
                self.volley_dedup_set.remove(&old);
            }
        }
        true
    }

    /// Evict expired volleys older than `cutoff_ts` from the incremental 10s peak-DPS heap.
    fn evict_expired_window_volleys(&mut self, cutoff_ts: f64) {
        while let Some(&Reverse(oldest)) = self.window_10s.peek() {
            if oldest.ts_secs >= cutoff_ts {
                break;
            }
            self.window_10s.pop();
            if !self.evicted_window_seqs.remove(&oldest.seq) {
                if oldest.is_incoming {
                    self.window_10s_in = self.window_10s_in.saturating_sub(oldest.amount);
                } else {
                    self.window_10s_out = self.window_10s_out.saturating_sub(oldest.amount);
                }
            }
        }
    }

    /// Push `v` into the volley ring buffer and update the O(log W) 10s peak-DPS sliding window.
    fn record_volley_in_window(&mut self, v: DamageVolley) {
        let v_ts = v.event_ts_secs;
        let v_amt = v.amount;
        let v_inc = v.is_incoming;
        let seq = self.next_volley_seq;
        self.next_volley_seq = self.next_volley_seq.wrapping_add(1);

        self.volleys.push_back(v);
        while self.volleys.len() > 2000 {
            if let Some(evicted) = self.volleys.pop_front()
                && let Some(cur_ref) = self.max_volley_ts
                && evicted.event_ts_secs >= cur_ref - 10.0
            {
                if evicted.is_incoming {
                    self.window_10s_in = self.window_10s_in.saturating_sub(evicted.amount);
                } else {
                    self.window_10s_out = self.window_10s_out.saturating_sub(evicted.amount);
                }
                self.evicted_window_seqs.insert(seq.wrapping_sub(2000));
            }
        }

        let ref_ts = match self.max_volley_ts {
            Some(prev) if v_ts <= prev => prev,
            _ => {
                self.max_volley_ts = Some(v_ts);
                v_ts
            }
        };
        if v_ts >= ref_ts - 10.0 {
            if v_inc {
                self.window_10s_in = self.window_10s_in.saturating_add(v_amt);
            } else {
                self.window_10s_out = self.window_10s_out.saturating_add(v_amt);
            }
            self.window_10s.push(Reverse(WindowVolley {
                ts_secs: v_ts,
                seq,
                amount: v_amt,
                is_incoming: v_inc,
            }));
        }
        self.evict_expired_window_volleys(ref_ts - 10.0);

        let cur_in_dps = self.window_10s_in as f64 / 10.0;
        let cur_out_dps = self.window_10s_out as f64 / 10.0;
        if cur_in_dps > self.peak_in_dps {
            self.peak_in_dps = cur_in_dps;
        }
        if cur_out_dps > self.peak_out_dps {
            self.peak_out_dps = cur_out_dps;
        }
    }

    /// Ingest a single deduplicated damage volley into lifetime totals, feed, and sliding window.
    fn ingest_damage(&mut self, v: DamageVolley) {
        if !self.record_volley_dedup(&v) {
            return;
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
                time_str: short_time_str(&v.time_str),
                direction: dir.to_string(),
                amount: v.amount.to_string(),
                source: format_actor_source(actor, &v.attacker_ship),
                weapon: v.weapon.clone(),
                kind: v.damage_type.as_str().to_string(),
                quality: v.quality.clone(),
                is_incoming: v.is_incoming,
                is_ewar: false,
                is_repair: false,
            },
        );

        self.record_volley_in_window(v);
        self.metrics_cache.borrow_mut().dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Ingest an electronic warfare action into the feed, active EWAR table, and EWAR log.
    fn ingest_ewar(&mut self, e: EwarAction) {
        let dir = if e.is_incoming { "EWAR IN" } else { "EWAR OUT" };
        self.push_feed(
            format!("[{}] {} [{}]: {}", e.time_str, dir, e.ewar_type, e.detail),
            CombatFeedRow {
                time_str: short_time_str(&e.time_str),
                direction: dir.to_string(),
                amount: e.intensity.clone(),
                source: format_actor_source(&e.attacker, &e.attacker_ship),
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
            self.prune_active_ewar_map(Instant::now());
        }
        self.ewar_log.push_back(e);
        while self.ewar_log.len() > 200 {
            self.ewar_log.pop_front();
        }
        self.metrics_cache.borrow_mut().dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Ingest a shield, armor, or hull repair event into the feed and repair log.
    fn ingest_repair(&mut self, r: RepairEvent) {
        let dir = if r.is_incoming { "REP IN" } else { "REP OUT" };
        self.push_feed(
            format!(
                "[{}] {} +{} {} ({})",
                r.time_str, dir, r.amount_hp, r.layer, r.actor
            ),
            CombatFeedRow {
                time_str: short_time_str(&r.time_str),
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
        self.metrics_cache.borrow_mut().dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Dual-route an incoming GJ neutralizer or drain event into the active EWAR table and log.
    fn dual_route_cap_ewar(&mut self, c: &CapEvent) {
        if !c.is_incoming || (c.kind != "NEUTRALIZED" && c.kind != "DRAINED") {
            return;
        }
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
        self.prune_active_ewar_map(Instant::now());
        self.ewar_log.push_back(ewar_ev);
        while self.ewar_log.len() > 200 {
            self.ewar_log.pop_front();
        }
    }

    /// Ingest a capacitor warfare event into the feed, active EWAR table (if hostile), and cap log.
    fn ingest_cap(&mut self, c: CapEvent) {
        let dir = if c.is_incoming { "CAP IN" } else { "CAP OUT" };
        self.push_feed(
            format!(
                "[{}] {} {} GJ {} ({})",
                c.time_str, dir, c.amount_gj, c.kind, c.actor
            ),
            CombatFeedRow {
                time_str: short_time_str(&c.time_str),
                direction: dir.to_string(),
                amount: format!("{} GJ", c.amount_gj),
                source: format_actor_source(&c.actor, &c.actor_ship),
                weapon: c.kind.clone(),
                kind: "CAP".to_string(),
                quality: if c.is_incoming { "Hostile" } else { "Outgoing" }.to_string(),
                is_incoming: c.is_incoming,
                is_ewar: c.is_incoming,
                is_repair: false,
            },
        );
        self.dual_route_cap_ewar(&c);
        self.cap_log.push_back(c);
        while self.cap_log.len() > 600 {
            self.cap_log.pop_front();
        }
        self.metrics_cache.borrow_mut().dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Ingest a ship destruction (kill or loss) event into the feed and destruction log.
    fn ingest_destruction(&mut self, d: ShipDestruction) {
        self.push_feed(
            format!("[{}] DESTROYED: {}'s {}", d.time_str, d.victim, d.ship),
            CombatFeedRow {
                time_str: short_time_str(&d.time_str),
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
        self.revision = self.revision.wrapping_add(1);
    }

    /// Ingest an ore mining cycle event into the feed and mining ledger ring buffer.
    fn ingest_mining(&mut self, m: MiningCycle) {
        self.push_feed(
            format!(
                "[{}] MINED: {} units {} ({:.1} m³)",
                m.time_str, m.units, m.ore_name, m.volume_m3
            ),
            CombatFeedRow {
                time_str: short_time_str(&m.time_str),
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
        self.mining_cache.borrow_mut().dirty = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Ingest a parsed `CombatEvent`, updating ring buffers, feeds, caches, and revision.
    pub fn ingest_event(&mut self, ev: CombatEvent) {
        match ev {
            CombatEvent::Damage(v) => self.ingest_damage(v),
            CombatEvent::Ewar(e) => self.ingest_ewar(e),
            CombatEvent::Repair(r) => self.ingest_repair(r),
            CombatEvent::Cap(c) => self.ingest_cap(c),
            CombatEvent::Destruction(d) => self.ingest_destruction(d),
            CombatEvent::Mining(m) => self.ingest_mining(m),
        }
    }

    /// Prepend a formatted message and structured row to the bounded 250-entry event feeds.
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

    /// Parse and ingest every recognized combat line in a multi-line text block; return count.
    pub fn ingest_text_block(&mut self, text: &str) -> usize {
        self.prune_active_ewar_map(Instant::now());
        let mut count = 0;
        for line in text.lines() {
            if let Some(ev) = parse_combat_line(line) {
                self.ingest_event(ev);
                count += 1;
            }
        }
        count
    }
}

/// Map a volley age in seconds into one of 30 two-second sparkline bins (`0..=29`).
#[inline]
fn sparkline_bucket(age: f64) -> Option<usize> {
    if age < 60.0 {
        Some(29usize.saturating_sub((age / 2.0) as usize))
    } else {
        None
    }
}

/// Convert raw per-damage-type totals into normalized `(EM, Thermal, Kinetic, Explosive)` fractions.
fn damage_profile_pcts(by_type: &[u64; 4], total: u64) -> (f32, f32, f32, f32) {
    if total == 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let t = total as f32;
    (
        by_type[DamageType::Em as usize] as f32 / t,
        by_type[DamageType::Thermal as usize] as f32 / t,
        by_type[DamageType::Kinetic as usize] as f32 / t,
        by_type[DamageType::Explosive as usize] as f32 / t,
    )
}

/// Rank attackers by total incoming damage descending and keep the top 12 threats.
fn rank_top_attackers(
    attacker_map: FxHashMap<&str, (&str, &str, u64, u64)>,
) -> Vec<AttackerThreat> {
    let mut attackers: Vec<AttackerThreat> = attacker_map
        .into_iter()
        .map(
            |(attacker, (ship, weapon, total_dmg, dmg_60s))| AttackerThreat {
                attacker: attacker.to_string(),
                ship: ship.to_string(),
                weapon: weapon.to_string(),
                total_dmg,
                dps_60s: dmg_60s as f64 / 60.0,
            },
        )
        .collect();
    attackers.sort_by_key(|a| std::cmp::Reverse(a.total_dmg));
    attackers.truncate(12);
    attackers
}

/// Intermediate accumulator for single-pass volley aggregation in `CombatService::metrics`.
struct VolleyAggregation<'a> {
    in_10s: u64,
    in_30s: u64,
    in_60s: u64,
    out_10s: u64,
    out_30s: u64,
    out_60s: u64,
    in_by_type: [u64; 4],
    out_by_type: [u64; 4],
    total_in_for_profile: u64,
    total_out_for_profile: u64,
    dps_series_in: Vec<f32>,
    dps_series_out: Vec<f32>,
    attacker_map: FxHashMap<&'a str, (&'a str, &'a str, u64, u64)>,
}

impl<'a> VolleyAggregation<'a> {
    /// Allocate a fresh zeroed volley accumulator with 30-bin sparkline vectors.
    fn new() -> Self {
        Self {
            in_10s: 0,
            in_30s: 0,
            in_60s: 0,
            out_10s: 0,
            out_30s: 0,
            out_60s: 0,
            in_by_type: [0; 4],
            out_by_type: [0; 4],
            total_in_for_profile: 0,
            total_out_for_profile: 0,
            dps_series_in: vec![0.0f32; 30],
            dps_series_out: vec![0.0f32; 30],
            attacker_map: FxHashMap::default(),
        }
    }

    /// Accumulate a single incoming volley into rolling windows, sparkline, profile, and attacker stats.
    fn record_incoming(&mut self, v: &'a DamageVolley, age: f64, bucket: Option<usize>) {
        let dt_idx = v.damage_type as usize;
        if age <= 10.0 {
            self.in_10s = self.in_10s.saturating_add(v.amount);
        }
        if age <= 30.0 {
            self.in_30s = self.in_30s.saturating_add(v.amount);
        }
        if age <= 60.0 {
            self.in_60s = self.in_60s.saturating_add(v.amount);
            self.in_by_type[dt_idx] = self.in_by_type[dt_idx].saturating_add(v.amount);
            self.total_in_for_profile = self.total_in_for_profile.saturating_add(v.amount);
        }
        if let Some(b) = bucket {
            self.dps_series_in[b] += (v.amount as f32) / 2.0;
        }
        let entry = self
            .attacker_map
            .entry(v.attacker.as_str())
            .or_insert_with(|| (v.attacker_ship.as_str(), v.weapon.as_str(), 0, 0));
        if entry.0.is_empty() && !v.attacker_ship.is_empty() {
            entry.0 = v.attacker_ship.as_str();
        }
        entry.2 = entry.2.saturating_add(v.amount);
        if age <= 60.0 {
            entry.3 = entry.3.saturating_add(v.amount);
        }
    }

    /// Accumulate a single outgoing volley into rolling windows, sparkline, and damage profile.
    fn record_outgoing(&mut self, v: &'a DamageVolley, age: f64, bucket: Option<usize>) {
        let dt_idx = v.damage_type as usize;
        if age <= 10.0 {
            self.out_10s = self.out_10s.saturating_add(v.amount);
        }
        if age <= 30.0 {
            self.out_30s = self.out_30s.saturating_add(v.amount);
        }
        if age <= 60.0 {
            self.out_60s = self.out_60s.saturating_add(v.amount);
            self.out_by_type[dt_idx] = self.out_by_type[dt_idx].saturating_add(v.amount);
            self.total_out_for_profile = self.total_out_for_profile.saturating_add(v.amount);
        }
        if let Some(b) = bucket {
            self.dps_series_out[b] += (v.amount as f32) / 2.0;
        }
    }
}

impl CombatService {
    /// Determine the reference EVE UTC clock using `max(event_ts_secs)` across volleys
    /// (falling back to repair/cap logs when volleys are empty) advanced by elapsed monotonic time.
    fn resolve_reference_timestamp(&self, now: Instant) -> f64 {
        let mut best_ts: Option<(f64, Instant)> = None;
        for v in &self.volleys {
            if best_ts.is_none_or(|(t, _)| v.event_ts_secs > t) {
                best_ts = Some((v.event_ts_secs, v.recorded_at));
            }
        }
        if best_ts.is_none() {
            for r in &self.repair_log {
                if best_ts.is_none_or(|(t, _)| r.event_ts_secs > t) {
                    best_ts = Some((r.event_ts_secs, r.recorded_at));
                }
            }
            for c in &self.cap_log {
                if best_ts.is_none_or(|(t, _)| c.event_ts_secs > t) {
                    best_ts = Some((c.event_ts_secs, c.recorded_at));
                }
            }
        }
        best_ts
            .map(|(ts, rec)| ts + now.duration_since(rec).as_secs_f64())
            .unwrap_or_else(|| Utc::now().timestamp() as f64)
    }

    /// Aggregate all retained volleys relative to `ref_ts` in a single pass.
    fn aggregate_volleys(&self, ref_ts: f64) -> VolleyAggregation<'_> {
        let mut agg = VolleyAggregation::new();
        for v in &self.volleys {
            let age = (ref_ts - v.event_ts_secs).max(0.0);
            let bucket = sparkline_bucket(age);
            if v.is_incoming {
                agg.record_incoming(v, age, bucket);
            } else {
                agg.record_outgoing(v, age, bucket);
            }
        }
        agg
    }

    /// Sum incoming and outgoing repair HP recorded within the last 10 seconds of `ref_ts`.
    fn sum_recent_repairs(&self, ref_ts: f64) -> (u64, u64) {
        let mut in_sum = 0u64;
        let mut out_sum = 0u64;
        for r in &self.repair_log {
            if (ref_ts - r.event_ts_secs).max(0.0) <= 10.0 {
                if r.is_incoming {
                    in_sum = in_sum.saturating_add(r.amount_hp);
                } else {
                    out_sum = out_sum.saturating_add(r.amount_hp);
                }
            }
        }
        (in_sum, out_sum)
    }

    /// Sum incoming and outgoing capacitor GJ recorded within the last 10 seconds of `ref_ts`.
    fn sum_recent_cap(&self, ref_ts: f64) -> (u64, u64) {
        let mut in_sum = 0u64;
        let mut out_sum = 0u64;
        for c in &self.cap_log {
            if (ref_ts - c.event_ts_secs).max(0.0) <= 10.0 {
                if c.is_incoming {
                    in_sum = in_sum.saturating_add(c.amount_gj);
                } else {
                    out_sum = out_sum.saturating_add(c.amount_gj);
                }
            }
        }
        (in_sum, out_sum)
    }

    /// Collect live 15-second incoming EWAR tags and deduplicated HUD rows sorted by recency.
    fn collect_active_ewar(&self, now: Instant) -> (Vec<String>, Vec<ActiveEwarRow>) {
        let mut active_types = Vec::new();
        let mut active_rows = Vec::new();
        for e in self.active_ewar_map.values() {
            let age = now.duration_since(e.recorded_at);
            if age <= Duration::from_secs(15) && e.is_incoming {
                if !active_types.contains(&e.ewar_type) {
                    active_types.push(e.ewar_type.clone());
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
        (active_types, active_rows)
    }

    /// Compute rolling DPS, Peak DPS, lifetime totals, damage profiles, Top Attackers,
    /// Compute a cached `Arc<CombatMetrics>` snapshot (rolling 10s/30s/60s DPS,
    /// repair/neut rates, damage profiles, top attackers, 60s sparklines, and
    /// live 15s Active EWAR rows) without cloning internal vectors on cache hits.
    pub fn metrics_arc(&self) -> Arc<CombatMetrics> {
        {
            let cache = self.metrics_cache.borrow();
            if !cache.dirty
                && cache
                    .computed_at
                    .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
            {
                return Arc::clone(&cache.value);
            }
        }

        let now = Instant::now();
        let ref_ts = self.resolve_reference_timestamp(now);
        let agg = self.aggregate_volleys(ref_ts);
        let (in_rep_sum, out_rep_sum) = self.sum_recent_repairs(ref_ts);
        let (in_neut_sum, out_neut_sum) = self.sum_recent_cap(ref_ts);
        let (em_pct, thermal_pct, kinetic_pct, explosive_pct) =
            damage_profile_pcts(&agg.in_by_type, agg.total_in_for_profile);
        let (out_em_pct, out_thermal_pct, out_kinetic_pct, out_explosive_pct) =
            damage_profile_pcts(&agg.out_by_type, agg.total_out_for_profile);
        let (active_incoming_ewar, active_ewar_rows) = self.collect_active_ewar(now);

        let in_dps_10s = agg.in_10s as f64 / 10.0;
        let out_dps_10s = agg.out_10s as f64 / 10.0;
        let is_engaged = in_dps_10s > 0.0 || out_dps_10s > 0.0 || !active_ewar_rows.is_empty();

        let m = Arc::new(CombatMetrics {
            in_dps_10s,
            in_dps_30s: agg.in_30s as f64 / 30.0,
            in_dps_60s: agg.in_60s as f64 / 60.0,
            out_dps_10s,
            out_dps_30s: agg.out_30s as f64 / 30.0,
            out_dps_60s: agg.out_60s as f64 / 60.0,
            peak_in_dps: self.peak_in_dps.max(in_dps_10s),
            peak_out_dps: self.peak_out_dps.max(out_dps_10s),
            is_engaged,
            in_rep_10s: in_rep_sum as f64 / 10.0,
            out_rep_10s: out_rep_sum as f64 / 10.0,
            in_neut_10s: in_neut_sum as f64 / 10.0,
            out_neut_10s: out_neut_sum as f64 / 10.0,
            total_in_dmg: self.lifetime_in_dmg,
            total_out_dmg: self.lifetime_out_dmg,
            em_pct,
            thermal_pct,
            kinetic_pct,
            explosive_pct,
            out_em_pct,
            out_thermal_pct,
            out_kinetic_pct,
            out_explosive_pct,
            active_incoming_ewar,
            active_ewar_rows,
            dps_series_in: agg.dps_series_in,
            dps_series_out: agg.dps_series_out,
            top_attackers: rank_top_attackers(agg.attacker_map),
        });

        let mut cache = self.metrics_cache.borrow_mut();
        cache.value = Arc::clone(&m);
        cache.computed_at = Some(now);
        cache.dirty = false;
        m
    }

    /// Compute owned rolling 10s/30s/60s DPS, repair/neut rates, damage profiles,
    /// and live 15s Active EWAR rows using EVE UTC timestamps for accurate windowing.
    pub fn metrics(&self) -> CombatMetrics {
        (*self.metrics_arc()).clone()
    }

    /// Apply a batch produced by `CombatLogTailer` (either from a background worker
    /// thread or synchronously via `poll_gamelogs`) onto in-memory combat state.
    pub fn apply_poll_batch(&mut self, batch: CombatPollBatch) {
        let now = Instant::now();
        self.prune_active_ewar_map(now);
        let mut changed = false;
        for pilot in batch.discovered_characters {
            if !self
                .discovered_characters
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&pilot))
            {
                self.discovered_characters.push(pilot);
                changed = true;
            }
        }
        for ev in batch.events {
            self.ingest_event(ev);
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Synchronously poll `gamelogs_dir` via the internal `CombatLogTailer` when monitoring is active.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::cognitive_complexity)]
    #[test]
    fn parse_combat_line_incoming_and_outgoing_damage() {
        let out_line = "[ 2026.05.01 12:00:00 ] (combat) <color=0xff00ffff>450</color> to Guristas Pithum - Heavy Pulse Laser II - Penetrates";
        let Some(CombatEvent::Damage(out_v)) = parse_combat_line(out_line) else {
            panic!("expected outgoing damage event");
        };
        assert!(!out_v.is_incoming);
        assert_eq!(out_v.amount, 450);
        assert_eq!(out_v.target, "Guristas Pithum");
        assert_eq!(out_v.attacker, "You");
        assert_eq!(out_v.damage_type, DamageType::Em);
        assert_eq!(out_v.quality, "Penetrates");

        let in_line = "[ 2026.05.01 12:00:02 ] (combat) 320 from Dread Pilot [Loki] - 425mm AutoCannon II - Smashes";
        let Some(CombatEvent::Damage(in_v)) = parse_combat_line(in_line) else {
            panic!("expected incoming damage event");
        };
        assert!(in_v.is_incoming);
        assert_eq!(in_v.amount, 320);
        assert_eq!(in_v.attacker, "Dread Pilot");
        assert_eq!(in_v.attacker_ship, "Loki");
        assert_eq!(in_v.damage_type, DamageType::Explosive);
        assert_eq!(in_v.quality, "Smashes");

        // Explicit damage type token & EWAR-named NPC must still parse as Damage, not EWAR
        let sentry_line = "[ 2026.05.01 12:00:04 ] (combat) 180 to You - Sansha's Neutralizer Sentry [Tower] - Tachyon Beam - Thermal - Hits";
        let Some(CombatEvent::Damage(sentry_v)) = parse_combat_line(sentry_line) else {
            panic!("expected EWAR-named NPC damage to parse as Damage");
        };
        assert!(sentry_v.is_incoming);
        assert_eq!(sentry_v.amount, 180);
        assert_eq!(sentry_v.attacker, "Sansha's Neutralizer Sentry");
        assert_eq!(sentry_v.attacker_ship, "Tower");
        assert_eq!(sentry_v.damage_type, DamageType::Thermal);
    }

    #[allow(clippy::cognitive_complexity)]
    #[test]
    fn parse_combat_line_ewar_repair_cap_destruction_mining() {
        let ewar_line = "[ 2026.05.01 12:01:00 ] (combat) Warp scramble attempt from Tackler [Stiletto] to You!";
        let Some(CombatEvent::Ewar(ew)) = parse_combat_line(ewar_line) else {
            panic!("expected EWAR event");
        };
        assert!(ew.is_incoming);
        assert_eq!(ew.ewar_type, "SCRAMBLE");
        assert_eq!(ew.attacker, "Tackler");
        assert_eq!(ew.attacker_ship, "Stiletto");

        let rep_line =
            "[ 2026.05.01 12:01:01 ] (combat) 640 remote shield boosted to You - Logi Pilot";
        let Some(CombatEvent::Repair(rep)) = parse_combat_line(rep_line) else {
            panic!("expected repair event");
        };
        assert!(rep.is_incoming);
        assert_eq!(rep.amount_hp, 640);
        assert_eq!(rep.layer, "SHIELD");

        let cap_line = "[ 2026.05.01 12:01:02 ] (combat) 250 GJ energy neutralized from You by Bhaalgorn Pilot [Bhaalgorn] - Heavy Energy Neutralizer II";
        let Some(CombatEvent::Cap(cap)) = parse_combat_line(cap_line) else {
            panic!("expected cap warfare event");
        };
        assert!(cap.is_incoming);
        assert_eq!(cap.amount_gj, 250);
        assert_eq!(cap.kind, "NEUTRALIZED");
        assert_eq!(cap.actor, "Bhaalgorn Pilot");
        assert_eq!(cap.actor_ship, "Bhaalgorn");

        let kill_line = "[ 2026.05.01 12:01:03 ] (combat) Hostile Pilot's Caracal was destroyed";
        let Some(CombatEvent::Destruction(dest)) = parse_combat_line(kill_line) else {
            panic!("expected ship destruction event");
        };
        assert!(!dest.is_self);
        assert_eq!(dest.victim, "Hostile Pilot");
        assert_eq!(dest.ship, "Caracal");

        let mine_line = "[ 2026.05.01 12:01:04 ] (mining) You mined 1,200 units of Veldspar.";
        let Some(CombatEvent::Mining(mine)) = parse_combat_line(mine_line) else {
            panic!("expected mining event");
        };
        assert_eq!(mine.units, 1200);
        assert_eq!(mine.ore_name, "Veldspar");
        assert!((mine.volume_m3 - 120.0).abs() < 1e-6);
    }

    #[test]
    fn ingest_event_deduplicates_volleys_and_dual_routes_cap_neut() {
        let mut svc = CombatService::new();
        let line =
            "[ 2026.05.01 12:02:00 ] (combat) 500 from Alpha [Sabre] - 200mm AutoCannon II - Hits";
        let ev1 = parse_combat_line(line).expect("valid damage line");
        let ev2 = parse_combat_line(line).expect("valid duplicate damage line");

        svc.ingest_event(ev1);
        let rev_after_first = svc.revision();
        assert_eq!(svc.volleys.len(), 1);
        assert_eq!(svc.metrics().total_in_dmg, 500);

        // Exact duplicate volley must be ignored by the sliding dedup set
        svc.ingest_event(ev2);
        assert_eq!(svc.volleys.len(), 1);
        assert_eq!(svc.revision(), rev_after_first);

        // Incoming GJ neutralizer must dual-route into active_ewar_rows and ewar_log
        let cap_line = "[ 2026.05.01 12:02:01 ] (combat) 300 GJ energy neutralized from You by NeutBoat [Curse]";
        svc.ingest_event(parse_combat_line(cap_line).expect("valid cap line"));
        assert_eq!(svc.cap_log.len(), 1);
        assert_eq!(svc.ewar_log.len(), 1);
        let m = svc.metrics();
        assert!(m.active_incoming_ewar.iter().any(|t| t == "NEUT"));
        assert_eq!(m.active_ewar_rows.len(), 1);
        assert_eq!(m.active_ewar_rows[0].attacker, "NeutBoat");
        assert_eq!(m.active_ewar_rows[0].intensity, "300 GJ");
    }

    #[allow(clippy::cognitive_complexity)]
    #[test]
    fn metrics_aggregates_rolling_dps_profiles_attackers_sparklines_and_ewar() {
        let mut svc = CombatService::new();
        let log_block = "\
[ 2026.05.01 12:05:00 ] (combat) 400 from AttackerA [Gila] - Hammerhead II - Thermal - Hits
[ 2026.05.01 12:05:05 ] (combat) 600 from AttackerB [Loki] - Heavy Pulse Laser II - EM - Penetrates
[ 2026.05.01 12:05:08 ] (combat) 200 from AttackerA [Gila] - Hammerhead II - Thermal - Grazes
[ 2026.05.01 12:05:09 ] (combat) 1000 to HostileRat - Heavy Neutron Blaster II - Thermal - Smashes
[ 2026.05.01 12:05:09 ] (combat) 500 remote armor repaired to You - GuardianPilot
[ 2026.05.01 12:05:09 ] (combat) 150 GJ energy drained from You by NosPilot [Ashimmu]
[ 2026.05.01 12:05:09 ] (combat) Stasis webification attempt from WebPilot [Huginn] to You";

        let parsed = svc.ingest_text_block(log_block);
        assert_eq!(parsed, 7);

        let m = svc.metrics();
        assert!(m.is_engaged);
        assert_eq!(m.total_in_dmg, 1200);
        assert_eq!(m.total_out_dmg, 1000);
        assert!((m.in_dps_10s - 120.0).abs() < 1e-6);
        assert!((m.out_dps_10s - 100.0).abs() < 1e-6);
        assert!(m.peak_in_dps >= 120.0);
        assert!(m.peak_out_dps >= 100.0);
        assert!((m.in_rep_10s - 50.0).abs() < 1e-6);
        assert!((m.in_neut_10s - 15.0).abs() < 1e-6);

        // Incoming damage profile: 600 EM + 600 Thermal = 50% / 50%
        assert!((m.em_pct - 0.5).abs() < 1e-5);
        assert!((m.thermal_pct - 0.5).abs() < 1e-5);
        assert!((m.out_thermal_pct - 1.0).abs() < 1e-5);

        // Sparklines have 30 bins with non-zero activity
        assert_eq!(m.dps_series_in.len(), 30);
        assert_eq!(m.dps_series_out.len(), 30);
        assert!(m.dps_series_in.iter().any(|&v| v > 0.0));
        assert!(m.dps_series_out.iter().any(|&v| v > 0.0));

        // Top attackers contains both AttackerA (600) and AttackerB (600)
        assert_eq!(m.top_attackers.len(), 2);
        assert_eq!(m.top_attackers[0].total_dmg, 600);
        assert_eq!(m.top_attackers[1].total_dmg, 600);

        // Active EWAR includes WEB and dual-routed NOS
        assert!(m.active_incoming_ewar.iter().any(|t| t == "WEB"));
        assert!(m.active_incoming_ewar.iter().any(|t| t == "NOS"));
    }

    #[test]
    fn export_session_csv_and_clear_reset_state() {
        let mut svc = CombatService::new();
        let line = "[ 2026.05.01 12:10:00 ] (combat) 250 from =Evil,Pilot [Rifter] - 150mm AutoCannon - Hits";
        svc.ingest_event(parse_combat_line(line).expect("valid damage line"));

        let csv = svc.export_session_csv();
        assert!(csv.starts_with("time,direction,amount,damage_type,actor,ship,weapon,quality\n"));
        assert!(csv.contains("\"'=Evil,Pilot\""));

        let rev_before = svc.revision();
        svc.clear();
        assert!(svc.volleys.is_empty());
        assert!(svc.revision() > rev_before);
        let m = svc.metrics();
        assert_eq!(m.total_in_dmg, 0);
        assert_eq!(m.total_out_dmg, 0);
        assert!(!m.is_engaged);
    }
}
