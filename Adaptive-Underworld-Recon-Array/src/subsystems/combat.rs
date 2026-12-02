// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Combat & Threat HUD Subsystem:
// - UTF-16/UTF-8 safe Gamelog tailer
// - Hyphen-safe pilot & weapon parsing
// - Incoming vs outgoing EWAR differentiation
// - Multi-word ore & ship destruction parsing
// - Rolling 10s / 30s / 60s incoming & outgoing DPS windows
// - 4-tier damage profile (EM, Thermal, Kinetic, Explosive)

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{is_safe_log_file, parse_float_safe, parse_int_eu_safe, IncrementalLogDecoder};
use crate::subsystems::intel::read_listener_from_log_header;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, VecDeque};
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
}

#[derive(Debug, Clone)]
pub struct DamageVolley {
    pub recorded_at: Instant,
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
    pub time_str: String,
    pub ewar_type: String,
    pub attacker: String,
    pub target: String,
    pub is_incoming: bool,
    pub detail: String,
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
    pub time_str: String,
    pub amount_hp: u64,
    pub layer: String,
    pub is_incoming: bool,
    pub actor: String,
}

#[derive(Debug, Clone)]
pub struct CapEvent {
    pub recorded_at: Instant,
    pub time_str: String,
    pub amount_gj: u64,
    pub kind: String,
    pub is_incoming: bool,
    pub actor: String,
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
}

static COMBAT_RE: OnceLock<CombatRegexes> = OnceLock::new();

fn re() -> &'static CombatRegexes {
    COMBAT_RE.get_or_init(|| CombatRegexes {
        html: Regex::new(r"<[^>]+>").unwrap(),
        ts: Regex::new(r"^\[\s*(\d{4}\.\d{2}\.\d{2}\s+\d{2}:\d{2}:\d{2})\s*\]\s*(?:\(([^)]+)\)\s*)?(.*)$").unwrap(),
        dmg_to: Regex::new(r"^([\d,.\s\u{00a0}\u{202f}]+?)\s+to\s+(.+)$").unwrap(),
        dmg_from: Regex::new(r"([\d,.\s\u{00a0}\u{202f}]+?)\s+(?:damage\s+)?from\s+(.+)").unwrap(),
        dmg_split: Regex::new(r"\s+-\s+").unwrap(),
        actor_ship: Regex::new(r"^([^\[]+)(?:\[([^\]]+)\])?").unwrap(),
        destroy_self: Regex::new(r"(?i)your\s+(.+?)\s+(?:was\s+)?destroyed").unwrap(),
        destroy_belong: Regex::new(r"(?i)(.+?)\s+belonging\s+to\s+(.+?)\s+(?:was\s+)?destroyed").unwrap(),
        destroy_poss: Regex::new(r"(?i)(?:^|\s)(.+?)'s\s+(.+?)\s+(?:was\s+)?destroyed").unwrap(),
        mined_1: Regex::new(r"(?i)mined\s+([\d,.\s\u{00a0}\u{202f}]+?)\s+units\s+of\s+(.+?)(?:\s+from|[.!]\s*|\s*$)").unwrap(),
        mined_2: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s+units\s+of\s+(.+?)\s+mined(?:\s+from|[.!]\s*|\s*$)").unwrap(),
        repair: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s+(?:remote\s+)?(shield|armor|hull)\s+(?:boosted|repaired)\s+(?:to|by|from)\s+(.+?)(?:\s+-\s+|$)").unwrap(),
        cap_gj: Regex::new(r"(?i)([\d,.\s\u{00a0}\u{202f}]+?)\s*GJ\s+energy\s+(neutralized|drained|transmitted)\s+(.+?)(?:\s+-\s+|$)").unwrap(),
    })
}

const EM_KW: &[&str] = &[
    "laser", "pulse", "beam", "conflagration", "scorch", "radio", "gamma", "xray", "ultraviolet",
    "mjolnir", "curie", "tesla",
];
const THERMAL_KW: &[&str] = &[
    "blaster", "neutron", "ion", "electron", "void", "null", "antimatter", "plutonium", "uranium",
    "thorium", "inferno",
];
const EXPLOSIVE_KW: &[&str] = &[
    "autocannon", "repeating", "artillery", "howitzer", "hail", "barrage", "fusion",
    "phased plasma", "titanium sabot", "nova",
];
const KINETIC_KW: &[&str] = &[
    "railgun", "rail", "spike", "javelin", "iron", "lead", "scourge", "caldari navy",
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
    1.0
}

pub fn infer_damage_type(weapon: &str) -> DamageType {
    let low = weapon.to_lowercase();
    if EM_KW.iter().any(|k| low.contains(k)) {
        DamageType::Em
    } else if THERMAL_KW.iter().any(|k| low.contains(k)) {
        DamageType::Thermal
    } else if EXPLOSIVE_KW.iter().any(|k| low.contains(k)) {
        DamageType::Explosive
    } else if KINETIC_KW.iter().any(|k| low.contains(k)) {
        DamageType::Kinetic
    } else {
        DamageType::Kinetic
    }
}

pub fn parse_combat_line(raw_line: &str) -> Option<CombatEvent> {
    let clean_raw = raw_line.replace(['\0', '\u{feff}'], "");
    if !clean_raw.contains('[') {
        return None;
    }
    let rx = re();
    let cap = rx.ts.captures(clean_raw.trim())?;
    let time_str = cap[1].trim().to_string();
    let channel = cap.get(2).map(|m| m.as_str().to_lowercase()).unwrap_or_default();
    let body = rx.html.replace_all(&cap[3], "").trim().to_string();
    let body_low = body.to_lowercase();
    let now = Instant::now();

    // 1. Mining lines
    if channel == "mining" || body_low.contains("mined") {
        if let Some(m) = rx.mined_1.captures(&body).or_else(|| rx.mined_2.captures(&body)) {
            let units = parse_int_eu_safe(&m[1]).unwrap_or(0);
            let ore_name = m[2].trim().to_string();
            let vol = units as f64 * ore_unit_volume(&ore_name);
            return Some(CombatEvent::Mining(MiningCycle {
                recorded_at: now,
                time_str,
                ore_name,
                units,
                volume_m3: vol,
            }));
        }
    }

    // 2. Ship destruction
    if body_low.contains("destroyed") {
        if let Some(m) = rx.destroy_self.captures(&body) {
            return Some(CombatEvent::Destruction(ShipDestruction {
                recorded_at: now,
                time_str,
                victim: "You".to_string(),
                ship: m[1].trim().to_string(),
                is_self: true,
            }));
        }
        if let Some(m) = rx.destroy_belong.captures(&body) {
            return Some(CombatEvent::Destruction(ShipDestruction {
                recorded_at: now,
                time_str,
                victim: m[2].trim().to_string(),
                ship: m[1].trim().to_string(),
                is_self: false,
            }));
        }
        if let Some(m) = rx.destroy_poss.captures(&body) {
            return Some(CombatEvent::Destruction(ShipDestruction {
                recorded_at: now,
                time_str,
                victim: m[1].trim().to_string(),
                ship: m[2].trim().to_string(),
                is_self: false,
            }));
        }
    }

    // 2b. Repair events (local & remote shield/armor/hull)
    if body_low.contains("repaired") || body_low.contains("boosted") {
        if let Some(m) = rx.repair.captures(&body) {
            let amount_hp = parse_int_eu_safe(&m[1]).unwrap_or(0);
            let layer = m[2].trim().to_uppercase();
            let actor = m[3].trim().to_string();
            let is_incoming = body_low.contains(" to you")
                || body_low.contains(" by ")
                || actor.eq_ignore_ascii_case("you");
            if amount_hp > 0 {
                return Some(CombatEvent::Repair(RepairEvent {
                    recorded_at: now,
                    time_str,
                    amount_hp,
                    layer,
                    is_incoming,
                    actor,
                }));
            }
        }
    }

    // 2c. Capacitor warfare (GJ energy neutralized / drained / transmitted)
    if body_low.contains("gj") && (body_low.contains("neutralized") || body_low.contains("drained") || body_low.contains("transmitted")) {
        if let Some(m) = rx.cap_gj.captures(&body) {
            let amount_gj = parse_int_eu_safe(&m[1]).unwrap_or(0);
            let kind = m[2].trim().to_uppercase();
            let actor = m[3].trim().to_string();
            let is_incoming = body_low.contains(" from ") && !body_low.contains(" to ");
            if amount_gj > 0 {
                return Some(CombatEvent::Cap(CapEvent {
                    recorded_at: now,
                    time_str,
                    amount_gj,
                    kind,
                    is_incoming,
                    actor,
                }));
            }
        }
    }

    // 3. EWAR events (distinguish incoming "to you" vs outgoing "from you")
    let ewar_kind = if body_low.contains("warp scramble") {
        Some("SCRAMBLE")
    } else if body_low.contains("warp disrupt") {
        Some("DISRUPT")
    } else if body_low.contains("webif") || body_low.contains("stasis web") {
        Some("WEB")
    } else if body_low.contains("energy neutraliz") || body_low.contains("neutralized") {
        Some("NEUT")
    } else if body_low.contains("nosferatu") || body_low.contains("drained") {
        Some("NOS")
    } else if body_low.contains("target paint") {
        Some("PAINT")
    } else if body_low.contains("sensor damp") {
        Some("DAMP")
    } else if body_low.contains("ecm") || body_low.contains("jam") {
        Some("ECM")
    } else {
        None
    };

    if let Some(kind) = ewar_kind {
        let is_incoming = body_low.contains("to you")
            || body_low.contains("on you")
            || body_low.contains("your ship")
            || (body_low.contains("from ") && !body_low.contains("from you"));
        let (attacker, target) = if is_incoming {
            ("Hostile".to_string(), "You".to_string())
        } else {
            ("You".to_string(), "Target".to_string())
        };
        return Some(CombatEvent::Ewar(EwarAction {
            recorded_at: now,
            time_str,
            ewar_type: kind.to_string(),
            attacker,
            target,
            is_incoming,
            detail: body,
        }));
    }

    // 4. Damage volleys (outgoing "X to Y - Weapon - Quality" or incoming "X from Y - Weapon - Quality")
    if channel == "combat" || body_low.contains(" from ") || body_low.contains(" to ") {
        if let Some(m) = rx.dmg_to.captures(&body) {
            let amount = parse_float_safe(&m[1]).unwrap_or(0.0).round() as u64;
            let parts: Vec<&str> = rx.dmg_split.split(&m[2]).collect();
            let target_raw = parts.first().copied().unwrap_or("Unknown").trim();
            let weapon = parts.get(1).copied().unwrap_or("Unknown").trim().to_string();
            let quality = parts.get(2).copied().unwrap_or("Hits").trim().to_string();
            let damage_type = infer_damage_type(&weapon);
            return Some(CombatEvent::Damage(DamageVolley {
                recorded_at: now,
                time_str,
                amount,
                is_incoming: false,
                target: target_raw.to_string(),
                attacker: "You".to_string(),
                attacker_ship: String::new(),
                weapon,
                damage_type,
                quality,
            }));
        }
        if let Some(m) = rx.dmg_from.captures(&body) {
            let amount = parse_float_safe(&m[1]).unwrap_or(0.0).round() as u64;
            let parts: Vec<&str> = rx.dmg_split.split(&m[2]).collect();
            let actor_raw = parts.first().copied().unwrap_or("Unknown").trim();
            let (attacker, attacker_ship) = if let Some(ac) = rx.actor_ship.captures(actor_raw) {
                (
                    ac[1].trim().to_string(),
                    ac.get(2).map(|x| x.as_str().trim().to_string()).unwrap_or_default(),
                )
            } else {
                (actor_raw.to_string(), String::new())
            };
            let weapon = parts.get(1).copied().unwrap_or("Unknown").trim().to_string();
            let quality = parts.get(2).copied().unwrap_or("Hits").trim().to_string();
            let damage_type = infer_damage_type(&weapon);
            return Some(CombatEvent::Damage(DamageVolley {
                recorded_at: now,
                time_str,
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
    }

    None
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
    pub by_ore: Vec<(String, u64, f64, f64)>, // (ore, units, m3, isk)
}

#[derive(Debug, Clone, Default)]
pub struct CombatMetrics {
    pub in_dps_10s: f64,
    pub in_dps_30s: f64,
    pub in_dps_60s: f64,
    pub out_dps_10s: f64,
    pub out_dps_30s: f64,
    pub out_dps_60s: f64,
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
    pub active_incoming_ewar: Vec<String>,
    pub dps_series_in: Vec<f32>,
    pub dps_series_out: Vec<f32>,
    pub top_attackers: Vec<AttackerThreat>,
}

struct TailedGamelog {
    path: PathBuf,
    listener: Option<String>,
    offset: u64,
    decoder: IncrementalLogDecoder,
}

pub struct CombatService {
    pub volleys: VecDeque<DamageVolley>,
    pub ewar_log: VecDeque<EwarAction>,
    pub repair_log: VecDeque<RepairEvent>,
    pub cap_log: VecDeque<CapEvent>,
    pub destructions: VecDeque<ShipDestruction>,
    pub mining_cycles: VecDeque<MiningCycle>,
    pub event_feed: VecDeque<String>,
    pub monitoring_active: bool,
    pub discovered_characters: Vec<String>,
    tailed_gamelogs: HashMap<PathBuf, TailedGamelog>,
    last_scan: Instant,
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
            destructions: VecDeque::with_capacity(100),
            mining_cycles: VecDeque::with_capacity(200),
            event_feed: VecDeque::with_capacity(300),
            monitoring_active: false,
            discovered_characters: Vec::new(),
            tailed_gamelogs: HashMap::new(),
            last_scan: Instant::now() - Duration::from_secs(60),
        }
    }

    pub fn clear(&mut self) {
        self.volleys.clear();
        self.ewar_log.clear();
        self.repair_log.clear();
        self.cap_log.clear();
        self.destructions.clear();
        self.event_feed.clear();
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
        let mut by_ore: BTreeMap<String, (u64, f64, f64)> = BTreeMap::new();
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
            let entry = by_ore.entry(cycle.ore_name.clone()).or_insert((0, 0.0, 0.0));
            entry.0 += cycle.units;
            entry.1 += cycle.volume_m3;
            entry.2 += isk;
        }

        let elapsed_secs = earliest.elapsed().as_secs_f64().max(60.0);
        summary.elapsed_minutes = elapsed_secs / 60.0;
        summary.m3_per_hour = summary.total_m3 / (elapsed_secs / 3600.0);
        summary.isk_per_hour = summary.total_isk / (elapsed_secs / 3600.0);
        summary.by_ore = by_ore
            .into_iter()
            .map(|(ore, (u, m3, isk))| (ore, u, m3, isk))
            .collect();
        summary.by_ore.sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap_or(std::cmp::Ordering::Equal));
        summary
    }

    pub fn export_session_csv(&self) -> String {
        let mut out = String::from("time,direction,amount,damage_type,actor,ship,weapon,quality\n");
        for v in &self.volleys {
            let dir = if v.is_incoming { "IN" } else { "OUT" };
            let actor = if v.is_incoming { &v.attacker } else { &v.target };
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
                let dir = if v.is_incoming { "IN " } else { "OUT" };
                let actor = if v.is_incoming { &v.attacker } else { &v.target };
                self.push_feed(format!(
                    "[{}] {} {:>5} ({}) {} — {} ({})",
                    v.time_str,
                    dir,
                    v.amount,
                    v.damage_type.as_str(),
                    actor,
                    v.weapon,
                    v.quality
                ));
                self.volleys.push_back(v);
                while self.volleys.len() > 2000 {
                    self.volleys.pop_front();
                }
            }
            CombatEvent::Ewar(e) => {
                let dir = if e.is_incoming { "INCOMING EWAR" } else { "OUTGOING EWAR" };
                self.push_feed(format!("[{}] {} [{}]: {}", e.time_str, dir, e.ewar_type, e.detail));
                self.ewar_log.push_back(e);
                while self.ewar_log.len() > 200 {
                    self.ewar_log.pop_front();
                }
            }
            CombatEvent::Repair(r) => {
                let dir = if r.is_incoming { "REP IN " } else { "REP OUT" };
                self.push_feed(format!("[{}] {} +{} {} ({})", r.time_str, dir, r.amount_hp, r.layer, r.actor));
                self.repair_log.push_back(r);
                while self.repair_log.len() > 600 {
                    self.repair_log.pop_front();
                }
            }
            CombatEvent::Cap(c) => {
                let dir = if c.is_incoming { "CAP IN " } else { "CAP OUT" };
                self.push_feed(format!("[{}] {} {} GJ {} ({})", c.time_str, dir, c.amount_gj, c.kind, c.actor));
                self.cap_log.push_back(c);
                while self.cap_log.len() > 600 {
                    self.cap_log.pop_front();
                }
            }
            CombatEvent::Destruction(d) => {
                self.push_feed(format!("[{}] DESTROYED: {}'s {}", d.time_str, d.victim, d.ship));
                self.destructions.push_back(d);
            }
            CombatEvent::Mining(m) => {
                self.push_feed(format!(
                    "[{}] MINED: {} units {} ({:.1} m³)",
                    m.time_str, m.units, m.ore_name, m.volume_m3
                ));
                self.mining_cycles.push_back(m);
                while self.mining_cycles.len() > 1000 {
                    self.mining_cycles.pop_front();
                }
            }
        }
    }

    fn push_feed(&mut self, msg: String) {
        self.event_feed.push_front(msg);
        while self.event_feed.len() > 250 {
            self.event_feed.pop_back();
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

    pub fn metrics(&self) -> CombatMetrics {
        let now = Instant::now();
        let mut m = CombatMetrics {
            dps_series_in: vec![0.0f32; 30],
            dps_series_out: vec![0.0f32; 30],
            ..Default::default()
        };
        let mut dmg_by_type: HashMap<DamageType, u64> = HashMap::new();
        let mut total_in_for_profile: u64 = 0;
        let mut attacker_map: HashMap<String, (String, String, u64, u64)> = HashMap::new();

        for v in &self.volleys {
            let age = now.duration_since(v.recorded_at).as_secs_f64();
            let bucket = if age < 60.0 {
                Some((29usize).saturating_sub((age / 2.0) as usize))
            } else {
                None
            };
            if v.is_incoming {
                m.total_in_dmg += v.amount;
                if age <= 10.0 {
                    m.in_dps_10s += v.amount as f64;
                }
                if age <= 30.0 {
                    m.in_dps_30s += v.amount as f64;
                }
                if age <= 60.0 {
                    m.in_dps_60s += v.amount as f64;
                    *dmg_by_type.entry(v.damage_type).or_insert(0) += v.amount;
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
                m.total_out_dmg += v.amount;
                if age <= 10.0 {
                    m.out_dps_10s += v.amount as f64;
                }
                if age <= 30.0 {
                    m.out_dps_30s += v.amount as f64;
                }
                if age <= 60.0 {
                    m.out_dps_60s += v.amount as f64;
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

        if total_in_for_profile > 0 {
            let t = total_in_for_profile as f32;
            m.em_pct = *dmg_by_type.get(&DamageType::Em).unwrap_or(&0) as f32 / t;
            m.thermal_pct = *dmg_by_type.get(&DamageType::Thermal).unwrap_or(&0) as f32 / t;
            m.kinetic_pct = *dmg_by_type.get(&DamageType::Kinetic).unwrap_or(&0) as f32 / t;
            m.explosive_pct = *dmg_by_type.get(&DamageType::Explosive).unwrap_or(&0) as f32 / t;
        }

        let mut attackers: Vec<AttackerThreat> = attacker_map
            .into_iter()
            .map(|(attacker, (ship, weapon, total_dmg, dmg_60s))| AttackerThreat {
                attacker,
                ship,
                weapon,
                total_dmg,
                dps_60s: dmg_60s as f64 / 60.0,
            })
            .collect();
        attackers.sort_by(|a, b| b.total_dmg.cmp(&a.total_dmg));
        attackers.truncate(12);
        m.top_attackers = attackers;

        // Active incoming EWAR in last 20 seconds
        for e in self.ewar_log.iter().rev() {
            if now.duration_since(e.recorded_at) <= Duration::from_secs(20) && e.is_incoming {
                if !m.active_incoming_ewar.contains(&e.ewar_type) {
                    m.active_incoming_ewar.push(e.ewar_type.clone());
                }
            }
        }

        m
    }

    pub fn poll_gamelogs(
        &mut self,
        gamelogs_dir: &Path,
        monitored_character: &str,
        max_multibox_clients: usize,
    ) {
        if !self.monitoring_active || !gamelogs_dir.is_dir() {
            return;
        }
        let max_clients = max_multibox_clients.clamp(1, 16);
        let filter_char = monitored_character.trim();
        let restrict_char = !filter_char.is_empty() && !filter_char.eq_ignore_ascii_case("Auto");

        if self.last_scan.elapsed() >= Duration::from_secs(4) {
            self.last_scan = Instant::now();
            if let Ok(entries) = fs::read_dir(gamelogs_dir) {
                let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                        continue;
                    }
                    if let Ok(meta) = entry.metadata() {
                        if let Ok(mt) = meta.modified() {
                            files.push((mt, path));
                        }
                    }
                }
                files.sort_by(|a, b| b.0.cmp(&a.0));
                for (_, path) in files.into_iter().take(max_clients) {
                    let listener = read_listener_from_log_header(&path);
                    if let Some(ref pilot) = listener {
                        if !self
                            .discovered_characters
                            .iter()
                            .any(|c| c.eq_ignore_ascii_case(pilot))
                        {
                            self.discovered_characters.push(pilot.clone());
                        }
                    }
                    self.tailed_gamelogs.entry(path.clone()).or_insert_with(|| {
                        let initial_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        TailedGamelog {
                            path,
                            listener,
                            offset: initial_len,
                            decoder: IncrementalLogDecoder::new(),
                        }
                    });
                }
            }
        }

        let mut new_events = Vec::new();
        for tg in self.tailed_gamelogs.values_mut() {
            if restrict_char {
                if let Some(ref pilot) = tg.listener {
                    if !pilot.eq_ignore_ascii_case(filter_char) {
                        continue;
                    }
                }
            }
            if is_safe_log_file(&tg.path) {
                if let Ok(mut file) = File::open(&tg.path) {
                    if let Ok(meta) = file.metadata() {
                        let len = meta.len();
                        if len > tg.offset && file.seek(SeekFrom::Start(tg.offset)).is_ok() {
                            let to_read = (len - tg.offset).min(131_072) as usize;
                            let mut buf = vec![0u8; to_read];
                            if let Ok(n) = file.read(&mut buf) {
                                buf.truncate(n);
                                tg.offset += n as u64;
                                for line in tg.decoder.feed(&buf) {
                                    if let Some(ev) = parse_combat_line(&line) {
                                        new_events.push(ev);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        for ev in new_events {
            self.ingest_event(ev);
        }
    }
}
