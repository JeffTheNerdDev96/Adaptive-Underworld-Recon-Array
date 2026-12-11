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

use crate::core::eve_data::ships_data;
use crate::core::fast_hash::FxHashSet;
use crate::core::input_safety::{
    IncrementalLogDecoder, LogEncoding, MAX_SAFE_LOG_BYTES, clamp_text,
    detect_file_encoding_and_align, is_safe_log_file, is_safe_log_file_under,
    is_safe_log_file_under_canonical, strip_control_chars,
};
use crate::subsystems::map::eve_map;
use chrono::{DateTime, Utc};
use regex::Regex;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

/// Severity tier assigned to an incoming intel report or aggregated system threat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThreatLevel {
    /// System reported clear of hostiles.
    Clear,
    /// Low-severity local activity without explicit escalation signals.
    Low,
    /// Moderate threat such as small gangs or medium hull classes.
    Elevated,
    /// High threat such as bubbles, battleships, or medium fleets.
    High,
    /// Critical threat such as cynos, capitals, or large fleets (15+).
    Critical,
}

impl ThreatLevel {
    /// Return the uppercase display label for this threat level.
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

/// Structured intel report parsed from an EVE chatlog line or manual entry.
#[derive(Debug, Clone)]
pub struct IntelReport {
    /// Canonical EVE solar system name referenced by the report.
    pub system_name: String,
    /// Character name of the reporting pilot (or `"Manual"`).
    pub reporter: String,
    /// Source intel channel name.
    pub channel: String,
    /// Timestamp string extracted from the log line.
    pub timestamp_str: String,
    /// Monotonic local instant when the report was parsed.
    pub received_at: Instant,
    /// Wall-clock UTC timestamp when the report was parsed.
    pub received_utc: DateTime<Utc>,
    /// Computed threat severity tier.
    pub threat_level: ThreatLevel,
    /// Canonical ship hull names detected in the message.
    pub ship_classes: Vec<String>,
    /// Tactical summary pills (e.g. `"CYNO LIT"`, `"BUBBLE ON GATE"`).
    pub status_flags: Vec<String>,
    /// Sanitized message body with HTML tags removed.
    pub raw_message: String,
    /// Estimated hostile pilot count (0 when `is_clear` is true).
    pub pilot_count: usize,
    /// Whether cyno/hotdrop keywords were detected.
    pub has_cyno: bool,
    /// Whether interdiction bubble keywords were detected.
    pub has_bubble: bool,
    /// Whether no-visual (`NV`) keywords were detected.
    pub is_nv: bool,
    /// Whether the report marks the system as clear.
    pub is_clear: bool,
    /// Jump distance from the pilot's current system (up to 15 hops), if known.
    pub hops_from_pilot: Option<usize>,
}

/// Compiled static regular expressions shared across intel and location parsing.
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

/// Lazily initialize and return the static intel regex registry.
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

/// Substrings identifying EVE client session/header noise that must never trigger intel alerts.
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

/// EVE server cluster names ignored when parsing `Connecting to ...` location lines.
const SERVER_NOISE: &[&str] = &[
    "tranquility",
    "singularity",
    "serenity",
    "duality",
    "thunderdome",
];

/// Fast-path ASCII tokens indicating a line may carry a pilot location update.
const LOCATION_HINTS: &[&[u8]] = &[
    b"channel changed",
    b"channel id",
    b"jumping from",
    b"connecting to",
    b"listener:",
];

/// Ship class substrings mapped to the capital threat tier.
const CAPITAL_TIER_TERMS: &[&[u8]] = &[
    b"titan",
    b"supercarrier",
    b"dreadnought",
    b"carrier",
    b"force auxiliary",
    b"capital",
    b"rorqual",
];

/// Ship class substrings mapped to the battleship threat tier.
const BATTLESHIP_TIER_TERMS: &[&[u8]] = &[b"battleship", b"marauder", b"black ops"];

/// Ship class substrings mapped to the medium hull threat tier.
const MEDIUM_TIER_TERMS: &[&[u8]] = &[
    b"cruiser",
    b"battlecruiser",
    b"command ship",
    b"recon",
    b"logistics",
    b"interdictor",
    b"destroyer",
];

/// Ship class substrings mapped to the frigate/small hull threat tier.
const FRIGATE_TIER_TERMS: &[&[u8]] = &[
    b"frigate",
    b"interceptor",
    b"bomber",
    b"covert",
    b"electronic attack",
    b"shuttle",
    b"corvette",
];

/// Return `true` if `haystack` contains the lowercase ASCII `needle_lower` case-insensitively.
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

/// Return `true` if `haystack` contains any lowercase ASCII needle in `needles`.
#[inline]
fn contains_any_ascii_icase(haystack: &[u8], needles: &[&[u8]]) -> bool {
    needles
        .iter()
        .any(|needle| contains_ascii_icase(haystack, needle))
}

/// Perform a case-insensitive substring check with a zero-allocation ASCII fast path.
#[inline]
fn contains_icase(haystack: &str, needle: &str) -> bool {
    if needle.is_ascii() && haystack.is_ascii() {
        let mut stack = [0u8; 128];
        let nb = needle.as_bytes();
        if nb.len() <= stack.len() {
            for (dst, &src) in stack[..nb.len()].iter_mut().zip(nb) {
                *dst = src.to_ascii_lowercase();
            }
            return contains_ascii_icase(haystack.as_bytes(), &stack[..nb.len()]);
        }
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// Strip ASCII control characters (except tab/newline) only when present, avoiding allocation otherwise.
#[inline]
fn strip_control_chars_cow(text: &str) -> Cow<'_, str> {
    if text.bytes().any(|b| b < 0x20 && b != b'\t' && b != b'\n') {
        Cow::Owned(strip_control_chars(text))
    } else {
        Cow::Borrowed(text)
    }
}

/// Strip HTML tags and trim surrounding whitespace, borrowing when no `<` is present.
#[inline]
fn strip_html_tags_cow<'a>(text: &'a str, rx: &IntelRegexes) -> Cow<'a, str> {
    let trimmed = text.trim();
    if trimmed.contains('<') {
        Cow::Owned(rx.html_tags.replace_all(trimmed, "").trim().to_string())
    } else {
        Cow::Borrowed(trimmed)
    }
}

/// Clamp `text` to `max_chars` bytes/characters without allocating when already within the bound.
#[inline]
fn clamp_text_cow(text: &str, max_chars: usize) -> Cow<'_, str> {
    if text.len() <= max_chars {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(clamp_text(text, max_chars))
    }
}

/// Join `tokens` with single spaces using a stack buffer when <= 128 bytes and pass the phrase to `f`.
#[inline]
fn with_joined_tokens<R>(tokens: &[&str], f: impl FnOnce(&str) -> R) -> R {
    let mut total_len = tokens.len().saturating_sub(1);
    for tok in tokens {
        total_len += tok.len();
    }
    if total_len <= 128 {
        let mut buf = [0u8; 128];
        let mut pos = 0usize;
        for (i, tok) in tokens.iter().enumerate() {
            if i > 0 {
                buf[pos] = b' ';
                pos += 1;
            }
            let tb = tok.as_bytes();
            buf[pos..pos + tb.len()].copy_from_slice(tb);
            pos += tb.len();
        }
        if let Ok(phrase) = std::str::from_utf8(&buf[..pos]) {
            return f(phrase);
        }
    }
    let phrase = tokens.join(" ");
    f(&phrase)
}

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

/// Return `true` if `trimmed` is a player chat line (`Speaker > ...`) whose speaker is not `EVE System`.
fn is_spoofed_player_line(trimmed: &str, rx: &IntelRegexes) -> bool {
    if let Some(cap) = rx
        .chat_line_full
        .captures(trimmed)
        .or_else(|| rx.chat_line_short.captures(trimmed))
    {
        return !cap[2].trim().eq_ignore_ascii_case("EVE System");
    }
    if let Some(cap) = rx.chat_line_bare.captures(trimmed) {
        let speaker = cap[1].trim();
        return !speaker.eq_ignore_ascii_case("EVE System") && !speaker.starts_with('[');
    }
    false
}

/// Resolve a `Channel ID: ...` header line to a canonical solar system name and ID.
fn parse_channel_id_location(trimmed: &str, rx: &IntelRegexes) -> Option<(String, Option<i64>)> {
    let cap = rx.channel_id.captures(trimmed)?;
    let id_str = cap.get(1).or_else(|| cap.get(2))?.as_str();
    let sid = id_str.parse::<i64>().ok()?;
    let abs_id = i64::try_from(sid.unsigned_abs()).ok()?;
    if abs_id <= 30_000_000 {
        return None;
    }
    let name = eve_map().system_name(abs_id)?;
    Some((name.to_string(), Some(abs_id)))
}

/// Match location-change patterns against a sanitized, non-spoofed log line.
fn match_location_pattern(trimmed: &str, rx: &IntelRegexes) -> Option<(String, Option<i64>)> {
    let map = eve_map();
    if let Some(cap) = rx.local_change.captures(trimmed) {
        let sys_raw = cap[1].trim().trim_end_matches(['.', '!', ' ']);
        if let Some((id, name)) = map.lookup_system_name(sys_raw) {
            return Some((name.to_string(), Some(id)));
        }
        if !sys_raw.is_empty() {
            return Some((sys_raw.to_string(), None));
        }
    }

    if let Some(loc) = parse_channel_id_location(trimmed, rx) {
        return Some(loc);
    }

    if let Some(cap) = rx.jumping_to.captures(trimmed) {
        let sys_raw = cap[1].trim();
        if let Some((id, name)) = map.lookup_system_name(sys_raw) {
            return Some((name.to_string(), Some(id)));
        }
    }

    if let Some(cap) = rx.connecting_to.captures(trimmed) {
        let sys_raw = cap[1].trim();
        let is_server_noise = SERVER_NOISE
            .iter()
            .any(|s| contains_ascii_icase(sys_raw.as_bytes(), s.as_bytes()));
        if !is_server_noise && let Some((id, name)) = map.lookup_system_name(sys_raw) {
            return Some((name.to_string(), Some(id)));
        }
    }

    None
}

/// Extract pilot solar system location from Local chatlog or Gamelog lines.
/// Anti-spoofing: rejects player chat lines (any `speaker >` other than `EVE System`).
pub fn parse_location_line(line: &str) -> Option<(String, Option<i64>)> {
    if !contains_any_ascii_icase(line.as_bytes(), LOCATION_HINTS) {
        return None;
    }

    let rx = re();
    let clean = strip_control_chars_cow(line);
    let trimmed = strip_html_tags_cow(&clean, rx);
    if is_spoofed_player_line(&trimmed, rx) {
        return None;
    }

    match_location_pattern(&trimmed, rx)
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

/// Extract the estimated hostile pilot count from an intel message, defaulting to `1`.
pub fn extract_pilot_count(text: &str) -> usize {
    extract_pilot_count_explicit(text).0
}

/// Tokenize a message into cleaned slices (preserving hyphens) for whole-word n-gram matching.
fn clean_token_slices(message: &str) -> Vec<&str> {
    message
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-'))
        .filter(|t| !t.is_empty())
        .collect()
}

/// Classify a ship class string into threat tier buckets (capital, battleship, medium, frigate).
fn classify_ship_tier(ship_class: &str) -> (bool, bool, bool, bool) {
    let b = ship_class.as_bytes();
    let is_cap = contains_any_ascii_icase(b, CAPITAL_TIER_TERMS);
    let is_bs = !is_cap && contains_any_ascii_icase(b, BATTLESHIP_TIER_TERMS);
    let is_med = !is_cap && !is_bs && contains_any_ascii_icase(b, MEDIUM_TIER_TERMS);
    let is_frig = !is_cap && !is_bs && !is_med && contains_any_ascii_icase(b, FRIGATE_TIER_TERMS);
    (is_cap, is_bs, is_med, is_frig)
}

/// Ship hulls and tier flags extracted from message tokens.
struct ParsedShipTokens {
    ships: Vec<String>,
    has_cap: bool,
    has_bs: bool,
    has_med: bool,
    has_frig: bool,
}

/// Consolidated threat and status signals derived from an intel message.
struct ThreatSignals {
    has_cyno: bool,
    has_bubble: bool,
    is_nv: bool,
    is_clear: bool,
    pilot_count: usize,
    has_capital: bool,
    has_bs: bool,
    has_med: bool,
    has_frig: bool,
    has_ships: bool,
}

/// Split a trimmed chat line into `(timestamp, speaker, message_body)`.
fn extract_chat_header<'a>(
    trimmed: &'a str,
    rx: &IntelRegexes,
) -> Option<(Cow<'a, str>, &'a str, &'a str)> {
    if let Some(cap) = rx
        .chat_line_full
        .captures(trimmed)
        .or_else(|| rx.chat_line_short.captures(trimmed))
    {
        return Some((
            Cow::Borrowed(cap.get(1)?.as_str().trim()),
            cap.get(2)?.as_str().trim(),
            cap.get(3)?.as_str(),
        ));
    }
    if let Some(cap) = rx.chat_line_bare.captures(trimmed) {
        return Some((
            Cow::Owned(Utc::now().format("%Y.%m.%d %H:%M:%S").to_string()),
            cap.get(1)?.as_str().trim(),
            cap.get(2)?.as_str(),
        ));
    }
    Some((
        Cow::Owned(Utc::now().format("%Y.%m.%d %H:%M:%S").to_string()),
        "Manual",
        trimmed,
    ))
}

/// Match a canonical EVE solar system name in `tokens` (4->2 word n-grams first, then single tokens).
fn match_system_in_tokens(tokens: &[&str]) -> Option<String> {
    let map = eve_map();
    for n in (2..=4).rev() {
        if tokens.len() < n {
            continue;
        }
        for window in tokens.windows(n) {
            if let Some(sys_name) = with_joined_tokens(window, |phrase| {
                map.lookup_system_name(phrase).map(|(_, name)| name)
            }) {
                return Some(sys_name.to_string());
            }
        }
    }
    for &tok in tokens {
        if tok.len() < 2 {
            continue;
        }
        if let Some((_, sys_name)) = map.lookup_system_name(tok) {
            return Some(sys_name.to_string());
        }
    }
    None
}

/// Scan `tokens` with greedy 4->1 n-gram matching to collect canonical ship hulls and tier flags.
fn extract_ship_tokens(tokens: &[&str]) -> ParsedShipTokens {
    let mut parsed = ParsedShipTokens {
        ships: Vec::new(),
        has_cap: false,
        has_bs: false,
        has_med: false,
        has_frig: false,
    };
    let ships_idx = ships_data();
    let mut i = 0;
    while i < tokens.len() {
        let mut matched_len = 0usize;
        for n in (1..=4).rev() {
            if i + n > tokens.len() {
                continue;
            }
            if let Some((canon, ship_info)) =
                with_joined_tokens(&tokens[i..i + n], |phrase| ships_idx.lookup_ship(phrase))
            {
                if !parsed.ships.iter().any(|s| s == canon) {
                    parsed.ships.push(canon.to_string());
                }
                let (cap, bs, med, frig) = classify_ship_tier(&ship_info.ship_class);
                parsed.has_cap |= cap;
                parsed.has_bs |= bs;
                parsed.has_med |= med;
                parsed.has_frig |= frig;
                matched_len = n;
                break;
            }
        }
        i += matched_len.max(1);
    }
    parsed
}

/// Evaluate threat keywords, clear/negation rules, pilot counts, and hull tiers for `message`.
fn evaluate_threat_signals(
    message: &str,
    parsed_ships: &ParsedShipTokens,
    rx: &IntelRegexes,
) -> ThreatSignals {
    let has_cyno = rx.cyno.is_match(message);
    let has_bubble = rx.bubble.is_match(message);
    let is_nv = rx.nv.is_match(message);
    let (raw_count, has_explicit_count) = extract_pilot_count_explicit(message);

    // Clear negation & hostile override: negated clear ("not clear", "unclear", "unsafe") or
    // explicit hostile indicators (ships, cyno, bubble, explicit pilot count like "+1") override CLEAR.
    let has_ships = !parsed_ships.ships.is_empty();
    let has_explicit_hostile = has_cyno || has_bubble || has_ships || has_explicit_count;
    let is_clear =
        rx.clear.is_match(message) && !rx.clear_negated.is_match(message) && !has_explicit_hostile;
    let pilot_count = if is_clear { 0 } else { raw_count };

    let sanitized_for_cap: Cow<'_, str> = if contains_ascii_icase(message.as_bytes(), b"super") {
        rx.super_intensifier.replace_all(message, "")
    } else {
        Cow::Borrowed(message)
    };
    let has_capital = parsed_ships.has_cap || rx.capital_kw.is_match(&sanitized_for_cap);
    let has_bs = parsed_ships.has_bs || rx.battleship_kw.is_match(message);
    let has_med = parsed_ships.has_med || rx.medium_kw.is_match(message);
    let has_frig = parsed_ships.has_frig || rx.frigate_kw.is_match(message);

    ThreatSignals {
        has_cyno,
        has_bubble,
        is_nv,
        is_clear,
        pilot_count,
        has_capital,
        has_bs,
        has_med,
        has_frig,
        has_ships,
    }
}

/// Map evaluated `ThreatSignals` to a discrete `ThreatLevel`.
fn classify_threat_level(signals: &ThreatSignals) -> ThreatLevel {
    if signals.is_clear {
        ThreatLevel::Clear
    } else if signals.has_cyno || signals.has_capital || signals.pilot_count >= 15 {
        ThreatLevel::Critical
    } else if signals.has_bubble || signals.has_bs || signals.pilot_count >= 6 {
        ThreatLevel::High
    } else if signals.has_med || signals.pilot_count >= 2 || signals.has_ships {
        ThreatLevel::Elevated
    } else {
        ThreatLevel::Low
    }
}

/// Build structured tactical status flag labels for UI pills and desktop notifications.
fn build_status_flags(signals: &ThreatSignals) -> Vec<String> {
    if signals.is_clear {
        return vec!["SYSTEM CLEAR".to_string()];
    }
    let mut flags = Vec::new();
    if signals.has_capital {
        flags.push("CAPITAL SPIKE".to_string());
    }
    if signals.pilot_count >= 25 {
        flags.push("FLEET SPIKE (25+)".to_string());
    } else if signals.pilot_count >= 10 {
        flags.push("FLEET SPIKE (10+)".to_string());
    } else if signals.pilot_count >= 2 {
        flags.push("GANG IN LOCAL".to_string());
    }
    if signals.has_cyno {
        flags.push("CYNO LIT".to_string());
    }
    if signals.has_bs {
        flags.push("BATTLESHIP CONTACT".to_string());
    }
    if signals.has_bubble {
        flags.push("BUBBLE ON GATE".to_string());
    }
    if signals.is_nv {
        flags.push("NO VISUAL / NV".to_string());
    }
    if signals.has_frig && flags.is_empty() {
        flags.push("FRIGATE CONTACT".to_string());
    }
    if flags.is_empty() {
        flags.push(if signals.has_ships {
            "HOSTILE CONTACT".to_string()
        } else {
            "LOCAL ACTIVITY".to_string()
        });
    }
    flags
}

/// Parse a single EVE chat line into an `IntelReport` if it references a solar system.
pub fn parse_intel_line(
    raw_line: &str,
    channel_name: &str,
    pilot_system: &str,
) -> Option<IntelReport> {
    parse_intel_line_inner(raw_line, channel_name, pilot_system, true)
}

/// Internal intel line parser with optional deferred hop-distance computation for batch tailing.
fn parse_intel_line_inner(
    raw_line: &str,
    channel_name: &str,
    pilot_system: &str,
    compute_hops: bool,
) -> Option<IntelReport> {
    let clean_ctrl = strip_control_chars_cow(raw_line);
    let line = clamp_text_cow(&clean_ctrl, 2048);
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let rx = re();
    let (time_str, speaker, raw_msg) = extract_chat_header(trimmed, rx)?;
    // Never classify EVE System session messages as hostile intel
    if speaker.eq_ignore_ascii_case("EVE System") {
        return None;
    }

    let message = strip_html_tags_cow(raw_msg, rx);
    if message.is_empty() {
        return None;
    }
    if SYSTEM_NOISE
        .iter()
        .any(|p| contains_ascii_icase(message.as_bytes(), p.as_bytes()))
    {
        return None;
    }

    let tokens = clean_token_slices(&message);
    let system_name = match_system_in_tokens(&tokens)?;
    let parsed_ships = extract_ship_tokens(&tokens);
    let signals = evaluate_threat_signals(&message, &parsed_ships, rx);
    let threat_level = classify_threat_level(&signals);
    let status_flags = build_status_flags(&signals);
    let hops_from_pilot = if compute_hops && !pilot_system.is_empty() {
        eve_map().hop_distance(pilot_system, &system_name, 15)
    } else {
        None
    };

    Some(IntelReport {
        system_name,
        reporter: speaker.to_string(),
        channel: channel_name.to_string(),
        timestamp_str: time_str.into_owned(),
        received_at: Instant::now(),
        received_utc: Utc::now(),
        threat_level,
        ship_classes: parsed_ships.ships,
        status_flags,
        raw_message: message.into_owned(),
        pilot_count: signals.pilot_count,
        has_cyno: signals.has_cyno,
        has_bubble: signals.has_bubble,
        is_nv: signals.is_nv,
        is_clear: signals.is_clear,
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
    if !is_safe_log_file(path) {
        return None;
    }
    read_header_metadata(path).0
}

/// Scan a directory for `.txt` log files sorted by modified time descending.
/// Shared helper used by `IntelLogTailer`, `CombatLogTailer`, and the background log worker.
pub fn scan_txt_logs_by_mtime(dir: &Path) -> std::io::Result<Vec<(SystemTime, PathBuf)>> {
    let entries = fs::read_dir(dir)?;
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("txt") {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && let Ok(mtime) = meta.modified()
        {
            files.push((mtime, path));
        }
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    Ok(files)
}

fn channel_matches_filter(ch: &str, allowed_channels: &[String]) -> bool {
    if allowed_channels.is_empty() {
        return true;
    }
    allowed_channels
        .iter()
        .filter_map(|f| {
            let t = f.trim();
            (!t.is_empty()).then_some(t)
        })
        .any(|kw| contains_icase(ch, kw))
}

fn find_first_newline_offset(buf: &[u8], enc: LogEncoding) -> Option<usize> {
    match enc {
        LogEncoding::Utf16Le => {
            let even_len = buf.len() & !1;
            let mut i = 0usize;
            while i + 1 < even_len {
                if buf[i] == b'\n' && buf[i + 1] == 0 {
                    return Some(i + 2);
                }
                i += 2;
            }
            None
        }
        LogEncoding::Utf16Be => {
            let even_len = buf.len() & !1;
            let mut i = 0usize;
            while i + 1 < even_len {
                if buf[i] == 0 && buf[i + 1] == b'\n' {
                    return Some(i + 2);
                }
                i += 2;
            }
            None
        }
        LogEncoding::Utf8 | LogEncoding::Unknown => {
            buf.iter().position(|&b| b == b'\n').map(|p| p + 1)
        }
    }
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

impl IntelPollBatch {
    /// Return `true` when this poll batch contains no location, report, or channel updates.
    pub fn is_empty(&self) -> bool {
        self.new_location.is_none()
            && self.raw_reports.is_empty()
            && self.active_tailed_channels.is_none()
            && self.discovered_characters.is_empty()
            && self.character_locations.is_empty()
    }
}

#[derive(PartialEq, Eq)]
struct LastIntelConfig {
    chatlogs_dir: PathBuf,
    gamelogs_dir: PathBuf,
    allowed_channels: Vec<String>,
    allow_local_as_intel: bool,
}

impl LastIntelConfig {
    fn matches(&self, params: &IntelPollParams<'_>) -> bool {
        self.chatlogs_dir == params.chatlogs_dir
            && self.gamelogs_dir == params.gamelogs_dir
            && self.allowed_channels == params.allowed_channels
            && self.allow_local_as_intel == params.allow_local_as_intel
    }
}

/// Stateful filesystem scanner & file tailer for EVE Chatlogs and Gamelogs.
/// Designed to run either on a background worker thread (in the desktop UI)
/// or synchronously inside `IntelService::poll_logs` (in unit/integration tests).
pub struct IntelLogTailer {
    tailed_files: HashMap<PathBuf, TailedFile>,
    last_scan: Option<Instant>,
    last_config: Option<LastIntelConfig>,
    canon_chatlogs_root: Option<PathBuf>,
    canon_gamelogs_root: Option<PathBuf>,
    last_active_channels: Vec<String>,
    has_emitted_channels: bool,
    read_buf: Vec<u8>,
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

enum LogRoot<'a> {
    Canonical(&'a Path),
    Raw(&'a Path),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TailedLogKind {
    Local,
    IntelChannel,
    Gamelog,
}

/// Filter settings for processing newly tailed lines from a log file.
struct TailLineFilter<'a> {
    filter_char: &'a str,
    restrict_char: bool,
    allow_local_as_intel: bool,
}

impl TailLineFilter<'_> {
    /// Returns `true` when `listener` matches the active character filter (or no filter is set).
    fn matches_listener(&self, listener: Option<&str>) -> bool {
        !self.restrict_char
            || listener
                .map(|p| p.eq_ignore_ascii_case(self.filter_char))
                .unwrap_or(true)
    }
}

/// Push `name` into `active_names` only if it is not already present.
fn push_unique_channel(active_names: &mut Vec<String>, name: String) {
    if !active_names.contains(&name) {
        active_names.push(name);
    }
}

/// Read newly appended bytes from a single tailed log file and decode complete lines.
fn read_tailed_file_delta(tf: &mut TailedFile, read_buf: &mut Vec<u8>) -> Option<Vec<String>> {
    // Stat before opening: skip File::open completely when unchanged.
    let sym_meta = fs::symlink_metadata(&tf.path).ok()?;
    if !sym_meta.is_file() || sym_meta.file_type().is_symlink() {
        return None;
    }
    let stat_len = sym_meta.len();
    if stat_len > MAX_SAFE_LOG_BYTES {
        return None;
    }
    if stat_len < tf.offset {
        tf.offset = 0;
        tf.decoder.reset();
    }
    if stat_len == tf.offset {
        return None;
    }

    let mut file = File::open(&tf.path).ok()?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(stat_len);
    if len > MAX_SAFE_LOG_BYTES {
        return None;
    }
    if len < tf.offset {
        tf.offset = 0;
        tf.decoder.reset();
    }
    if len == tf.offset {
        return None;
    }
    file.seek(SeekFrom::Start(tf.offset)).ok()?;

    let to_read = (len - tf.offset).min(131_072) as usize;
    read_buf.resize(to_read, 0);
    let n = file.read(&mut read_buf[..to_read]).ok()?;
    if n == 0 {
        return None;
    }
    tf.offset += n as u64;
    tf.last_activity = Instant::now();
    Some(tf.decoder.feed(&read_buf[..n]))
}

/// Process decoded lines from a tailed file for location updates and intel reports.
fn process_tailed_lines(
    tf: &TailedFile,
    lines: Vec<String>,
    filter: &TailLineFilter<'_>,
    character_locations: &mut HashMap<String, String>,
    batch: &mut IntelPollBatch,
) {
    let char_matches = filter.matches_listener(tf.listener.as_deref());
    let emit_intel = !tf.is_gamelog && (!tf.is_local || filter.allow_local_as_intel);

    for line in lines {
        if (tf.is_local || tf.is_gamelog)
            && let Some((loc, _)) = parse_location_line(&line)
        {
            if let Some(ref pilot) = tf.listener {
                let changed = character_locations
                    .get(pilot)
                    .is_none_or(|prev| prev != &loc);
                if changed {
                    character_locations.insert(pilot.clone(), loc.clone());
                    batch.character_locations.push((pilot.clone(), loc.clone()));
                }
            }
            if char_matches {
                batch.new_location = Some(loc);
            }
        }
        if emit_intel && let Some(rep) = parse_intel_line_inner(&line, &tf.channel, "", false) {
            batch.raw_reports.push(rep);
        }
    }
}

/// Populate `hops_from_pilot` on all raw intel reports relative to `effective_sys`.
fn enrich_report_hops(raw_reports: &mut [IntelReport], effective_sys: &str) {
    if raw_reports.is_empty() || effective_sys.is_empty() {
        return;
    }
    let map = eve_map();
    let dists = map.hop_distances_from(effective_sys, 15);
    for rep in raw_reports {
        rep.hops_from_pilot = map.system_index(&rep.system_name).and_then(|idx| {
            let d = dists[idx];
            (d <= 15).then_some(usize::from(d))
        });
    }
}

impl IntelLogTailer {
    /// Create a new passive EVE chatlog/gamelog tailer with empty state.
    pub fn new() -> Self {
        Self {
            tailed_files: HashMap::new(),
            last_scan: None,
            last_config: None,
            canon_chatlogs_root: None,
            canon_gamelogs_root: None,
            last_active_channels: Vec::new(),
            has_emitted_channels: false,
            read_buf: Vec::with_capacity(131_072),
            discovered_characters: Vec::new(),
            character_locations: HashMap::new(),
        }
    }

    /// Perform one directory-scan (every 4s) and incremental file-tail pass.
    pub fn poll(&mut self, params: IntelPollParams<'_>) -> IntelPollBatch {
        self.poll_with_gamelog_entries(params, None)
    }

    /// Poll using optional pre-scanned `Gamelogs/` directory entries (sorted newest-first).
    pub fn poll_with_gamelog_entries(
        &mut self,
        params: IntelPollParams<'_>,
        shared_gamelogs: Option<&[(SystemTime, PathBuf)]>,
    ) -> IntelPollBatch {
        self.reset_if_config_changed(&params);

        let filter_char = params.monitored_character.trim();
        let filter = TailLineFilter {
            filter_char,
            restrict_char: !filter_char.is_empty() && !filter_char.eq_ignore_ascii_case("Auto"),
            allow_local_as_intel: params.allow_local_as_intel,
        };
        let max_locals = params.max_multibox_clients.clamp(1, 32);

        let mut batch = IntelPollBatch {
            new_location: self.lookup_restricted_location(&filter, params.pilot_system),
            raw_reports: Vec::new(),
            active_tailed_channels: None,
            discovered_characters: Vec::new(),
            character_locations: Vec::new(),
        };

        if self.is_directory_scan_due() {
            self.scan_directories(&params, shared_gamelogs, &filter, max_locals, &mut batch);
        }

        let IntelLogTailer {
            tailed_files,
            read_buf,
            character_locations,
            ..
        } = self;

        for tf in tailed_files.values_mut() {
            if let Some(lines) = read_tailed_file_delta(tf, read_buf) {
                process_tailed_lines(tf, lines, &filter, character_locations, &mut batch);
            }
        }

        let effective_sys = batch.new_location.as_deref().unwrap_or(params.pilot_system);
        enrich_report_hops(&mut batch.raw_reports, effective_sys);

        batch
    }

    /// Clear cached file tails whenever log directories or channel filters change.
    fn reset_if_config_changed(&mut self, params: &IntelPollParams<'_>) {
        let config_changed = self.last_config.as_ref().is_none_or(|c| !c.matches(params));
        if !config_changed {
            return;
        }
        self.tailed_files.clear();
        self.last_scan = None;
        self.last_active_channels.clear();
        self.has_emitted_channels = false;
        self.canon_chatlogs_root = fs::canonicalize(params.chatlogs_dir).ok();
        self.canon_gamelogs_root = fs::canonicalize(params.gamelogs_dir).ok();
        self.last_config = Some(LastIntelConfig {
            chatlogs_dir: params.chatlogs_dir.to_path_buf(),
            gamelogs_dir: params.gamelogs_dir.to_path_buf(),
            allowed_channels: params.allowed_channels.to_vec(),
            allow_local_as_intel: params.allow_local_as_intel,
        });
    }

    /// Return the cached system for the monitored character when it differs from `pilot_system`.
    fn lookup_restricted_location(
        &self,
        filter: &TailLineFilter<'_>,
        pilot_system: &str,
    ) -> Option<String> {
        if !filter.restrict_char {
            return None;
        }
        let known_sys = self
            .character_locations
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(filter.filter_char))
            .map(|(_, v)| v.clone())?;
        (pilot_system != known_sys).then_some(known_sys)
    }

    /// Return `true` if at least 4 seconds have elapsed since the last directory scan.
    fn is_directory_scan_due(&self) -> bool {
        self.last_scan
            .map(|t| t.elapsed() >= Duration::from_secs(4))
            .unwrap_or(true)
    }

    /// Scan chatlog and gamelog directories, prune stale tails, and record active channels.
    fn scan_directories(
        &mut self,
        params: &IntelPollParams<'_>,
        shared_gamelogs: Option<&[(SystemTime, PathBuf)]>,
        filter: &TailLineFilter<'_>,
        max_locals: usize,
        batch: &mut IntelPollBatch,
    ) {
        self.last_scan = Some(Instant::now());
        let mut active_names: Vec<String> = Vec::new();

        self.scan_chatlog_directory(params, filter, max_locals, &mut active_names, batch);
        self.scan_gamelog_directory(params.gamelogs_dir, shared_gamelogs, max_locals, batch);

        // Prune stale files untouched for > 30 minutes.
        let now = Instant::now();
        self.tailed_files
            .retain(|_, tf| now.duration_since(tf.last_activity) < Duration::from_secs(1800));
        if !self.has_emitted_channels || active_names != self.last_active_channels {
            self.last_active_channels = active_names.clone();
            self.has_emitted_channels = true;
            batch.active_tailed_channels = Some(active_names);
        }
    }

    /// Discover and register active Local and matching intel chatlogs.
    fn scan_chatlog_directory(
        &mut self,
        params: &IntelPollParams<'_>,
        filter: &TailLineFilter<'_>,
        max_locals: usize,
        active_names: &mut Vec<String>,
        batch: &mut IntelPollBatch,
    ) {
        if !params.chatlogs_dir.is_dir() {
            return;
        }
        if self.canon_chatlogs_root.is_none() {
            self.canon_chatlogs_root = fs::canonicalize(params.chatlogs_dir).ok();
        }
        let candidates = match scan_txt_logs_by_mtime(params.chatlogs_dir) {
            Ok(list) => list,
            Err(e) => {
                crate::core::error_handler::log_diagnostic_error(
                    crate::core::error_handler::AuraErrorCode::LogDirInaccessible,
                    "IntelLogTailer::poll(chatlogs)",
                    &format!("{}: {}", params.chatlogs_dir.display(), e),
                );
                return;
            }
        };

        let mut local_added = 0usize;
        let mut local_scanned = 0usize;
        let mut other_added = 0usize;
        for (_, path) in candidates {
            if local_added >= max_locals && other_added >= 20 {
                break;
            }
            let ch = extract_channel_name(&path);
            if ch.eq_ignore_ascii_case("Local") {
                if local_added >= max_locals || local_scanned >= max_locals * 2 {
                    continue;
                }
                local_scanned += 1;
                if self.try_register_local_log(
                    path,
                    ch,
                    params.chatlogs_dir,
                    filter,
                    active_names,
                    batch,
                ) {
                    local_added += 1;
                }
            } else if other_added < 20
                && channel_matches_filter(&ch, params.allowed_channels)
                && self.try_register_intel_channel(path, ch, params.chatlogs_dir, active_names)
            {
                other_added += 1;
            }
        }
    }

    /// Register a single `Local` chatlog candidate and record any discovered pilot/location.
    fn try_register_local_log(
        &mut self,
        path: PathBuf,
        ch: String,
        chatlogs_dir: &Path,
        filter: &TailLineFilter<'_>,
        active_names: &mut Vec<String>,
        batch: &mut IntelPollBatch,
    ) -> bool {
        if self.tailed_files.contains_key(&path) {
            push_unique_channel(active_names, ch);
            return true;
        }
        let (listener, init_loc) = read_header_metadata(&path);
        if let Some(ref pilot) = listener {
            self.record_discovered_character(pilot, &mut batch.discovered_characters);
            if let Some(ref loc) = init_loc
                && !self.character_locations.contains_key(pilot)
            {
                self.character_locations.insert(pilot.clone(), loc.clone());
                batch.character_locations.push((pilot.clone(), loc.clone()));
            }
        }
        let canon_root = self.canon_chatlogs_root.clone();
        let root = match canon_root.as_deref() {
            Some(cr) => LogRoot::Canonical(cr),
            None => LogRoot::Raw(chatlogs_dir),
        };
        if !self.register_tailed_file(
            path,
            root,
            ch.clone(),
            listener.clone(),
            TailedLogKind::Local,
        ) {
            return false;
        }
        push_unique_channel(active_names, ch);
        if let Some(loc) = init_loc
            && filter.matches_listener(listener.as_deref())
        {
            batch.new_location = Some(loc);
        }
        true
    }

    /// Register a non-Local intel chatlog candidate when it passes safety checks.
    fn try_register_intel_channel(
        &mut self,
        path: PathBuf,
        ch: String,
        chatlogs_dir: &Path,
        active_names: &mut Vec<String>,
    ) -> bool {
        if self.tailed_files.contains_key(&path) {
            push_unique_channel(active_names, ch);
            return true;
        }
        let canon_root = self.canon_chatlogs_root.clone();
        let root = match canon_root.as_deref() {
            Some(cr) => LogRoot::Canonical(cr),
            None => LogRoot::Raw(chatlogs_dir),
        };
        if !self.register_tailed_file(path, root, ch.clone(), None, TailedLogKind::IntelChannel) {
            return false;
        }
        push_unique_channel(active_names, ch);
        true
    }

    /// Discover and register recent `Gamelogs/` files for jump/connect location tracking.
    fn scan_gamelog_directory(
        &mut self,
        gamelogs_dir: &Path,
        shared_gamelogs: Option<&[(SystemTime, PathBuf)]>,
        max_locals: usize,
        batch: &mut IntelPollBatch,
    ) {
        if !gamelogs_dir.is_dir() {
            return;
        }
        if self.canon_gamelogs_root.is_none() {
            self.canon_gamelogs_root = fs::canonicalize(gamelogs_dir).ok();
        }
        let owned_gfiles;
        let gfiles: &[(SystemTime, PathBuf)] = if let Some(shared) = shared_gamelogs {
            shared
        } else if let Ok(list) = scan_txt_logs_by_mtime(gamelogs_dir) {
            owned_gfiles = list;
            &owned_gfiles
        } else {
            return;
        };

        for (_, path) in gfiles.iter().take(max_locals) {
            if self.tailed_files.contains_key(path) {
                continue;
            }
            let (listener, _) = read_header_metadata(path);
            if let Some(ref pilot) = listener {
                self.record_discovered_character(pilot, &mut batch.discovered_characters);
            }
            let canon_root = self.canon_gamelogs_root.clone();
            let root = match canon_root.as_deref() {
                Some(cr) => LogRoot::Canonical(cr),
                None => LogRoot::Raw(gamelogs_dir),
            };
            self.register_tailed_file(
                path.clone(),
                root,
                "Gamelog".to_string(),
                listener,
                TailedLogKind::Gamelog,
            );
        }
    }

    /// Record a newly discovered character name case-insensitively.
    fn record_discovered_character(&mut self, pilot: &str, out: &mut Vec<String>) {
        if !self
            .discovered_characters
            .iter()
            .any(|c| c.eq_ignore_ascii_case(pilot))
        {
            self.discovered_characters.push(pilot.to_string());
            out.push(pilot.to_string());
        }
    }

    fn register_tailed_file(
        &mut self,
        path: PathBuf,
        root: LogRoot<'_>,
        channel: String,
        listener: Option<String>,
        kind: TailedLogKind,
    ) -> bool {
        // Validate containment & symlink safety once at registration time
        let safe = match root {
            LogRoot::Canonical(cr) => is_safe_log_file_under_canonical(&path, cr),
            LogRoot::Raw(dir) => is_safe_log_file_under(&path, dir),
        };
        if !safe {
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::LogPathBlocked,
                "IntelLogTailer::register_tailed_file",
                &format!("Blocked unsafe log path: {}", path.display()),
            );
            return false;
        }

        // Retry on transient File::open failure instead of registering offset = 0
        let Ok(mut file) = File::open(&path) else {
            return false;
        };
        let Ok(meta) = file.metadata() else {
            return false;
        };
        let len = meta.len();
        if len > MAX_SAFE_LOG_BYTES {
            return false;
        }

        let mut decoder = IncrementalLogDecoder::new();
        let desired = if kind == TailedLogKind::IntelChannel {
            len.saturating_sub(8192)
        } else {
            len
        };
        let (enc, mut aligned) = detect_file_encoding_and_align(&mut file, desired);
        decoder.set_encoding(enc);

        // On 8 KiB bootstrap seek, discard the first partial line up to the first '\n'
        // so mid-line seeks never emit bogus "Manual"-speaker ghost reports.
        if desired > 2 && aligned < len && file.seek(SeekFrom::Start(aligned)).is_ok() {
            let tail_len = (len - aligned).min(8192) as usize;
            self.read_buf.resize(tail_len, 0);
            if let Ok(n) = file.read(&mut self.read_buf[..tail_len])
                && n > 0
            {
                if let Some(nl_rel) = find_first_newline_offset(&self.read_buf[..n], enc) {
                    aligned = aligned.saturating_add(nl_rel as u64);
                } else {
                    aligned = aligned.saturating_add(n as u64);
                }
            }
        }

        self.tailed_files.insert(
            path.clone(),
            TailedFile {
                path,
                channel,
                listener,
                is_local: kind == TailedLogKind::Local,
                is_gamelog: kind == TailedLogKind::Gamelog,
                offset: aligned,
                last_activity: Instant::now(),
                decoder,
            },
        );
        true
    }
}

/// Stateful live intel radar service managing chatlog tailing, deduplication, and active threats.
pub struct IntelService {
    pub reports: VecDeque<IntelReport>,
    /// Derived per-system aggregate threat summary (max threat + coherent pilot count)
    /// kept synchronized with `active_reports_by_system`.
    pub active_threats: HashMap<String, IntelReport>,
    /// Up to 50 individual active reports per system for gradual threat demotion.
    active_reports_by_system: HashMap<String, VecDeque<IntelReport>>,
    /// 25-second deduplication cache for multiboxed intel clients (hard-capped at 512).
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
    revision: u64,
    tailer: IntelLogTailer,
}

impl Default for IntelService {
    fn default() -> Self {
        Self::new("Jita", 15, 5)
    }
}

impl IntelService {
    /// Create a new [`IntelService`] anchored at `pilot_system` with the given TTL and alert hop radius.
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
            revision: 0,
            tailer: IntelLogTailer::new(),
        }
    }

    /// Return the monotonically increasing state revision used by UI caches.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Clear all active feed items, threat aggregates, and dedup cache.
    pub fn clear(&mut self) {
        self.reports.clear();
        self.active_threats.clear();
        self.active_reports_by_system.clear();
        self.dedup_cache.clear();
        self.last_alert_banner = None;
        self.revision = self.revision.wrapping_add(1);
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
        let mut max_pilots = 0usize;
        let mut any_cyno = false;
        let mut any_bubble = false;
        let mut any_nv = false;
        let mut union_ships: Vec<String> = Vec::new();
        let mut seen_ships: FxHashSet<String> = FxHashSet::default();
        let mut union_flags: Vec<String> = Vec::new();
        let mut seen_flags: FxHashSet<String> = FxHashSet::default();

        for r in queue {
            if r.threat_level > max_threat {
                max_threat = r.threat_level;
            }
            max_pilots = max_pilots.max(r.pilot_count);
            any_cyno |= r.has_cyno;
            any_bubble |= r.has_bubble;
            any_nv |= r.is_nv;
            for ship in &r.ship_classes {
                if seen_ships.insert(ship.clone()) {
                    union_ships.push(ship.clone());
                }
            }
            for flag in &r.status_flags {
                if seen_flags.insert(flag.clone()) {
                    union_flags.push(flag.clone());
                }
            }
        }
        best.threat_level = max_threat;
        best.pilot_count = max_pilots.clamp(1, 500);
        best.has_cyno = any_cyno;
        best.has_bubble = any_bubble;
        best.is_nv = any_nv;
        best.ship_classes = union_ships;
        best.status_flags = union_flags;
        self.active_threats.insert(system.to_string(), best);
    }

    /// Ingest an intel report with 25s multibox deduplication and multi-report aggregation.
    /// Returns `true` if the report was accepted (not a duplicate).
    pub fn ingest_report(&mut self, report: IntelReport) -> bool {
        self.ingest_report_internal(report, false)
    }

    fn ingest_report_internal(
        &mut self,
        mut report: IntelReport,
        hops_already_resolved: bool,
    ) -> bool {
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
                    .retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(25));
                while self.dedup_cache.len() > 512 {
                    if let Some(oldest) = self
                        .dedup_cache
                        .iter()
                        .min_by_key(|(_, ts)| *ts)
                        .map(|(k, _)| k.clone())
                    {
                        self.dedup_cache.remove(&oldest);
                    } else {
                        break;
                    }
                }
            }
        }

        if !hops_already_resolved
            && report.hops_from_pilot.is_none()
            && !self.pilot_system.is_empty()
        {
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
            while queue.len() > 50 {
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
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Expire reports older than `ttl_minutes`, demoting per-system threats gracefully
    /// and removing expired cards from the UI feed. Returns systems that fully cleared.
    pub fn expire_old_threats(&mut self) -> Vec<String> {
        let ttl = Duration::from_secs(self.ttl_minutes.max(1).saturating_mul(60));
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
        let had_changes = !changed_systems.is_empty();
        for sys in changed_systems {
            self.rebuild_system_aggregate(&sys);
        }

        // Also prune expired entries from the UI feed
        let reports_before = self.reports.len();
        self.reports
            .retain(|r| now.duration_since(r.received_at) < ttl);

        if had_changes || self.reports.len() != reports_before {
            self.revision = self.revision.wrapping_add(1);
        }

        cleared_systems
    }

    /// Recompute `hops_from_pilot` on all active feed items and threat summaries from `pilot_system`.
    pub fn recompute_hops(&mut self) {
        let map = eve_map();
        let dists = map.hop_distances_from(&self.pilot_system, 15);
        let resolve = |sys_name: &str| -> Option<usize> {
            let idx = map.system_index(sys_name)?;
            let d = dists[idx];
            (d <= 15).then_some(usize::from(d))
        };
        for rep in &mut self.reports {
            rep.hops_from_pilot = resolve(&rep.system_name);
        }
        for rep in self.active_threats.values_mut() {
            rep.hops_from_pilot = resolve(&rep.system_name);
        }
        for q in self.active_reports_by_system.values_mut() {
            for rep in q {
                rep.hops_from_pilot = resolve(&rep.system_name);
            }
        }
        self.revision = self.revision.wrapping_add(1);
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
        mut batch: IntelPollBatch,
    ) -> (Option<String>, Vec<IntelReport>) {
        let mut changed = false;
        for ch in batch.discovered_characters {
            if !self
                .discovered_characters
                .iter()
                .any(|c| c.eq_ignore_ascii_case(&ch))
            {
                self.discovered_characters.push(ch);
                changed = true;
            }
        }
        for (pilot, loc) in batch.character_locations {
            if self.character_locations.get(&pilot) != Some(&loc) {
                self.character_locations.insert(pilot, loc);
                changed = true;
            }
        }
        if let Some(active) = batch.active_tailed_channels
            && self.active_tailed_channels != active
        {
            self.active_tailed_channels = active;
            changed = true;
        }
        let mut location_changed = false;
        if let Some(ref loc) = batch.new_location {
            if !self.pilot_location_known {
                self.pilot_location_known = true;
                changed = true;
            }
            if self.pilot_system != *loc {
                self.pilot_system = loc.clone();
                self.recompute_hops();
                location_changed = true;
                changed = true;
            }
        }

        if !batch.raw_reports.is_empty()
            && !self.pilot_system.is_empty()
            && (location_changed
                || batch
                    .raw_reports
                    .iter()
                    .any(|r| r.hops_from_pilot.is_none()))
        {
            let map = eve_map();
            let dists = map.hop_distances_from(&self.pilot_system, 15);
            for rep in &mut batch.raw_reports {
                if location_changed || rep.hops_from_pilot.is_none() {
                    rep.hops_from_pilot = map.system_index(&rep.system_name).and_then(|idx| {
                        let d = dists[idx];
                        (d <= 15).then_some(usize::from(d))
                    });
                }
            }
        }

        let hops_resolved = !self.pilot_system.is_empty();
        let mut ingested = Vec::with_capacity(batch.raw_reports.len());
        for rep in batch.raw_reports {
            if self.ingest_report_internal(rep.clone(), hops_resolved) {
                ingested.push(rep);
                changed = true;
            }
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn extract_channel_name_strips_date_and_char_id() {
        let p = Path::new("Alliance_Intel_20260405_120000_12345678.txt");
        assert_eq!(extract_channel_name(p), "Alliance_Intel");

        let local = Path::new("Local_20260405_120000_98765432.txt");
        assert_eq!(extract_channel_name(local), "Local");
    }

    #[test]
    fn channel_matches_filter_handles_empty_and_case_insensitive() {
        assert!(channel_matches_filter("AnyChannel", &[]));
        let allowed = vec!["intel".to_string(), "delve".to_string()];
        assert!(channel_matches_filter("Delve_Intel", &allowed));
        assert!(!channel_matches_filter("CorpChat", &allowed));
    }

    #[test]
    fn parse_location_line_recognizes_local_and_gamelog_formats() {
        let local_line = "[ 2026.04.05 12:00:00 ] EVE System > Channel changed to Local : Jita";
        let (sys, _) = parse_location_line(local_line).expect("should parse Local channel change");
        assert_eq!(sys, "Jita");

        let jump_line = "[ 2026.04.05 12:01:00 ] (None) Jumping from Perimeter to Jita";
        let (sys2, _) = parse_location_line(jump_line).expect("should parse Gamelog jump");
        assert_eq!(sys2, "Jita");
    }

    #[test]
    fn parse_intel_line_extracts_system_status_and_ships() {
        let line = "[ 2026.04.05 12:05:00 ] ScoutOne > Jita +2 Loki Sabre on gate";
        let rep = parse_intel_line(line, "Intel", "Perimeter").expect("should parse intel report");
        assert_eq!(rep.system_name, "Jita");
        assert!(!rep.is_clear);
        assert!(rep.pilot_count >= 2);
        assert!(
            rep.ship_classes
                .iter()
                .any(|s| s.eq_ignore_ascii_case("Loki"))
        );

        let clr = "[ 2026.04.05 12:06:00 ] ScoutOne > Jita clr";
        let clr_rep =
            parse_intel_line(clr, "Intel", "Perimeter").expect("should parse clear report");
        assert_eq!(clr_rep.system_name, "Jita");
        assert!(clr_rep.is_clear);
    }
}
