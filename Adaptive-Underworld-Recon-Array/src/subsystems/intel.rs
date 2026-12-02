// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Live Intel Radar Subsystem:
// - Real-time EVE Chatlog directory tailer (UTF-16/UTF-8 safe, Local prioritized)
// - Channel name extraction preserving underscores
// - Location tracking supporting positive & negative system IDs
// - Multi-word solar system parser & EVE System noise filter
// - Threat tier classification (CLEAR, LOW, ELEVATED, HIGH, CRITICAL)
// - Configurable TTL intel expiration & hop-range proximity alerts

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{clamp_text, is_safe_log_file, strip_control_chars, IncrementalLogDecoder};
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
    pub raw_message: String,
    pub pilot_count: usize,
    pub has_cyno: bool,
    pub has_bubble: bool,
    pub is_clear: bool,
    pub hops_from_pilot: Option<usize>,
}

struct IntelRegexes {
    chat_line: Regex,
    channel_date_split: Regex,
    channel_id: Regex,
    local_change: Regex,
    count_plus_pre: Regex,
    count_plus_post: Regex,
    count_kw: Regex,
    count_x: Regex,
    clear: Regex,
    clear_negated: Regex,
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
        chat_line: Regex::new(
            r"^\[\s*(\d{4}\.\d{2}\.\d{2}\s+\d{2}:\d{2}:\d{2})\s*\]\s*([^>]+?)\s*>\s*(.+)$",
        )
        .unwrap(),
        channel_date_split: Regex::new(r"_\d{8}_\d{6}").unwrap(),
        channel_id: Regex::new(r"Channel ID:\s*\(\('[^']+',\s*(-?\d+)\)\)").unwrap(),
        local_change: Regex::new(r"(?i)Channel changed to Local\s*:\s*(.+)$").unwrap(),
        count_plus_pre: Regex::new(r"\+\s*(\d{1,3})\b").unwrap(),
        count_plus_post: Regex::new(r"\b(\d{1,3})\s*\+").unwrap(),
        count_kw: Regex::new(
            r"(?i)\b(\d{1,3})\s*(?:x|hostiles?|reds?|pilots?|gang|man|fleet|ships?)\b|\b(?:spike|plus|gang|fleet)\s*(\d{1,3})\b",
        )
        .unwrap(),
        count_x: Regex::new(r"(?i)\bx\s*(\d{1,3})\b").unwrap(),
        clear: Regex::new(r"(?i)\b(?:clear|clr|clean|safe)\b").unwrap(),
        clear_negated: Regex::new(
            r"(?i)\b(?:not|no\s+longer|isn'?t|ain'?t|never|hardly)\s+(?:clear|clr|clean|safe)\b|\bunsafe\b|\bnot\s+safe\b",
        )
        .unwrap(),
        cyno: Regex::new(r"(?i)\b(?:cyno|cynos|cynou|lit|beacon|dropper|hotdrop|hot-drop)\b")
            .unwrap(),
        bubble: Regex::new(r"(?i)\b(?:bubble|bubbled|bubbles|drag)\b").unwrap(),
        super_intensifier: Regex::new(
            r"(?i)\bsuper\s+(?:quiet|hot|close|fast|slow|bad|good|nice|easy|hard|low|high|busy|empty|dead|safe|clear|calm|cool|late|early|long|short|far|near|active|stacked|boring)\b",
        )
        .unwrap(),
        capital_kw: Regex::new(
            r"(?i)\b(?:titans?|supercarriers?|supers?|dreadnoughts?|dreads?|carriers?|fax(?:es)?|rorquals?|capitals?)\b",
        )
        .unwrap(),
        battleship_kw: Regex::new(
            r"(?i)\b(?:battleships?|bs|marauders?|blops|black ops)\b",
        )
        .unwrap(),
        medium_kw: Regex::new(
            r"(?i)\b(?:battlecruisers?|bc|cruisers?|hacs?|t3cs?|recons?|command ships?|destroyers?|dictors?|interdictors?|hics?)\b",
        )
        .unwrap(),
        frigate_kw: Regex::new(
            r"(?i)\b(?:frigates?|frigs?|interceptors?|ceptors?|afs?|covops|bombers?|eas|shuttles?|corvettes?)\b",
        )
        .unwrap(),
        html_tags: Regex::new(r"<[^>]+>").unwrap(),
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

/// Extract channel name from EVE log filename without truncating underscores.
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

/// Extract pilot solar system location from Local chatlog lines.
/// Anti-spoofing: rejects player chat lines (any `speaker >` other than `EVE System`).
pub fn parse_location_line(line: &str) -> Option<(String, Option<i64>)> {
    let clean = strip_control_chars(line);
    let trimmed = clean.trim();
    if let Some(cap) = re().chat_line.captures(trimmed) {
        let speaker = cap[2].trim();
        if !speaker.eq_ignore_ascii_case("EVE System") {
            return None;
        }
    }
    if let Some(cap) = re().local_change.captures(trimmed) {
        let sys_raw = cap[1].trim();
        if let Some((id, sys)) = eve_map().lookup_system(sys_raw) {
            return Some((sys.name.clone(), Some(id)));
        }
        if !sys_raw.is_empty() {
            return Some((sys_raw.to_string(), None));
        }
    }
    if let Some(cap) = re().channel_id.captures(trimmed) {
        if let Ok(sid) = cap[1].parse::<i64>() {
            let abs_id = sid.abs();
            if abs_id > 30_000_000 {
                if let Some(name) = eve_map().system_name(abs_id) {
                    return Some((name.to_string(), Some(abs_id)));
                }
            }
        }
    }
    None
}

pub fn extract_pilot_count(text: &str) -> usize {
    if !text.chars().any(|c| c.is_ascii_digit()) {
        return 1;
    }
    let rx = re();
    if let Some(c) = rx.count_plus_pre.captures(text) {
        if let Ok(n) = c[1].parse::<usize>() {
            return n.clamp(1, 500);
        }
    }
    if let Some(c) = rx.count_plus_post.captures(text) {
        if let Ok(n) = c[1].parse::<usize>() {
            return n.clamp(1, 500);
        }
    }
    if let Some(c) = rx.count_kw.captures(text) {
        let s = c.get(1).or_else(|| c.get(2)).map(|m| m.as_str()).unwrap_or("1");
        if let Ok(n) = s.parse::<usize>() {
            return n.clamp(1, 500);
        }
    }
    if let Some(c) = rx.count_x.captures(text) {
        if let Ok(n) = c[1].parse::<usize>() {
            return n.clamp(1, 500);
        }
    }
    1
}

/// Parse a single EVE chat line into an IntelReport if it references a solar system.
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
    let (time_str, speaker, message) = if let Some(cap) = rx.chat_line.captures(trimmed) {
        (
            cap[1].trim().to_string(),
            cap[2].trim().to_string(),
            rx.html_tags.replace_all(&cap[3], "").trim().to_string(),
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

    // Find solar system (multi-word names checked first)
    let map = eve_map();
    let mut matched_system: Option<String> = None;
    for (mw_low, mw_canon) in &map.multi_word_names_lower {
        if msg_lower.contains(mw_low.as_str()) {
            matched_system = Some(mw_canon.clone());
            break;
        }
    }
    if matched_system.is_none() {
        for raw_tok in message.split_whitespace() {
            let tok = raw_tok.trim_matches(|c: char| {
                !c.is_alphanumeric() && c != '-'
            });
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
    let raw_count = extract_pilot_count(&message);

    // Detect mentioned ship hulls
    let mut ships = Vec::new();
    let data = eve_data();
    for tok in message.split_whitespace() {
        let clean_tok = tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        if let Some((canon, _)) = data.lookup_ship(clean_tok) {
            let s = canon.to_string();
            if !ships.contains(&s) {
                ships.push(s);
            }
        }
    }

    // Clear negation & hostile override: negated clear ("not clear", "unsafe") or
    // explicit hostile indicators (ships, cyno, bubble, count > 1) override CLEAR.
    let has_explicit_hostile = has_cyno || has_bubble || !ships.is_empty() || raw_count > 1;
    let is_clear = rx.clear.is_match(&message) && !rx.clear_negated.is_match(&message) && !has_explicit_hostile;
    let pilot_count = if is_clear { 0 } else { raw_count };

    let sanitized_for_cap = rx.super_intensifier.replace_all(&message, "");
    let has_capital = rx.capital_kw.is_match(&sanitized_for_cap);
    let has_bs = rx.battleship_kw.is_match(&message);
    let has_med = rx.medium_kw.is_match(&message);
    let has_frig = rx.frigate_kw.is_match(&message);

    let threat_level = if is_clear {
        ThreatLevel::Clear
    } else if has_cyno || has_capital || pilot_count >= 15 {
        ThreatLevel::Critical
    } else if has_bubble || has_bs || pilot_count >= 6 {
        ThreatLevel::High
    } else if has_med || pilot_count >= 2 || !ships.is_empty() {
        ThreatLevel::Elevated
    } else if has_frig {
        ThreatLevel::Low
    } else {
        ThreatLevel::Low
    };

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
        raw_message: message,
        pilot_count,
        has_cyno,
        has_bubble,
        is_clear,
        hops_from_pilot,
    })
}

/// Read the `Listener: <PilotName>` header from the top of an EVE Chatlog/Gamelog file.
pub fn read_listener_from_log_header(path: &Path) -> Option<String> {
    if !is_safe_log_file(path) {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 1024];
    let n = file.read(&mut buf).ok()?;
    if n == 0 {
        return None;
    }
    let mut dec = IncrementalLogDecoder::new();
    let lines = dec.feed(&buf[..n]);
    for line in lines {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Listener:").or_else(|| {
            let low = trimmed.to_ascii_lowercase();
            low.strip_prefix("listener:").map(|_| &trimmed[9..])
        }) {
            let pilot = rest.trim();
            if !pilot.is_empty() && !pilot.eq_ignore_ascii_case("unknown") {
                return Some(pilot.to_string());
            }
        }
    }
    None
}

struct TailedFile {
    path: PathBuf,
    channel: String,
    listener: Option<String>,
    offset: u64,
    decoder: IncrementalLogDecoder,
}

pub struct IntelService {
    pub reports: VecDeque<IntelReport>,
    pub active_threats: HashMap<String, IntelReport>,
    pub pilot_system: String,
    pub ttl_minutes: u64,
    pub alert_max_hops: usize,
    pub monitoring_active: bool,
    pub last_alert_banner: Option<String>,
    pub discovered_characters: Vec<String>,
    tailed_files: HashMap<PathBuf, TailedFile>,
    last_scan: Instant,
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
            pilot_system: pilot_system.to_string(),
            ttl_minutes,
            alert_max_hops,
            monitoring_active: false,
            last_alert_banner: None,
            discovered_characters: Vec::new(),
            tailed_files: HashMap::new(),
            last_scan: Instant::now() - Duration::from_secs(60),
        }
    }

    pub fn ingest_report(&mut self, mut report: IntelReport) {
        if report.hops_from_pilot.is_none() && !self.pilot_system.is_empty() {
            report.hops_from_pilot = eve_map().hop_distance(&self.pilot_system, &report.system_name, 15);
        }

        if report.is_clear {
            self.active_threats.remove(&report.system_name);
        } else {
            if let Some(hops) = report.hops_from_pilot {
                if hops <= self.alert_max_hops && report.threat_level >= ThreatLevel::Elevated {
                    self.last_alert_banner = Some(format!(
                        "[{}] {} ({} jumps): {}",
                        report.threat_level.as_str(),
                        report.system_name,
                        hops,
                        report.raw_message
                    ));
                }
            }
            self.active_threats
                .insert(report.system_name.clone(), report.clone());
            // Bound active_threats to 200 entries with inline expiration pruning
            if self.active_threats.len() > 200 {
                self.expire_old_threats();
                while self.active_threats.len() > 200 {
                    if let Some(oldest_key) = self
                        .active_threats
                        .iter()
                        .min_by_key(|(_, r)| r.received_at)
                        .map(|(k, _)| k.clone())
                    {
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
    }

    pub fn expire_old_threats(&mut self) {
        let ttl = Duration::from_secs(self.ttl_minutes.max(1) * 60);
        let now = Instant::now();
        self.active_threats
            .retain(|_, rep| now.duration_since(rep.received_at) < ttl);
    }

    pub fn recompute_hops(&mut self) {
        let map = eve_map();
        for rep in &mut self.reports {
            rep.hops_from_pilot = map.hop_distance(&self.pilot_system, &rep.system_name, 15);
        }
        for rep in self.active_threats.values_mut() {
            rep.hops_from_pilot = map.hop_distance(&self.pilot_system, &rep.system_name, 15);
        }
    }

    /// Poll EVE Chatlogs directory for new lines (call periodically from UI/timer).
    /// Prioritizes Local channels so they are never starved by high-volume intel logs,
    /// discovers logged-in characters via `Listener:` headers, and returns any newly
    /// detected pilot location plus newly ingested intel reports.
    pub fn poll_chatlogs(
        &mut self,
        chatlogs_dir: &Path,
        allowed_channels: &[String],
        monitored_character: &str,
        max_multibox_clients: usize,
    ) -> (Option<String>, Vec<IntelReport>) {
        self.expire_old_threats();
        if !self.monitoring_active || !chatlogs_dir.is_dir() {
            return (None, Vec::new());
        }

        let mut new_location: Option<String> = None;
        let max_locals = max_multibox_clients.clamp(1, 16);
        let filter_char = monitored_character.trim();
        let restrict_char = !filter_char.is_empty() && !filter_char.eq_ignore_ascii_case("Auto");

        // Rescan directory every 4 seconds using fast read_dir
        if self.last_scan.elapsed() >= Duration::from_secs(4) {
            self.last_scan = Instant::now();
            if let Ok(entries) = fs::read_dir(chatlogs_dir) {
                let mut candidates: Vec<(SystemTime, PathBuf, String)> = Vec::new();
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                        continue;
                    }
                    if let Ok(meta) = entry.metadata() {
                        if let Ok(mtime) = meta.modified() {
                            let ch = extract_channel_name(&path);
                            candidates.push((mtime, path, ch));
                        }
                    }
                }
                // Sort newest first
                candidates.sort_by(|a, b| b.0.cmp(&a.0));

                // Separate Local (always tracked, up to max_multibox_clients) + top 8 matching intel channels
                let mut selected: Vec<(PathBuf, String, Option<String>)> = Vec::new();
                let mut local_added = 0;
                let mut other_added = 0;
                for (_, path, ch) in candidates {
                    let is_local = ch.eq_ignore_ascii_case("Local");
                    if is_local {
                        if local_added < max_locals * 2 {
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
                            if local_added < max_locals {
                                selected.push((path, ch, listener));
                                local_added += 1;
                            }
                        }
                    } else if other_added < 8 {
                        let matches_filter = allowed_channels.is_empty()
                            || allowed_channels
                                .iter()
                                .any(|f| ch.to_lowercase().contains(&f.to_lowercase()));
                        if matches_filter {
                            selected.push((path, ch, None));
                            other_added += 1;
                        }
                    }
                }

                for (path, ch, listener) in selected {
                    self.tailed_files.entry(path.clone()).or_insert_with(|| {
                        let initial_len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                        TailedFile {
                            path,
                            channel: ch,
                            listener,
                            offset: initial_len,
                            decoder: IncrementalLogDecoder::new(),
                        }
                    });
                }
            }
        }

        let mut new_reports = Vec::new();
        for tf in self.tailed_files.values_mut() {
            if !is_safe_log_file(&tf.path) {
                continue;
            }
            let Ok(mut file) = File::open(&tf.path) else {
                continue;
            };
            let Ok(meta) = file.metadata() else {
                continue;
            };
            let len = meta.len();
            if len <= tf.offset {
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
                let lines = tf.decoder.feed(&buf);
                let char_matches = !restrict_char
                    || tf
                        .listener
                        .as_deref()
                        .map(|p| p.eq_ignore_ascii_case(filter_char))
                        .unwrap_or(true);
                for line in lines {
                    if tf.channel.eq_ignore_ascii_case("Local") && char_matches {
                        if let Some((loc, _)) = parse_location_line(&line) {
                            new_location = Some(loc);
                        }
                    }
                    if let Some(rep) = parse_intel_line(&line, &tf.channel, &self.pilot_system) {
                        new_reports.push(rep);
                    }
                }
            }
        }

        if let Some(ref loc) = new_location {
            if self.pilot_system != *loc {
                self.pilot_system = loc.clone();
                self.recompute_hops();
            }
        }
        let mut ingested = Vec::with_capacity(new_reports.len());
        for mut rep in new_reports {
            if rep.hops_from_pilot.is_none() && !self.pilot_system.is_empty() {
                rep.hops_from_pilot = eve_map().hop_distance(&self.pilot_system, &rep.system_name, 15);
            }
            ingested.push(rep.clone());
            self.ingest_report(rep);
        }

        (new_location, ingested)
    }
}
