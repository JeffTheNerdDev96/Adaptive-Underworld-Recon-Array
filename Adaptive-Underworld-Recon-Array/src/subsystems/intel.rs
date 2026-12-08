// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Live Intel Radar Subsystem (100% Pure Rust):
// - Real-time EVE Chatlog & Gamelog directory tailer (UTF-16LE/BE & UTF-8 safe)
// - Header BOM detection, even-byte UTF-16 alignment, 8 KiB startup bootstrap,
//   log truncation/rotation reset, and stale file pruning
// - Strict Local-chat isolation: Local always updates pilot location, and only
//   emits intel reports when ChannelFilterMode is LocalOnly or AllChannels
// - Per-character LocationTracker (`Channel changed to Local`, `Channel ID`,
//   `Jumping from X to Y`, `Connecting to X`) with anti-spoofing guards
// - Whole-word multi-word solar system & 4->1 n-gram ship hull matching with
//   automatic ship-class threat promotion (Capital/BS/Medium/Frigate)
// - No-Visual (NV) detection, structured `status_flags`, 25s multibox dedup,
//   and per-system multi-report aggregation (up to 200/system) with gradual
//   threat demotion on TTL expiration

//! Passive EVE Chatlog & Gamelog intel monitor with multibox character tracking, strict Local anti-spoofing, n-gram hull/system matching, and TTL threat aggregation.

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{
    IncrementalLogDecoder, clamp_text, detect_file_encoding_and_align, is_safe_log_file_under,
    strip_control_chars,
};
use crate::subsystems::map::eve_map;
use chrono::{DateTime, Utc};
use regex::Regex;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThreatLevel {
    Clear,
    Low,
    Elevated,
    High,
    Critical,
}

impl ThreatLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            ThreatLevel::Clear => "CLEAR",
            ThreatLevel::Low => "LOW",
            ThreatLevel::Elevated => "ELEVATED",
            ThreatLevel::High => "HIGH",
            ThreatLevel::Critical => "CRITICAL",
        }
    }
}

#[derive(Debug, Clone)]
pub struct IntelReport {
    pub system_name: String,
    pub reporter: String,
    pub channel: String,
    pub timestamp_str: String,
    pub received_at: Instant,
    pub received_utc: DateTime<Utc>,
    pub threat_level: ThreatLevel,
    pub ship_classes: Vec<String>,
    pub status_flags: Vec<String>,
    pub raw_message: String,
    pub pilot_count: usize,
    pub has_cyno: bool,
    pub has_bubble: bool,
    pub is_nv: bool,
    pub is_clear: bool,
    pub hops_from_pilot: Option<usize>,
}

struct IntelRegexes {
    chat_line_full: Regex,
    chat_line_short: Regex,
    chat_line_bare: Regex,
    channel_date_split: Regex,
    channel_id: Regex,
    local_change: Regex,
    jumping_to: Regex,
    connecting_to: Regex,
    count_plus_pre: Regex,
    count_plus_post: Regex,
    count_kw: Regex,
    count_x: Regex,
    clear: Regex,
    clear_negated: Regex,
    nv: Regex,
    cyno: Regex,
    bubble: Regex,
    super_intensifier: Regex,
    capital_kw: Regex,
    battleship_kw: Regex,
    medium_kw: Regex,
    frigate_kw: Regex,
    html_tags: Regex,
}

static INTEL_RE: OnceLock<IntelRegexes> = OnceLock::new();

fn re() -> &'static IntelRegexes {
    INTEL_RE.get_or_init(|| IntelRegexes {
        chat_line_full: Regex::new(
            r"^\[\s*(\d{4}\.\d{2}\.\d{2}\s+\d{2}:\d{2}:\d{2})\s*\]\s*([^>]+?)\s*>\s*(.+)$",
        ).expect("valid static regex"),
        chat_line_short: Regex::new(
            r"^\[\s*(\d{2}:\d{2}:\d{2})\s*\]\s*([^>]+?)\s*>\s*(.+)$",
        ).expect("valid static regex"),
        chat_line_bare: Regex::new(r"^([^>\[\]]{2,48}?)\s*>\s*(.+)$").expect("valid static regex"),
        channel_date_split: Regex::new(r"_\d{8}_\d{4,6}(?:_\d+)?$").expect("valid static regex"),
        channel_id: Regex::new(r"Channel ID:\s*(?:\(\('[^']+',\s*(-?\d+)\)\)|(-?\d+))").expect("valid static regex"),
        local_change: Regex::new(r"(?i)Channel changed to Local\s*:\s*(?:Local:\s*)?(.+)$").expect("valid static regex"),
        jumping_to: Regex::new(r"(?i)Jumping from\s+.+?\s+to\s+(.+?)(?:\s*$|[\.\!])").expect("valid static regex"),
        connecting_to: Regex::new(r"(?i)Connecting to\s+(.+?)(?:\s*$|[\.\!])").expect("valid static regex"),
        count_plus_pre: Regex::new(r"\+\s*(\d{1,3})\b").expect("valid static regex"),
        count_plus_post: Regex::new(r"\b(\d{1,3})\s*\+").expect("valid static regex"),
        count_kw: Regex::new(
            r"(?i)\b(\d{1,3})\s*(?:x|hostiles?|reds?|pilots?|gang|man|fleet|ships?)\b|\b(?:spike|plus|gang|fleet)\s*(\d{1,3})\b",
        ).expect("valid static regex"),
        count_x: Regex::new(r"(?i)\bx\s*(\d{1,3})\b").expect("valid static regex"),
        clear: Regex::new(r"(?i)\b(?:clear|clr|clean|safe)\b").expect("valid static regex"),
        clear_negated: Regex::new(
            r"(?i)\b(?:not|no\s+longer|isn'?t|ain'?t|never|hardly)\s+(?:clear|clr|clean|safe)\b|\bunsafe\b|\bnot\s+safe\b|\bun\s*clear\b",
        ).expect("valid static regex"),
        nv: Regex::new(r"(?i)\b(?:nv|n/v|na|no\s+visual|unlocated)\b").expect("valid static regex"),
        cyno: Regex::new(r"(?i)\b(?:cyno|cynos|cynou|lit|beacon|dropper|hotdrop|hot-drop)\b").expect("valid static regex"),
        bubble: Regex::new(r"(?i)\b(?:bubble|bubbled|bubbles|drag)\b").expect("valid static regex"),
        super_intensifier: Regex::new(
            r"(?i)\bsuper\s+(?:quiet|hot|close|fast|slow|bad|good|nice|easy|hard|low|high|busy|empty|dead|safe|clear|calm|cool|late|early|long|short|far|near|active|stacked|boring)\b",
        ).expect("valid static regex"),
        capital_kw: Regex::new(
            r"(?i)\b(?:titans?|supercarriers?|supers?|dreadnoughts?|dreads?|carriers?|fax(?:es)?|rorquals?|capitals?)\b",
        ).expect("valid static regex"),
        battleship_kw: Regex::new(
            r"(?i)\b(?:battleships?|bs|marauders?|blops|black ops)\b",
        ).expect("valid static regex"),
        medium_kw: Regex::new(
            r"(?i)\b(?:battlecruisers?|bc|cruisers?|hacs?|t3cs?|recons?|command ships?|destroyers?|dictors?|interdictors?|hics?)\b",
        ).expect("valid static regex"),
        frigate_kw: Regex::new(
            r"(?i)\b(?:frigates?|frigs?|interceptors?|ceptors?|afs?|covops|bombers?|eas|shuttles?|corvettes?)\b",
        ).expect("valid static regex"),
        html_tags: Regex::new(r"<[^>]+>").expect("valid static regex"),
    })
}

const SYSTEM_NOISE: &[&str] = &[
    "channel changed to local",
    "channel changed to",
    "connecting to",
    "connection lost",
    "channel motd",
    "session started",
    "listener:",
    "channel name:",
    "channel id:",
];

const SERVER_NOISE: &[&str] = &[
    "tranquility",
    "singularity",
    "serenity",
    "duality",
    "thunderdome",
];

/// Extract channel name from EVE log filename without truncating underscores.
/// Handles `Channel_Name_20261202_181500.txt`, `_20261202_1815.txt`, and `_20261202_181500_98765432.txt`.
pub fn extract_channel_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown");
    if let Some(m) = re().channel_date_split.find(stem) {
        stem[..m.start()].to_string()
    } else {
        stem.to_string()
    }
}

/// Extract pilot solar system location from Local chatlog or Gamelog lines.
/// Anti-spoofing: rejects player chat lines (any `speaker >` other than `EVE System`).
pub fn parse_location_line(line: &str) -> Option<(String, Option<i64>)> {
    let rx = re();
    let clean = strip_control_chars(line);
    let trimmed = rx
        .html_tags
        .replace_all(clean.trim(), "")
        .trim()
        .to_string();

    // Anti-spoofing: if this is a player chat message (`Speaker > ...`), only `EVE System` is trusted
    if let Some(cap) = rx
        .chat_line_full
        .captures(&trimmed)
        .or_else(|| rx.chat_line_short.captures(&trimmed))
    {
        let speaker = cap[2].trim();
        if !speaker.eq_ignore_ascii_case("EVE System") {
            return None;
        }
    } else if let Some(cap) = rx.chat_line_bare.captures(&trimmed) {
        let speaker = cap[1].trim();
        if !speaker.eq_ignore_ascii_case("EVE System") && !speaker.starts_with('[') {
            return None;
        }
    }

    if let Some(cap) = rx.local_change.captures(&trimmed) {
        let sys_raw = cap[1].trim().trim_end_matches(['.', '!', ' ']);
        if let Some((id, sys)) = eve_map().lookup_system(sys_raw) {
            return Some((sys.name.clone(), Some(id)));
        }
        if !sys_raw.is_empty() {
            return Some((sys_raw.to_string(), None));
        }
    }

    if let Some(cap) = rx.channel_id.captures(&trimmed) {
        let id_str = cap.get(1).or_else(|| cap.get(2)).map(|m| m.as_str());
        if let Some(s) = id_str
            && let Ok(sid) = s.parse::<i64>()
        {
            let abs_id = sid.abs();
            if abs_id > 30_000_000
                && let Some(name) = eve_map().system_name(abs_id)
            {
                return Some((name.to_string(), Some(abs_id)));
            }
        }
    }

    if let Some(cap) = rx.jumping_to.captures(&trimmed) {
        let sys_raw = cap[1].trim();
        if let Some((id, sys)) = eve_map().lookup_system(sys_raw) {
            return Some((sys.name.clone(), Some(id)));
        }
    }

    if let Some(cap) = rx.connecting_to.captures(&trimmed) {
        let sys_raw = cap[1].trim();
        let low = sys_raw.to_ascii_lowercase();
        if !SERVER_NOISE.iter().any(|s| low.contains(s))
            && let Some((id, sys)) = eve_map().lookup_system(sys_raw)
        {
            return Some((sys.name.clone(), Some(id)));
        }
    }

    None
}

/// Extract hostile pilot count and whether an explicit count token (e.g. `+1`, `5x`) was present.
pub fn extract_pilot_count_explicit(text: &str) -> (usize, bool) {
    if !text.chars().any(|c| c.is_ascii_digit()) {
        return (1, false);
    }
    let rx = re();
    if let Some(c) = rx.count_plus_pre.captures(text)
        && let Ok(n) = c[1].parse::<usize>()
    {
        return (n.clamp(1, 500), true);
    }
    if let Some(c) = rx.count_plus_post.captures(text)
        && let Ok(n) = c[1].parse::<usize>()
    {
        return (n.clamp(1, 500), true);
    }
    if let Some(c) = rx.count_kw.captures(text) {
        let s = c
            .get(1)
            .or_else(|| c.get(2))
            .map(|m| m.as_str())
            .unwrap_or("1");
        if let Ok(n) = s.parse::<usize>() {
            return (n.clamp(1, 500), true);
        }
    }
    if let Some(c) = rx.count_x.captures(text)
        && let Ok(n) = c[1].parse::<usize>()
    {
        return (n.clamp(1, 500), true);
    }
    (1, false)
}

pub fn extract_pilot_count(text: &str) -> usize {
    extract_pilot_count_explicit(text).0
}

/// Tokenize a message into cleaned lowercase tokens (preserving hyphens) for whole-word n-gram matching.
fn clean_tokens(message: &str) -> Vec<String> {
    message
        .split_whitespace()
        .map(|t| {
            t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .to_lowercase()
        })
        .filter(|t| !t.is_empty())
        .collect()
}

/// Classify a ship class string into threat tier buckets (capital, battleship, medium, frigate).
fn classify_ship_tier(ship_class: &str) -> (bool, bool, bool, bool) {
    let c = ship_class.to_ascii_lowercase();
    let is_cap = c.contains("titan")
        || c.contains("supercarrier")
        || c.contains("dreadnought")
        || c.contains("carrier")
        || c.contains("force auxiliary")
        || c.contains("capital")
        || c.contains("rorqual");
    let is_bs =
        !is_cap && (c.contains("battleship") || c.contains("marauder") || c.contains("black ops"));
    let is_med = !is_cap
        && !is_bs
        && (c.contains("cruiser")
            || c.contains("battlecruiser")
            || c.contains("command ship")
            || c.contains("recon")
            || c.contains("logistics")
            || c.contains("interdictor")
            || c.contains("destroyer"));
    let is_frig = !is_cap
        && !is_bs
        && !is_med
        && (c.contains("frigate")
            || c.contains("interceptor")
            || c.contains("bomber")
            || c.contains("covert")
            || c.contains("electronic attack")
            || c.contains("shuttle")
            || c.contains("corvette"));
    (is_cap, is_bs, is_med, is_frig)
}

/// Parse a single EVE chat line into an `IntelReport` if it references a solar system.
pub fn parse_intel_line(
    raw_line: &str,
    channel_name: &str,
    pilot_system: &str,
) -> Option<IntelReport> {
    let line = clamp_text(&strip_control_chars(raw_line), 2048);
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let rx = re();
    let (time_str, speaker, message) = if let Some(cap) = rx.chat_line_full.captures(trimmed) {
        (
            cap[1].trim().to_string(),
            cap[2].trim().to_string(),
            rx.html_tags.replace_all(&cap[3], "").trim().to_string(),
        )
    } else if let Some(cap) = rx.chat_line_short.captures(trimmed) {
        (
            cap[1].trim().to_string(),
            cap[2].trim().to_string(),
            rx.html_tags.replace_all(&cap[3], "").trim().to_string(),
        )
    } else if let Some(cap) = rx.chat_line_bare.captures(trimmed) {
        (
            Utc::now().format("%Y.%m.%d %H:%M:%S").to_string(),
            cap[1].trim().to_string(),
            rx.html_tags.replace_all(&cap[2], "").trim().to_string(),
        )
    } else {
        (
            Utc::now().format("%Y.%m.%d %H:%M:%S").to_string(),
            "Manual".to_string(),
            rx.html_tags.replace_all(trimmed, "").trim().to_string(),
        )
    };

    // Never classify EVE System session messages as hostile intel
    if speaker.eq_ignore_ascii_case("EVE System") {
        return None;
    }
    let msg_lower = message.to_lowercase();
    if SYSTEM_NOISE.iter().any(|p| msg_lower.contains(p)) {
        return None;
    }

    // Whole-word token-boundary solar system matching (multi-word 4->2 n-grams first, then 1-token)
    let map = eve_map();
    let tokens = clean_tokens(&message);
    let mut matched_system: Option<String> = None;

    'ngram_sys: for n in (2..=4).rev() {
        if tokens.len() < n {
            continue;
        }
        for window in tokens.windows(n) {
            let phrase = window.join(" ");
            if let Some((_, sys)) = map.lookup_system(&phrase) {
                matched_system = Some(sys.name.clone());
                break 'ngram_sys;
            }
        }
    }
    if matched_system.is_none() {
        for tok in &tokens {
            if tok.len() < 2 {
                continue;
            }
            if let Some((_, sys)) = map.lookup_system(tok) {
                matched_system = Some(sys.name.clone());
                break;
            }
        }
    }

    let system_name = matched_system?;

    let has_cyno = rx.cyno.is_match(&message);
    let has_bubble = rx.bubble.is_match(&message);
    let is_nv = rx.nv.is_match(&message);
    let (raw_count, has_explicit_count) = extract_pilot_count_explicit(&message);

    // 4->1 token n-gram ship hull matching + class-based threat promotion
    let mut ships = Vec::new();
    let mut ship_has_cap = false;
    let mut ship_has_bs = false;
    let mut ship_has_med = false;
    let mut ship_has_frig = false;
    let data = eve_data();
    let mut i = 0;
    while i < tokens.len() {
        let mut matched_len = 0usize;
        for n in (1..=4).rev() {
            if i + n > tokens.len() {
                continue;
            }
            let phrase = tokens[i..i + n].join(" ");
            if let Some((canon, ship_info)) = data.lookup_ship(&phrase) {
                let s = canon.to_string();
                if !ships.contains(&s) {
                    ships.push(s);
                }
                let (cap, bs, med, frig) = classify_ship_tier(&ship_info.ship_class);
                ship_has_cap |= cap;
                ship_has_bs |= bs;
                ship_has_med |= med;
                ship_has_frig |= frig;
                matched_len = n;
                break;
            }
        }
        i += matched_len.max(1);
    }

    // Clear negation & hostile override: negated clear ("not clear", "unclear", "unsafe") or
    // explicit hostile indicators (ships, cyno, bubble, explicit pilot count like "+1") override CLEAR.
    let has_explicit_hostile = has_cyno || has_bubble || !ships.is_empty() || has_explicit_count;
    let is_clear = rx.clear.is_match(&message)
        && !rx.clear_negated.is_match(&message)
        && !has_explicit_hostile;
    let pilot_count = if is_clear { 0 } else { raw_count };

    let sanitized_for_cap = rx.super_intensifier.replace_all(&message, "");
    let has_capital = ship_has_cap || rx.capital_kw.is_match(&sanitized_for_cap);
    let has_bs = ship_has_bs || rx.battleship_kw.is_match(&message);
    let has_med = ship_has_med || rx.medium_kw.is_match(&message);
    let has_frig = ship_has_frig || rx.frigate_kw.is_match(&message);

    let threat_level = if is_clear {
        ThreatLevel::Clear
    } else if has_cyno || has_capital || pilot_count >= 15 {
        ThreatLevel::Critical
    } else if has_bubble || has_bs || pilot_count >= 6 {
        ThreatLevel::High
    } else if has_med || pilot_count >= 2 || !ships.is_empty() {
        ThreatLevel::Elevated
    } else {
        ThreatLevel::Low
    };

    // Structured tactical status flags for card pills & desktop notifications
    let mut status_flags = Vec::new();
    if is_clear {
        status_flags.push("SYSTEM CLEAR".to_string());
    } else {
        if has_capital {
            status_flags.push("CAPITAL SPIKE".to_string());
        }
        if pilot_count >= 25 {
            status_flags.push("FLEET SPIKE (25+)".to_string());
        } else if pilot_count >= 10 {
            status_flags.push("FLEET SPIKE (10+)".to_string());
        } else if pilot_count >= 2 {
            status_flags.push("GANG IN LOCAL".to_string());
        }
        if has_cyno {
            status_flags.push("CYNO LIT".to_string());
        }
        if has_bs {
            status_flags.push("BATTLESHIP CONTACT".to_string());
        }
        if has_bubble {
            status_flags.push("BUBBLE ON GATE".to_string());
        }
        if is_nv {
            status_flags.push("NO VISUAL / NV".to_string());
        }
        if has_frig && status_flags.is_empty() {
            status_flags.push("FRIGATE CONTACT".to_string());
        }
        if status_flags.is_empty() {
            status_flags.push(if !ships.is_empty() {
                "HOSTILE CONTACT".to_string()
            } else {
                "LOCAL ACTIVITY".to_string()
            });
        }
    }

    let hops_from_pilot = if !pilot_system.is_empty() {
        map.hop_distance(pilot_system, &system_name, 15)
    } else {
        None
    };

    Some(IntelReport {
        system_name,
        reporter: speaker,
        channel: channel_name.to_string(),
        timestamp_str: time_str,
        received_at: Instant::now(),
        received_utc: Utc::now(),
        threat_level,
        ship_classes: ships,
        status_flags,
        raw_message: message,
        pilot_count,
        has_cyno,
        has_bubble,
        is_nv,
        is_clear,
        hops_from_pilot,
    })
}

/// Read the `Listener: <PilotName>` header (and optional initial system location) from
/// the first 2 KiB of an EVE Chatlog or Gamelog file.
pub fn read_header_metadata(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(mut file) = File::open(path) else {
        return (None, None);
    };
    let mut buf = [0u8; 2048];
    let n = file.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return (None, None);
    }
    let mut dec = IncrementalLogDecoder::new();
    let mut lines = dec.feed(&buf[..n]);
    if let Some(last) = dec.flush() {
        lines.push(last);
    }
    let mut listener = None;
    let mut initial_loc = None;
    for line in lines {
        let trimmed = line.trim();
        if listener.is_none()
            && let Some(rest) = trimmed.strip_prefix("Listener:").or_else(|| {
                let low = trimmed.to_ascii_lowercase();
                low.strip_prefix("listener:").map(|_| &trimmed[9..])
            })
        {
            let pilot = rest.trim();
            if !pilot.is_empty() && !pilot.eq_ignore_ascii_case("unknown") {
                listener = Some(pilot.to_string());
            }
        }
        if let Some((loc, _)) = parse_location_line(trimmed) {
            initial_loc = Some(loc);
        }
    }
    (listener, initial_loc)
}

/// Read only the `Listener: <PilotName>` header from an EVE log file.
pub fn read_listener_from_log_header(path: &Path) -> Option<String> {
    if !crate::core::input_safety::is_safe_log_file(path) {
        return None;
    }
    read_header_metadata(path).0
}

struct TailedFile {
    path: PathBuf,
    channel: String,
    listener: Option<String>,
    is_local: bool,
    is_gamelog: bool,
    offset: u64,
    last_activity: Instant,
    decoder: IncrementalLogDecoder,
}

/// Output of a single disk-polling pass from `IntelLogTailer`.
pub struct IntelPollBatch {
    pub new_location: Option<String>,
    pub raw_reports: Vec<IntelReport>,
    pub active_tailed_channels: Option<Vec<String>>,
    pub discovered_characters: Vec<String>,
    pub character_locations: Vec<(String, String)>,
}

/// Stateful filesystem scanner & file tailer for EVE Chatlogs and Gamelogs.
/// Designed to run either on a background worker thread (in the desktop UI)
/// or synchronously inside `IntelService::poll_logs` (in unit/integration tests).
pub struct IntelLogTailer {
    tailed_files: HashMap<PathBuf, TailedFile>,
    last_scan: Option<Instant>,
    last_config_sig: String,
    discovered_characters: Vec<String>,
    character_locations: HashMap<String, String>,
}

impl Default for IntelLogTailer {
    fn default() -> Self {
        Self::new()
    }
}

/// Parameters for a single passive log-tailing poll cycle.
pub struct IntelPollParams<'a> {
    pub chatlogs_dir: &'a Path,
    pub gamelogs_dir: &'a Path,
    pub allowed_channels: &'a [String],
    pub allow_local_as_intel: bool,
    pub monitored_character: &'a str,
    pub max_multibox_clients: usize,
    pub pilot_system: &'a str,
}

impl IntelLogTailer {
    pub fn new() -> Self {
        Self {
            tailed_files: HashMap::new(),
            last_scan: None,
            last_config_sig: String::new(),
            discovered_characters: Vec::new(),
            character_locations: HashMap::new(),
        }
    }

    /// Perform one directory-scan (every 4s) and incremental file-tail pass.
    pub fn poll(&mut self, params: IntelPollParams<'_>) -> IntelPollBatch {
        let IntelPollParams {
            chatlogs_dir,
            gamelogs_dir,
            allowed_channels,
            allow_local_as_intel,
            monitored_character,
            max_multibox_clients,
            pilot_system,
        } = params;
        let filter_char = monitored_character.trim();
        let restrict_char = !filter_char.is_empty() && !filter_char.eq_ignore_ascii_case("Auto");

        let config_sig = format!(
            "{}|{}|{}|{}",
            chatlogs_dir.display(),
            gamelogs_dir.display(),
            allowed_channels.join(","),
            allow_local_as_intel
        );
        if self.last_config_sig != config_sig {
            self.tailed_files.clear();
            self.last_config_sig = config_sig;
            self.last_scan = None;
        }

        let mut new_location: Option<String> = None;
        let mut active_tailed_channels: Option<Vec<String>> = None;
        let max_locals = max_multibox_clients.clamp(1, 32);

        if restrict_char
            && let Some(known_sys) = self
                .character_locations
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(filter_char))
                .map(|(_, v)| v.clone())
            && pilot_system != known_sys
        {
            new_location = Some(known_sys);
        }

        let needs_scan = self
            .last_scan
            .map(|t| t.elapsed() >= Duration::from_secs(4))
            .unwrap_or(true);
        if needs_scan {
            self.last_scan = Some(Instant::now());
            let mut active_names: Vec<String> = Vec::new();

            // 1. Scan Chatlogs (Local + up to 20 matching intel channels)
            if chatlogs_dir.is_dir() {
                match fs::read_dir(chatlogs_dir) {
                    Err(e) => {
                        crate::core::error_handler::log_diagnostic_error(
                            crate::core::error_handler::AuraErrorCode::LogDirInaccessible,
                            "IntelLogTailer::poll(chatlogs)",
                            &format!("{}: {}", chatlogs_dir.display(), e),
                        );
                    }
                    Ok(entries) => {
                        let mut candidates: Vec<(SystemTime, PathBuf, String)> = Vec::new();
                        for entry in entries.flatten() {
                            let path = entry.path();
                            if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                                continue;
                            }
                            if let Ok(meta) = entry.metadata()
                                && let Ok(mtime) = meta.modified()
                            {
                                let ch = extract_channel_name(&path);
                                candidates.push((mtime, path, ch));
                            }
                        }
                        candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

                        let mut local_added = 0usize;
                        let mut other_added = 0usize;
                        for (_, path, ch) in candidates {
                            let is_local = ch.eq_ignore_ascii_case("Local");
                            if is_local {
                                if local_added < max_locals * 2 {
                                    let (listener, init_loc) = read_header_metadata(&path);
                                    if let Some(ref pilot) = listener {
                                        if !self
                                            .discovered_characters
                                            .iter()
                                            .any(|c| c.eq_ignore_ascii_case(pilot))
                                        {
                                            self.discovered_characters.push(pilot.clone());
                                        }
                                        if let Some(ref loc) = init_loc {
                                            self.character_locations
                                                .entry(pilot.clone())
                                                .or_insert_with(|| loc.clone());
                                        }
                                    }
                                    if local_added < max_locals {
                                        if !active_names.contains(&ch) {
                                            active_names.push(ch.clone());
                                        }
                                        if !self.tailed_files.contains_key(&path) {
                                            if let Some(loc) = init_loc {
                                                let ok = !restrict_char
                                                    || listener
                                                        .as_deref()
                                                        .map(|p| {
                                                            p.eq_ignore_ascii_case(filter_char)
                                                        })
                                                        .unwrap_or(true);
                                                if ok {
                                                    new_location = Some(loc);
                                                }
                                            }
                                            self.register_tailed_file(
                                                path,
                                                chatlogs_dir,
                                                ch,
                                                listener,
                                                true,
                                                false,
                                            );
                                        }
                                        local_added += 1;
                                    }
                                }
                            } else if other_added < 20 {
                                let matches_filter = allowed_channels.is_empty()
                                    || allowed_channels
                                        .iter()
                                        .any(|f| ch.to_lowercase().contains(&f.to_lowercase()));
                                if matches_filter {
                                    if !active_names.contains(&ch) {
                                        active_names.push(ch.clone());
                                    }
                                    if !self.tailed_files.contains_key(&path) {
                                        self.register_tailed_file(
                                            path,
                                            chatlogs_dir,
                                            ch,
                                            None,
                                            false,
                                            false,
                                        );
                                    }
                                    other_added += 1;
                                }
                            }
                        }
                    }
                }
            }

            // 2. Scan Gamelogs (for `Jumping from X to Y` / `Connecting to X` location tracking)
            if gamelogs_dir.is_dir()
                && let Ok(entries) = fs::read_dir(gamelogs_dir)
            {
                let mut gfiles: Vec<(SystemTime, PathBuf)> = Vec::new();
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                        continue;
                    }
                    if let Ok(meta) = entry.metadata()
                        && let Ok(mtime) = meta.modified()
                    {
                        gfiles.push((mtime, path));
                    }
                }
                gfiles.sort_by_key(|a| std::cmp::Reverse(a.0));
                for (_, path) in gfiles.into_iter().take(max_locals) {
                    if !self.tailed_files.contains_key(&path) {
                        let (listener, _) = read_header_metadata(&path);
                        if let Some(ref pilot) = listener
                            && !self
                                .discovered_characters
                                .iter()
                                .any(|c| c.eq_ignore_ascii_case(pilot))
                        {
                            self.discovered_characters.push(pilot.clone());
                        }
                        self.register_tailed_file(
                            path,
                            gamelogs_dir,
                            "Gamelog".to_string(),
                            listener,
                            false,
                            true,
                        );
                    }
                }
            }

            // Prune stale files untouched for > 2 hours
            let now = Instant::now();
            self.tailed_files
                .retain(|_, tf| now.duration_since(tf.last_activity) < Duration::from_secs(7200));
            active_tailed_channels = Some(active_names);
        }

        let mut raw_reports = Vec::new();
        for tf in self.tailed_files.values_mut() {
            // Path was canonicalized & verified under root_dir at registration time;
            // only do a cheap symlink check here instead of calling fs::canonicalize() twice every 250ms.
            let Ok(sym_meta) = fs::symlink_metadata(&tf.path) else {
                continue;
            };
            if !sym_meta.is_file() || sym_meta.file_type().is_symlink() {
                continue;
            }
            let Ok(mut file) = File::open(&tf.path) else {
                continue;
            };
            let Ok(meta) = file.metadata() else {
                continue;
            };
            let len = meta.len();
            if len < tf.offset {
                tf.offset = 0;
                tf.decoder.reset();
            }
            if len == tf.offset {
                continue;
            }
            if file.seek(SeekFrom::Start(tf.offset)).is_err() {
                continue;
            }
            let to_read = (len - tf.offset).min(131_072) as usize;
            let mut buf = vec![0u8; to_read];
            if let Ok(n) = file.read(&mut buf) {
                buf.truncate(n);
                tf.offset += n as u64;
                tf.last_activity = Instant::now();
                let lines = tf.decoder.feed(&buf);
                let char_matches = !restrict_char
                    || tf
                        .listener
                        .as_deref()
                        .map(|p| p.eq_ignore_ascii_case(filter_char))
                        .unwrap_or(true);
                let emit_intel = !tf.is_gamelog && (!tf.is_local || allow_local_as_intel);

                for line in lines {
                    if (tf.is_local || tf.is_gamelog)
                        && let Some((loc, _)) = parse_location_line(&line)
                    {
                        if let Some(ref pilot) = tf.listener {
                            self.character_locations.insert(pilot.clone(), loc.clone());
                        }
                        if char_matches {
                            new_location = Some(loc);
                        }
                    }
                    if emit_intel
                        && let Some(rep) = parse_intel_line(&line, &tf.channel, pilot_system)
                    {
                        raw_reports.push(rep);
                    }
                }
            }
        }

        IntelPollBatch {
            new_location,
            raw_reports,
            active_tailed_channels,
            discovered_characters: self.discovered_characters.clone(),
            character_locations: self
                .character_locations
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }

    fn register_tailed_file(
        &mut self,
        path: PathBuf,
        root_dir: &Path,
        channel: String,
        listener: Option<String>,
        is_local: bool,
        is_gamelog: bool,
    ) {
        // Validate containment & symlink safety once at registration time
        if !is_safe_log_file_under(&path, root_dir) {
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::LogPathBlocked,
                "IntelLogTailer::register_tailed_file",
                &format!("Blocked unsafe log path: {}", path.display()),
            );
            return;
        }
        let mut decoder = IncrementalLogDecoder::new();
        let initial_offset = if let Ok(mut file) = File::open(&path) {
            let len = file.metadata().map(|m| m.len()).unwrap_or(0);
            let desired = if !is_local && !is_gamelog {
                len.saturating_sub(8192)
            } else {
                len
            };
            let (enc, aligned) = detect_file_encoding_and_align(&mut file, desired);
            decoder.set_encoding(enc);
            aligned
        } else {
            0
        };

        self.tailed_files.insert(
            path.clone(),
            TailedFile {
                path,
                channel,
                listener,
                is_local,
                is_gamelog,
                offset: initial_offset,
                last_activity: Instant::now(),
                decoder,
            },
        );
    }
}

pub struct IntelService {
    pub reports: VecDeque<IntelReport>,
    /// Derived per-system aggregate threat summary (max threat + summed pilots)
    /// kept synchronized with `active_reports_by_system`.
    pub active_threats: HashMap<String, IntelReport>,
    /// Up to 200 individual active reports per system for gradual threat demotion.
    active_reports_by_system: HashMap<String, VecDeque<IntelReport>>,
    /// 25-second deduplication cache for multiboxed intel clients.
    dedup_cache: HashMap<(String, String, String, String), Instant>,
    pub pilot_system: String,
    pub pilot_location_known: bool,
    pub character_locations: HashMap<String, String>,
    pub active_tailed_channels: Vec<String>,
    pub ttl_minutes: u64,
    pub alert_max_hops: usize,
    pub monitoring_active: bool,
    pub last_alert_banner: Option<String>,
    pub discovered_characters: Vec<String>,
    tailer: IntelLogTailer,
}

impl Default for IntelService {
    fn default() -> Self {
        Self::new("Jita", 15, 5)
    }
}

impl IntelService {
    pub fn new(pilot_system: &str, ttl_minutes: u64, alert_max_hops: usize) -> Self {
        Self {
            reports: VecDeque::with_capacity(500),
            active_threats: HashMap::new(),
            active_reports_by_system: HashMap::new(),
            dedup_cache: HashMap::new(),
            pilot_system: pilot_system.to_string(),
            pilot_location_known: !pilot_system.trim().is_empty(),
            character_locations: HashMap::new(),
            active_tailed_channels: Vec::new(),
            ttl_minutes,
            alert_max_hops,
            monitoring_active: false,
            last_alert_banner: None,
            discovered_characters: Vec::new(),
            tailer: IntelLogTailer::new(),
        }
    }

    /// Clear all active feed items, threat aggregates, and dedup cache.
    pub fn clear(&mut self) {
        self.reports.clear();
        self.active_threats.clear();
        self.active_reports_by_system.clear();
        self.dedup_cache.clear();
        self.last_alert_banner = None;
    }

    /// Recompute the aggregate `active_threats` entry for `system` from its active report queue.
    fn rebuild_system_aggregate(&mut self, system: &str) {
        let Some(queue) = self.active_reports_by_system.get(system) else {
            self.active_threats.remove(system);
            return;
        };
        let Some(mut best) = queue.back().cloned() else {
            self.active_threats.remove(system);
            return;
        };
        let mut max_threat = ThreatLevel::Clear;
        let mut total_pilots = 0usize;
        let mut any_cyno = false;
        let mut any_bubble = false;
        for r in queue {
            if r.threat_level > max_threat {
                max_threat = r.threat_level;
            }
            total_pilots = total_pilots.saturating_add(r.pilot_count);
            any_cyno |= r.has_cyno;
            any_bubble |= r.has_bubble;
        }
        best.threat_level = max_threat;
        best.pilot_count = total_pilots.min(500);
        best.has_cyno = any_cyno;
        best.has_bubble = any_bubble;
        self.active_threats.insert(system.to_string(), best);
    }

    /// Ingest an intel report with 25s multibox deduplication and multi-report aggregation.
    /// Returns `true` if the report was accepted (not a duplicate).
    pub fn ingest_report(&mut self, mut report: IntelReport) -> bool {
        let now = Instant::now();
        // 25s deduplication for live tailed channels (allow repeated Manual test pings)
        if !report.channel.eq_ignore_ascii_case("Manual") {
            let key = (
                report.channel.to_ascii_lowercase(),
                report.reporter.to_ascii_lowercase(),
                report.timestamp_str.clone(),
                report.raw_message.to_ascii_lowercase(),
            );
            if let Some(&prev) = self.dedup_cache.get(&key)
                && now.duration_since(prev) < Duration::from_secs(25)
            {
                return false;
            }
            self.dedup_cache.insert(key, now);
            if self.dedup_cache.len() > 512 {
                self.dedup_cache
                    .retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(60));
            }
        }

        if report.hops_from_pilot.is_none() && !self.pilot_system.is_empty() {
            report.hops_from_pilot =
                eve_map().hop_distance(&self.pilot_system, &report.system_name, 15);
        }

        let sys = report.system_name.clone();
        if report.is_clear {
            self.active_reports_by_system.remove(&sys);
            self.active_threats.remove(&sys);
        } else {
            if let Some(hops) = report.hops_from_pilot
                && hops <= self.alert_max_hops
                && report.threat_level >= ThreatLevel::Elevated
            {
                self.last_alert_banner = Some(format!(
                    "[{}] {} ({} jumps): {}",
                    report.threat_level.as_str(),
                    report.system_name,
                    hops,
                    report.raw_message
                ));
            }
            let queue = self
                .active_reports_by_system
                .entry(sys.clone())
                .or_default();
            queue.push_back(report.clone());
            while queue.len() > 200 {
                queue.pop_front();
            }
            self.rebuild_system_aggregate(&sys);

            // Bound tracked systems to 200 entries
            if self.active_threats.len() > 200 {
                self.expire_old_threats();
                while self.active_threats.len() > 200 {
                    if let Some(oldest_key) = self
                        .active_threats
                        .iter()
                        .min_by_key(|(_, r)| r.received_at)
                        .map(|(k, _)| k.clone())
                    {
                        self.active_reports_by_system.remove(&oldest_key);
                        self.active_threats.remove(&oldest_key);
                    } else {
                        break;
                    }
                }
            }
        }

        self.reports.push_front(report);
        while self.reports.len() > 400 {
            self.reports.pop_back();
        }
        true
    }

    /// Expire reports older than `ttl_minutes`, demoting per-system threats gracefully
    /// and removing expired cards from the UI feed. Returns systems that fully cleared.
    pub fn expire_old_threats(&mut self) -> Vec<String> {
        let ttl = Duration::from_secs(self.ttl_minutes.max(1) * 60);
        let now = Instant::now();
        let mut cleared_systems = Vec::new();
        let mut changed_systems = Vec::new();

        for (sys, queue) in &mut self.active_reports_by_system {
            let before = queue.len();
            queue.retain(|r| now.duration_since(r.received_at) < ttl);
            if queue.len() != before {
                changed_systems.push(sys.clone());
                if queue.is_empty() {
                    cleared_systems.push(sys.clone());
                }
            }
        }
        self.active_reports_by_system.retain(|_, q| !q.is_empty());
        for sys in changed_systems {
            self.rebuild_system_aggregate(&sys);
        }

        // Also prune expired entries from the UI feed
        self.reports
            .retain(|r| now.duration_since(r.received_at) < ttl);

        cleared_systems
    }

    pub fn recompute_hops(&mut self) {
        let map = eve_map();
        for rep in &mut self.reports {
            rep.hops_from_pilot = map.hop_distance(&self.pilot_system, &rep.system_name, 15);
        }
        for rep in self.active_threats.values_mut() {
            rep.hops_from_pilot = map.hop_distance(&self.pilot_system, &rep.system_name, 15);
        }
        for q in self.active_reports_by_system.values_mut() {
            for rep in q {
                rep.hops_from_pilot = map.hop_distance(&self.pilot_system, &rep.system_name, 15);
            }
        }
    }

    /// Backwards-compatible chatlog polling wrapper (Local not parsed as intel by default).
    pub fn poll_chatlogs(
        &mut self,
        chatlogs_dir: &Path,
        allowed_channels: &[String],
        monitored_character: &str,
        max_multibox_clients: usize,
    ) -> (Option<String>, Vec<IntelReport>) {
        let gamelogs_dir = chatlogs_dir
            .parent()
            .map(|p| p.join("Gamelogs"))
            .unwrap_or_else(|| PathBuf::from("Gamelogs"));
        let allow_local_as_intel = allowed_channels.is_empty()
            || (allowed_channels.len() == 1 && allowed_channels[0].eq_ignore_ascii_case("local"));
        self.poll_logs(
            chatlogs_dir,
            &gamelogs_dir,
            allowed_channels,
            allow_local_as_intel,
            monitored_character,
            max_multibox_clients,
        )
    }

    /// Apply a batch produced by `IntelLogTailer` (either from a background worker
    /// thread or synchronously via `poll_logs`) onto in-memory intel state.
    pub fn apply_poll_batch(
        &mut self,
        batch: IntelPollBatch,
    ) -> (Option<String>, Vec<IntelReport>) {
        for ch in batch.discovered_characters {
            if !self
                .discovered_characters
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&ch))
            {
                self.discovered_characters.push(ch);
            }
        }
        for (pilot, loc) in batch.character_locations {
            self.character_locations.insert(pilot, loc);
        }
        if let Some(active) = batch.active_tailed_channels {
            self.active_tailed_channels = active;
        }
        if let Some(ref loc) = batch.new_location {
            self.pilot_location_known = true;
            if self.pilot_system != *loc {
                self.pilot_system = loc.clone();
                self.recompute_hops();
            }
        }

        let mut ingested = Vec::with_capacity(batch.raw_reports.len());
        for mut rep in batch.raw_reports {
            if rep.hops_from_pilot.is_none() && !self.pilot_system.is_empty() {
                rep.hops_from_pilot =
                    eve_map().hop_distance(&self.pilot_system, &rep.system_name, 15);
            }
            if self.ingest_report(rep.clone()) {
                ingested.push(rep);
            }
        }

        (batch.new_location, ingested)
    }

    /// Poll EVE Chatlogs AND Gamelogs directories synchronously (used by tests and CLI).
    pub fn poll_logs(
        &mut self,
        chatlogs_dir: &Path,
        gamelogs_dir: &Path,
        allowed_channels: &[String],
        allow_local_as_intel: bool,
        monitored_character: &str,
        max_multibox_clients: usize,
    ) -> (Option<String>, Vec<IntelReport>) {
        let _ = self.expire_old_threats();
        if !self.monitoring_active {
            return (None, Vec::new());
        }
        let batch = self.tailer.poll(IntelPollParams {
            chatlogs_dir,
            gamelogs_dir,
            allowed_channels,
            allow_local_as_intel,
            monitored_character,
            max_multibox_clients,
            pilot_system: &self.pilot_system,
        });
        self.apply_poll_batch(batch)
    }
}
