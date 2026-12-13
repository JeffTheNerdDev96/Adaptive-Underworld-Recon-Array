// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Anokis Wormhole Chain Mapper (100% Pure Rust):
// - J-Space & K-Space topology with cross-link support (`extra_links`)
// - Case-insensitive canonical lookup (incl. Thera) + J-number C1-C6 heuristic
// - Full 4-state MassState (`Fresh`/`Reduced`/`Critical`/`Verge`) & 4-state
//   LifetimeState (`Stable`/`EndOfLife`/`Critical`/`NoTimer`)
// - Non-destructive `set_home_system` preserving existing chain & signatures
// - Probe Scanner parser supporting multi-line AND collapsed single-line pastes
// - Rolling mass jump logger, static exits, weather effects, JSON save/load

//! Anokis wormhole chain mapper: 2D chain graph, mass/lifetime tracking, rolling mass jump logger, Probe Scanner signature parser, and JSON persistence.

use crate::core::eve_data::{WormholeTypeInfo, wormhole_data};
use crate::core::fast_hash::{FxHashMap, FxHashSet};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Soft cap on total nodes stored in a [`WormholeChain`].
const MAX_CHAIN_NODES: usize = 500;

/// Soft cap on cosmic signatures stored per [`WormholeNode`].
const MAX_SIGS_PER_NODE: usize = 500;

/// Maximum input byte length accepted by [`WormholeChain::ingest_probe_scanner`].
const MAX_PROBE_SCAN_INPUT_BYTES: usize = 2 * 1024 * 1024;

/// Keyword-to-canonical-label mapping for cosmic signature groups.
const SIG_GROUP_PATTERNS: &[(&str, &str)] = &[
    ("wormhole", "Wormhole"),
    ("data", "Data Site"),
    ("relic", "Relic Site"),
    ("gas", "Gas Site"),
    ("combat", "Combat Site"),
    ("ore", "Ore Site"),
];

/// Truncate `s` to at most `max_bytes` on a valid UTF-8 character boundary.
#[inline]
fn cap_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Case-insensitive ASCII substring search where `needle_lower` is already lowercase.
#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let n = needle_lower.as_bytes();
    if n.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(n.len())
        .any(|w| w.eq_ignore_ascii_case(n))
}

/// Remaining mass condition of a wormhole connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MassState {
    Fresh,
    Reduced,
    Critical,
    Verge,
}

impl MassState {
    /// Return a human-readable display label for this mass state.
    pub fn as_str(&self) -> &'static str {
        match self {
            MassState::Fresh => "Fresh (>50%)",
            MassState::Reduced => "Reduced (<50%)",
            MassState::Critical => "Crit (<10%)",
            MassState::Verge => "Verge of Collapse",
        }
    }

    /// All four mass states in descending remaining-mass order.
    pub const ALL: [MassState; 4] = [
        MassState::Fresh,
        MassState::Reduced,
        MassState::Critical,
        MassState::Verge,
    ];
}

/// Remaining lifetime condition of a wormhole connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LifetimeState {
    Stable,
    EndOfLife,
    Critical,
    NoTimer,
}

impl LifetimeState {
    /// Return a human-readable display label for this lifetime state.
    pub fn as_str(&self) -> &'static str {
        match self {
            LifetimeState::Stable => "Stable (>4h)",
            LifetimeState::EndOfLife => "EOL (<4h)",
            LifetimeState::Critical => "Critical (<1h)",
            LifetimeState::NoTimer => "No Timer",
        }
    }

    /// All four lifetime states in UI selector order.
    pub const ALL: [LifetimeState; 4] = [
        LifetimeState::Stable,
        LifetimeState::EndOfLife,
        LifetimeState::Critical,
        LifetimeState::NoTimer,
    ];
}

/// Standard EVE Online cosmic signature group labels.
pub const SIGNATURE_GROUPS: &[&str] = &[
    "Wormhole",
    "Data Site",
    "Relic Site",
    "Gas Site",
    "Combat Site",
    "Ore Site",
    "Cosmic Signature",
];

/// Wormhole and K-Space class selector options.
pub const WH_CLASS_OPTIONS: &[&str] = &[
    "Auto", "C1", "C2", "C3", "C4", "C5", "C6", "Thera", "Pochven", "Highsec", "Lowsec", "Nullsec",
];

/// Format the current UTC wall-clock time as `"HH:MM:SS"` for signature updates.
fn default_updated_at() -> String {
    Utc::now().format("%H:%M:%S").to_string()
}

/// A scanned or manually entered cosmic signature attached to a [`WormholeNode`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CosmicSignature {
    pub sig_id: String,
    pub group: String,
    pub name: String,
    pub signal_pct: String,
    #[serde(default = "default_updated_at")]
    pub updated_at: String,
}

/// Current UTC epoch timestamp in seconds, used as a serde default for [`WormholeNode`].
fn default_timestamp() -> i64 {
    Utc::now().timestamp()
}

/// Default wormhole lifetime in hours (24h), used as a serde default for [`WormholeNode`].
fn default_lifetime() -> u32 {
    24
}

/// Optional cross-link / loop connection between two existing nodes in the chain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeExtraLink {
    pub from_id: usize,
    pub to_id: usize,
    pub wh_type: String,
    pub source_sig_id: String,
    pub target_sig_id: String,
    pub mass_state: MassState,
    pub lifetime_state: LifetimeState,
    pub is_locked: bool,
    pub notes: String,
}

/// A solar system node in the mapped wormhole chain graph.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeNode {
    pub id: usize,
    pub system_name: String,
    pub wh_class: String,
    pub effect: Option<String>,
    pub statics: Vec<String>,
    pub parent_id: Option<usize>,
    pub incoming_wh_type: String,
    pub mass_state: MassState,
    pub lifetime_state: LifetimeState,
    #[serde(default = "default_timestamp")]
    pub created_at_utc: i64,
    #[serde(default)]
    pub max_mass_kg: u64,
    #[serde(default)]
    pub jump_mass_kg: u64,
    #[serde(default)]
    pub mass_used_kg: u64,
    #[serde(default = "default_lifetime")]
    pub lifetime_hours: u32,
    pub notes: String,
    pub signatures: Vec<CosmicSignature>,
}

impl WormholeNode {
    /// Return estimated remaining lifetime hours, or `f64::INFINITY` for root/untimed nodes.
    pub fn remaining_hours(&self) -> f64 {
        if self.parent_id.is_none()
            || self.lifetime_hours == 0
            || self.lifetime_state == LifetimeState::NoTimer
        {
            return f64::INFINITY;
        }
        let elapsed_secs = Utc::now()
            .timestamp()
            .saturating_sub(self.created_at_utc)
            .max(0) as f64;
        (self.lifetime_hours as f64) - (elapsed_secs / 3600.0)
    }

    /// Return `true` if this non-root timed connection has elapsed past its expected lifetime.
    pub fn is_expired(&self) -> bool {
        self.parent_id.is_some()
            && self.lifetime_state != LifetimeState::NoTimer
            && self.remaining_hours() <= 0.0
    }
}

/// Mapped wormhole chain graph containing tree nodes, cross-links, and a monotonic revision counter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WormholeChain {
    pub nodes: Vec<WormholeNode>,
    pub next_id: usize,
    #[serde(default)]
    pub extra_links: Vec<WormholeExtraLink>,
    #[serde(skip)]
    revision: u64,
}

impl Default for WormholeChain {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            next_id: 1,
            extra_links: Vec::new(),
            revision: 0,
        }
    }
}

/// Classify an unknown `J######` system into C1–C6 using Python's numeric range heuristic.
fn classify_j_number(key: &str) -> &'static str {
    if let Ok(num) = key[1..].parse::<u32>() {
        if num < 110_000 {
            "C1"
        } else if num < 130_000 {
            "C2"
        } else if num < 150_000 {
            "C3"
        } else if num < 180_000 {
            "C4"
        } else if num < 210_000 {
            "C5"
        } else {
            "C6"
        }
    } else {
        "J-Space"
    }
}

/// Normalize a raw signature group text into one of [`SIGNATURE_GROUPS`] when recognized.
fn normalize_sig_group(raw: &str) -> String {
    for &(needle, canonical) in SIG_GROUP_PATTERNS {
        if contains_ascii_ci(raw, needle) {
            return canonical.to_string();
        }
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "Cosmic Signature".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Return `true` if `col` contains any recognized signature group keyword.
#[inline]
fn is_known_sig_group_keyword(col: &str) -> bool {
    SIG_GROUP_PATTERNS
        .iter()
        .any(|&(needle, _)| contains_ascii_ci(col, needle))
}

/// Lazily compiled regexes used by [`WormholeChain::ingest_probe_scanner`].
struct ProbeScannerRegexes {
    sig: Regex,
    pct: Regex,
    dist: Regex,
}

/// Return the lazily initialized [`ProbeScannerRegexes`] singleton.
fn probe_scanner_re() -> &'static ProbeScannerRegexes {
    static RE: OnceLock<ProbeScannerRegexes> = OnceLock::new();
    RE.get_or_init(|| ProbeScannerRegexes {
        sig: Regex::new(r"\b([A-Za-z]{3}-\d{3})\b").expect("valid static regex"),
        pct: Regex::new(r"(\d{1,3}(?:[.,]\d+)?\s*%)").expect("valid static regex"),
        dist: Regex::new(r"(?i)\b\d+(?:[.,]\d+)?\s*(?:au|km|m)\b").expect("valid static regex"),
    })
}

/// Compute the next byte index in `chunk` at or after `pos` where a strippable token begins.
fn next_collapsed_stop(
    chunk: &str,
    pos: usize,
    next_dist: Option<regex::Match<'_>>,
    next_pct: Option<regex::Match<'_>>,
) -> usize {
    let mut next_stop = chunk.len();
    if let Some(m) = next_dist {
        next_stop = next_stop.min(m.start());
    }
    if let Some(m) = next_pct {
        next_stop = next_stop.min(m.start());
    }
    if let Some(rel) = chunk[pos..next_stop].find("Cosmic ") {
        next_stop = pos + rel;
    }
    next_stop
}

/// Advance a cached regex match until it is `None` or starts at or after `pos`.
#[inline]
fn sync_regex_match<'a>(re: &Regex, text: &'a str, pos: usize, cur: &mut Option<regex::Match<'a>>) {
    while let Some(m) = *cur
        && m.start() < pos
    {
        *cur = re.find_at(text, pos);
    }
}

/// Strip distances, signal percentages, and `"Cosmic Signature"`/`"Cosmic Anomaly"` literals
/// from a collapsed single-line Probe Scanner chunk into `cleaned_out`.
fn strip_collapsed_chunk_into(
    chunk: &str,
    re_dist: &Regex,
    re_pct: &Regex,
    cleaned_out: &mut String,
) {
    cleaned_out.clear();
    let len = chunk.len();
    let mut pos = 0usize;
    let mut next_dist = re_dist.find_at(chunk, 0);
    let mut next_pct = re_pct.find_at(chunk, 0);

    while pos < len {
        sync_regex_match(re_dist, chunk, pos, &mut next_dist);
        sync_regex_match(re_pct, chunk, pos, &mut next_pct);

        if let Some(m) = next_dist
            && m.start() == pos
        {
            pos = m.end();
            next_dist = re_dist.find_at(chunk, pos);
            continue;
        }
        if let Some(m) = next_pct
            && m.start() == pos
        {
            pos = m.end();
            next_pct = re_pct.find_at(chunk, pos);
            continue;
        }
        if let Some(skip) = match_cosmic_prefix(&chunk[pos..]) {
            pos += skip;
            continue;
        }

        let next_stop = next_collapsed_stop(chunk, pos, next_dist, next_pct);
        if next_stop > pos {
            cleaned_out.push_str(&chunk[pos..next_stop]);
            pos = next_stop;
        } else if let Some(ch) = chunk[pos..].chars().next() {
            cleaned_out.push(ch);
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
}

/// Return the byte length of a leading `"Cosmic Signature"` or `"Cosmic Anomaly"` literal, if any.
#[inline]
fn match_cosmic_prefix(rest: &str) -> Option<usize> {
    if rest.starts_with("Cosmic Signature") {
        Some("Cosmic Signature".len())
    } else if rest.starts_with("Cosmic Anomaly") {
        Some("Cosmic Anomaly".len())
    } else {
        None
    }
}

/// Strip canonical signature group literals (e.g. `"Wormhole"`, `"Data Site"`) from `cleaned`
/// into `name_out` to isolate the site name in collapsed Probe Scanner pastes.
fn strip_sig_group_literals_into(cleaned: &str, name_out: &mut String) {
    const LITERALS: [&str; 6] = [
        "Wormhole",
        "Data Site",
        "Relic Site",
        "Gas Site",
        "Combat Site",
        "Ore Site",
    ];
    name_out.clear();
    let len = cleaned.len();
    let mut pos = 0usize;
    while pos < len {
        let rest = &cleaned[pos..];
        let matched_len = LITERALS
            .iter()
            .find(|&&lit| rest.starts_with(lit))
            .map_or(0, |lit| lit.len());
        if matched_len > 0 {
            pos += matched_len;
            continue;
        }
        if let Some(ch) = rest.chars().next() {
            name_out.push(ch);
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
}

/// Normalize a 7-byte ASCII signature ID (`abc-123` -> `ABC-123`) using a stack buffer when possible.
fn normalize_sig_id<'a>(raw: &'a str, stack_buf: &'a mut [u8; 7]) -> Cow<'a, str> {
    let bytes = raw.as_bytes();
    if bytes.len() == 7 && bytes.is_ascii() {
        for (dst, &src) in stack_buf.iter_mut().zip(bytes) {
            *dst = src.to_ascii_uppercase();
        }
        if let Ok(s) = std::str::from_utf8(stack_buf) {
            return Cow::Borrowed(s);
        }
    }
    Cow::Owned(raw.to_uppercase())
}

/// Copy `text` into `out` while stripping spaces (e.g. `"100.0 %"` -> `"100.0%"`).
fn push_pct_stripped(text: &str, out: &mut String) {
    for ch in text.chars() {
        if ch != ' ' {
            out.push(ch);
        }
    }
}

/// Parse a tab-delimited Probe Scanner chunk into `(group, name_slice)` and populate `pct_buf`.
fn parse_tab_probe_chunk<'a>(
    chunk: &'a str,
    rx: &ProbeScannerRegexes,
    pct_buf: &mut String,
) -> (String, &'a str) {
    let mut group = String::new();
    let mut name_slice: &str = "";

    for raw_col in chunk.split('\t') {
        let col = raw_col.trim();
        if col.is_empty()
            || col.eq_ignore_ascii_case("cosmic signature")
            || col.eq_ignore_ascii_case("cosmic anomaly")
            || rx.dist.is_match(col)
        {
            continue;
        }
        if col.ends_with('%') {
            pct_buf.clear();
            push_pct_stripped(col, pct_buf);
            continue;
        }
        if group.is_empty() && is_known_sig_group_keyword(col) {
            group = normalize_sig_group(col);
        } else if name_slice.is_empty() {
            name_slice = col;
        }
    }

    if pct_buf.is_empty() {
        if let Some(m) = rx.pct.find(chunk) {
            push_pct_stripped(m.as_str(), pct_buf);
        } else {
            pct_buf.push_str("0%");
        }
    }
    if group.is_empty() {
        group = "Cosmic Signature".to_string();
    }
    (group, name_slice)
}

/// Parse a collapsed (non-tab) Probe Scanner chunk into `(group, name_slice)` and populate `pct_buf`.
fn parse_collapsed_probe_chunk<'a>(
    chunk: &str,
    rx: &ProbeScannerRegexes,
    pct_buf: &mut String,
    cleaned_buf: &mut String,
    name_buf: &'a mut String,
) -> (String, &'a str) {
    if let Some(m) = rx.pct.find(chunk) {
        push_pct_stripped(m.as_str(), pct_buf);
    } else {
        pct_buf.push_str("0%");
    }
    strip_collapsed_chunk_into(chunk, &rx.dist, &rx.pct, cleaned_buf);
    let cleaned = cleaned_buf.trim();
    let group = normalize_sig_group(cleaned);
    strip_sig_group_literals_into(cleaned, name_buf);
    (group, name_buf.trim())
}

/// Parsed fields for one Probe Scanner signature ready to upsert into a [`WormholeNode`].
struct ParsedSignature<'a> {
    sig_id: &'a str,
    group: String,
    name: &'a str,
    signal_pct: &'a str,
}

/// Upsert a [`ParsedSignature`] into `node.signatures`; returns `(added_new, modified)`.
fn upsert_parsed_signature(
    node: &mut WormholeNode,
    sig_index: &mut FxHashMap<String, usize>,
    parsed: ParsedSignature<'_>,
    now_str: &str,
) -> (bool, bool) {
    if let Some(&existing_idx) = sig_index.get(parsed.sig_id) {
        let existing = &mut node.signatures[existing_idx];
        if !parsed.group.is_empty() {
            existing.group = parsed.group;
        }
        if !parsed.name.is_empty() {
            existing.name = parsed.name.to_string();
        }
        if !parsed.signal_pct.is_empty() {
            existing.signal_pct = parsed.signal_pct.to_string();
        }
        existing.updated_at.clear();
        existing.updated_at.push_str(now_str);
        return (false, true);
    }
    if node.signatures.len() >= MAX_SIGS_PER_NODE {
        return (false, false);
    }

    let new_idx = node.signatures.len();
    let id_owned = parsed.sig_id.to_string();
    node.signatures.push(CosmicSignature {
        sig_id: id_owned.clone(),
        group: parsed.group,
        name: parsed.name.to_string(),
        signal_pct: if parsed.signal_pct.is_empty() {
            "0%".to_string()
        } else {
            parsed.signal_pct.to_string()
        },
        updated_at: now_str.to_string(),
    });
    sig_index.insert(id_owned, new_idx);
    (true, true)
}

/// Resolve an optional user class override, falling back to `auto_class` for empty/`"Auto"` values.
#[inline]
fn resolve_class_override(class_override: Option<&str>, auto_class: String) -> String {
    match class_override {
        Some(c) if !c.is_empty() && !c.eq_ignore_ascii_case("Auto") => c.to_string(),
        _ => auto_class,
    }
}

/// Optional metadata overrides when inserting a system into a wormhole chain.
#[derive(Debug, Clone, Copy)]
pub struct WormholeSystemOptions<'a> {
    pub class_override: Option<&'a str>,
    pub mass_state: MassState,
    pub lifetime_state: LifetimeState,
    pub lifetime_hours_override: Option<u32>,
}

impl Default for WormholeSystemOptions<'_> {
    fn default() -> Self {
        Self {
            class_override: None,
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
            lifetime_hours_override: None,
        }
    }
}

impl WormholeChain {
    /// Return the current monotonic revision counter incremented on every state mutation.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Increment the internal revision counter.
    #[inline]
    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Look up wormhole type specifications (mass, jump mass, lifetime) by code (e.g. `"K162"`, `"B274"`).
    pub fn lookup_wormhole_type(code: &str) -> Option<&'static WormholeTypeInfo> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return None;
        }
        let types = &wormhole_data().wormhole_types;
        let bytes = trimmed.as_bytes();
        if bytes.len() <= 32 && bytes.is_ascii() {
            let mut buf = [0u8; 32];
            for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
                *dst = src.to_ascii_uppercase();
            }
            if let Ok(upper) = std::str::from_utf8(&buf[..bytes.len()]) {
                return types.get(upper);
            }
        }
        let key = trimmed.to_uppercase();
        types.get(&key)
    }

    /// Resolve `(wh_class, weather_effect, statics)` for a J-Space or K-Space solar system name.
    pub fn lookup_system_metadata(name: &str) -> (String, Option<String>, Vec<String>) {
        let trimmed = name.trim();
        let data = wormhole_data();

        // Case-insensitive match against `canonical_wh_systems` (fixes `"Thera"` mixed-case key!)
        if let Some((_, canon)) = data
            .canonical_wh_systems
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(trimmed))
        {
            return (
                canon.class_label(),
                canon.effect.clone(),
                canon.statics.clone(),
            );
        }

        let tb = trimmed.as_bytes();
        if tb.len() == 7
            && matches!(tb[0], b'J' | b'j')
            && tb[1..].iter().all(|b| b.is_ascii_digit())
        {
            return (classify_j_number(trimmed).to_string(), None, Vec::new());
        }

        // Check K-Space map without cloning SolarSystem strings
        if let Some((_, view)) = crate::subsystems::map::eve_map().lookup_system_view(trimmed) {
            let cls = if view.security >= 0.45 {
                "Highsec"
            } else if view.security > 0.0 {
                "Lowsec"
            } else {
                "Nullsec"
            };
            return (cls.to_string(), None, Vec::new());
        }
        ("Unknown".to_string(), None, Vec::new())
    }

    /// Add a new solar system node to the chain with default [`WormholeSystemOptions`].
    pub fn add_system(&mut self, name: &str, parent_id: Option<usize>, wh_type: &str) -> usize {
        self.add_system_with_options(name, parent_id, wh_type, WormholeSystemOptions::default())
    }

    /// Add a new solar system node to the chain with explicit class, mass, and lifetime overrides.
    pub fn add_system_with_options(
        &mut self,
        name: &str,
        parent_id: Option<usize>,
        wh_type: &str,
        opts: WormholeSystemOptions<'_>,
    ) -> usize {
        if self.nodes.len() >= MAX_CHAIN_NODES {
            return parent_id
                .or_else(|| self.nodes.first().map(|n| n.id))
                .unwrap_or(0);
        }
        let trimmed = name.trim();
        let wh_code = wh_type.trim().to_uppercase();
        let (auto_class, effect, statics) = Self::lookup_system_metadata(trimmed);
        let wh_class = resolve_class_override(opts.class_override, auto_class);
        let wh_info = Self::lookup_wormhole_type(&wh_code);
        let max_mass_kg = wh_info.map(|w| w.max_mass_kg).unwrap_or(2_000_000_000);
        let jump_mass_kg = wh_info.map(|w| w.jump_mass_kg).unwrap_or(300_000_000);
        let lifetime_hours = opts
            .lifetime_hours_override
            .unwrap_or_else(|| wh_info.map(|w| w.lifetime_hours).unwrap_or(24));

        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.nodes.push(WormholeNode {
            id,
            system_name: trimmed.to_string(),
            wh_class,
            effect,
            statics,
            parent_id,
            incoming_wh_type: wh_code,
            mass_state: opts.mass_state,
            lifetime_state: opts.lifetime_state,
            created_at_utc: Utc::now().timestamp(),
            max_mass_kg,
            jump_mass_kg,
            mass_used_kg: 0,
            lifetime_hours,
            notes: String::new(),
            signatures: Vec::new(),
        });
        self.bump_revision();
        id
    }

    /// Collect node indices walking from `start_idx` up to its root, guarded against cycles.
    fn collect_path_to_root(&self, start_idx: usize) -> Vec<usize> {
        let mut path = Vec::with_capacity(8);
        let mut seen = FxHashSet::default();
        let mut cur_idx = Some(start_idx);
        while let Some(ci) = cur_idx {
            if !seen.insert(ci) {
                break;
            }
            path.push(ci);
            cur_idx = self.nodes[ci]
                .parent_id
                .and_then(|pid| self.nodes.iter().position(|n| n.id == pid));
        }
        path
    }

    /// Reverse parent pointers and edge wormhole types along `path` (from new root up to old root).
    fn reverse_parent_path(&mut self, path: &[usize]) {
        if path.len() <= 1 {
            return;
        }
        let prev_whs: Vec<String> = path
            .iter()
            .map(|&i| self.nodes[i].incoming_wh_type.clone())
            .collect();
        for k in 1..path.len() {
            let child_node_idx = path[k];
            let new_parent_id = self.nodes[path[k - 1]].id;
            self.nodes[child_node_idx].parent_id = Some(new_parent_id);
            let edge_wh = &prev_whs[k - 1];
            self.nodes[child_node_idx].incoming_wh_type = if edge_wh.is_empty() || edge_wh == "HOME"
            {
                "K162".to_string()
            } else {
                edge_wh.clone()
            };
        }
    }

    /// Attach any disconnected root nodes other than `target_id` as children of `target_id`.
    fn attach_stray_roots(&mut self, target_id: usize) {
        for n in &mut self.nodes {
            if n.parent_id.is_none() && n.id != target_id {
                n.parent_id = Some(target_id);
                if n.incoming_wh_type == "HOME" || n.incoming_wh_type.is_empty() {
                    n.incoming_wh_type = "K162".to_string();
                }
            }
        }
    }

    /// Promote an existing node at `idx` to be the chain's Home root, preserving tree invariants.
    fn promote_existing_home(&mut self, idx: usize, class_override: Option<&str>) -> usize {
        let target_id = self.nodes[idx].id;
        let path = self.collect_path_to_root(idx);
        self.reverse_parent_path(&path);
        self.attach_stray_roots(target_id);

        let node = &mut self.nodes[idx];
        node.parent_id = None;
        node.incoming_wh_type = "HOME".to_string();
        if let Some(c) = class_override
            && !c.is_empty()
            && !c.eq_ignore_ascii_case("Auto")
        {
            node.wh_class = c.to_string();
        }
        self.bump_revision();
        target_id
    }

    /// Non-destructive Set Home: preserves all existing nodes, links, and signatures.
    /// If `name` already exists in the chain, promotes it to Home by reversing parent pointers
    /// along the path from `target_id` up to `old_root` (preserving the tree invariant).
    /// Otherwise updates the existing root or prepends a new root.
    pub fn set_home_system(&mut self, name: &str, class_override: Option<&str>) -> usize {
        let trimmed = name.trim();
        if let Some(idx) = self
            .nodes
            .iter()
            .position(|n| n.system_name.eq_ignore_ascii_case(trimmed))
        {
            return self.promote_existing_home(idx, class_override);
        }

        if let Some(root) = self.nodes.iter_mut().find(|n| n.parent_id.is_none()) {
            let (auto_cls, effect, statics) = Self::lookup_system_metadata(trimmed);
            root.system_name = trimmed.to_string();
            root.wh_class = resolve_class_override(class_override, auto_cls);
            root.effect = effect;
            root.statics = statics;
            let id = root.id;
            self.bump_revision();
            return id;
        }

        self.add_system_with_options(
            trimmed,
            None,
            "HOME",
            WormholeSystemOptions {
                class_override,
                mass_state: MassState::Fresh,
                lifetime_state: LifetimeState::Stable,
                lifetime_hours_override: Some(0),
            },
        )
    }

    /// Add a cross-link / loop edge between two existing systems in the chain.
    pub fn add_extra_link(&mut self, from_id: usize, to_id: usize, wh_type: &str) {
        if from_id == to_id {
            return;
        }
        let has_from = self.nodes.iter().any(|n| n.id == from_id);
        let has_to = self.nodes.iter().any(|n| n.id == to_id);
        if !has_from || !has_to {
            return;
        }
        if self
            .extra_links
            .iter()
            .any(|l| l.from_id == from_id && l.to_id == to_id)
        {
            return;
        }
        self.extra_links.push(WormholeExtraLink {
            from_id,
            to_id,
            wh_type: wh_type.trim().to_uppercase(),
            source_sig_id: String::new(),
            target_sig_id: String::new(),
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
            is_locked: false,
            notes: String::new(),
        });
        self.bump_revision();
    }

    /// Log a ship mass jump (in kilograms) through `node_id` and update its [`MassState`].
    pub fn log_mass_jump(&mut self, node_id: usize, mass_kg: u64) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.mass_used_kg = node.mass_used_kg.saturating_add(mass_kg);
            if node.mass_state != MassState::Verge {
                let max_m = node.max_mass_kg.max(1);
                let pct_used = (node.mass_used_kg as f64) / (max_m as f64);
                node.mass_state = if pct_used >= 1.10 {
                    MassState::Verge
                } else if pct_used >= 0.90 {
                    MassState::Critical
                } else if pct_used >= 0.50 {
                    MassState::Reduced
                } else {
                    MassState::Fresh
                };
            }
            self.bump_revision();
        }
    }

    /// Reset tracked mass usage on `node_id` back to zero and [`MassState::Fresh`].
    pub fn reset_mass(&mut self, node_id: usize) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            node.mass_used_kg = 0;
            node.mass_state = MassState::Fresh;
            self.bump_revision();
        }
    }

    /// Update EOL statuses based on elapsed time; returns `(eol_count, expired_count)`.
    pub fn update_timers(&mut self) -> (usize, usize) {
        let mut eol = 0usize;
        let mut expired = 0usize;
        let mut changed = false;
        for node in &mut self.nodes {
            if node.parent_id.is_none() || node.lifetime_state == LifetimeState::NoTimer {
                continue;
            }
            let rem = node.remaining_hours();
            let prev = node.lifetime_state;
            if rem <= 0.0 {
                node.lifetime_state = LifetimeState::Critical;
                expired += 1;
            } else if rem <= 1.0 {
                node.lifetime_state = LifetimeState::Critical;
                eol += 1;
            } else if rem <= 4.0 {
                node.lifetime_state = LifetimeState::EndOfLife;
                eol += 1;
            }
            if node.lifetime_state != prev {
                changed = true;
            }
        }
        if changed {
            self.bump_revision();
        }
        (eol, expired)
    }

    /// Remove all expired non-root wormhole branches and their descendants.
    pub fn clear_expired(&mut self) -> usize {
        let expired_ids: Vec<usize> = self
            .nodes
            .iter()
            .filter(|n| n.is_expired())
            .map(|n| n.id)
            .collect();
        let before = self.nodes.len();
        for id in expired_ids {
            self.remove_system(id);
        }
        before.saturating_sub(self.nodes.len())
    }

    /// Auto-track a pilot jump from EVE Local chat: selects existing node or appends child to `active_node_id`.
    pub fn track_pilot_jump(&mut self, system_name: &str, active_node_id: usize) -> usize {
        let trimmed = system_name.trim();
        if trimmed.is_empty() {
            return active_node_id;
        }
        if self.nodes.is_empty() {
            return self.set_home_system(trimmed, None);
        }
        if let Some(existing) = self
            .nodes
            .iter()
            .find(|n| n.system_name.eq_ignore_ascii_case(trimmed))
        {
            return existing.id;
        }
        let parent = if self.nodes.iter().any(|n| n.id == active_node_id) {
            Some(active_node_id)
        } else {
            self.nodes.first().map(|n| n.id)
        };
        self.add_system(trimmed, parent, "K162")
    }

    /// Remove `id`, all of its descendant nodes, and any `extra_links` touching removed nodes.
    pub fn remove_system(&mut self, id: usize) {
        let mut to_remove = vec![id];
        let mut idx = 0;
        while idx < to_remove.len() {
            let cur = to_remove[idx];
            for n in &self.nodes {
                if n.parent_id == Some(cur) && !to_remove.contains(&n.id) {
                    to_remove.push(n.id);
                }
            }
            idx += 1;
        }
        let before_nodes = self.nodes.len();
        let before_links = self.extra_links.len();
        self.nodes.retain(|n| !to_remove.contains(&n.id));
        self.extra_links
            .retain(|l| !to_remove.contains(&l.from_id) && !to_remove.contains(&l.to_id));
        if self.nodes.len() != before_nodes || self.extra_links.len() != before_links {
            self.bump_revision();
        }
    }

    /// Remove a cosmic signature matching `sig_id` (case-insensitive) from `node_id`.
    pub fn remove_signature(&mut self, node_id: usize, sig_id: &str) {
        if let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) {
            let before = node.signatures.len();
            node.signatures
                .retain(|s| !s.sig_id.eq_ignore_ascii_case(sig_id));
            if node.signatures.len() != before {
                self.bump_revision();
            }
        }
    }

    /// Enforce soft node and per-node signature limits after deserialization.
    fn enforce_chain_caps(&mut self) {
        if self.nodes.len() > MAX_CHAIN_NODES {
            self.nodes.truncate(MAX_CHAIN_NODES);
        }
        for node in &mut self.nodes {
            if node.signatures.len() > MAX_SIGS_PER_NODE {
                node.signatures.truncate(MAX_SIGS_PER_NODE);
            }
        }
    }

    /// Break any cycles in `parent_id` links using 3-color DFS (0=unvisited, 1=visiting, 2=acyclic).
    fn break_parent_cycles(&mut self, id_to_idx: &FxHashMap<usize, usize>) {
        let mut state = vec![0u8; self.nodes.len()];
        let mut trail = Vec::new();
        for start in 0..self.nodes.len() {
            if state[start] != 0 {
                continue;
            }
            trail.clear();
            let mut cur = start;
            while state[cur] == 0 {
                state[cur] = 1;
                trail.push(cur);
                let Some(pid) = self.nodes[cur].parent_id else {
                    break;
                };
                let Some(&pidx) = id_to_idx.get(&pid) else {
                    self.nodes[cur].parent_id = None;
                    break;
                };
                if state[pidx] == 1 {
                    self.nodes[cur].parent_id = None;
                    break;
                } else if state[pidx] == 2 {
                    break;
                }
                cur = pidx;
            }
            for &vis in &trail {
                state[vis] = 2;
            }
        }
    }

    /// Remove self-loops, dangling endpoints, and duplicate edges from `extra_links`.
    fn prune_invalid_extra_links(&mut self, valid_ids: &FxHashSet<usize>) {
        let mut seen_links: FxHashSet<(usize, usize)> =
            FxHashSet::with_capacity_and_hasher(self.extra_links.len(), Default::default());
        self.extra_links.retain(|l| {
            l.from_id != l.to_id
                && valid_ids.contains(&l.from_id)
                && valid_ids.contains(&l.to_id)
                && seen_links.insert((l.from_id, l.to_id))
        });
    }

    /// Sanitize a deserialized chain: enforce node/sig soft caps, ensure `next_id > max(node.id)`,
    /// clear dangling/self/cyclic `parent_id`s, and prune invalid or duplicate `extra_links`.
    pub fn sanitize_after_load(&mut self) {
        self.enforce_chain_caps();

        let mut valid_ids: FxHashSet<usize> =
            FxHashSet::with_capacity_and_hasher(self.nodes.len(), Default::default());
        let mut id_to_idx: FxHashMap<usize, usize> =
            FxHashMap::with_capacity_and_hasher(self.nodes.len(), Default::default());
        let mut max_id = 0usize;
        for (idx, n) in self.nodes.iter().enumerate() {
            valid_ids.insert(n.id);
            id_to_idx.entry(n.id).or_insert(idx);
            max_id = max_id.max(n.id);
        }
        self.next_id = self.next_id.max(max_id.saturating_add(1)).max(1);

        for n in &mut self.nodes {
            if let Some(pid) = n.parent_id
                && (pid == n.id || !valid_ids.contains(&pid))
            {
                n.parent_id = None;
            }
        }

        self.break_parent_cycles(&id_to_idx);
        self.prune_invalid_extra_links(&valid_ids);
        self.bump_revision();
    }

    /// Upsert a cosmic signature by `sig_id` (used by both manual add and probe scanner ingest).
    pub fn add_or_update_signature(
        &mut self,
        node_id: usize,
        sig_id: &str,
        group: &str,
        name: &str,
        signal_pct: &str,
    ) -> bool {
        let Some(node) = self.nodes.iter_mut().find(|n| n.id == node_id) else {
            return false;
        };
        let norm_id = sig_id.trim().to_uppercase();
        if norm_id.is_empty() {
            return false;
        }
        let norm_group = normalize_sig_group(group);
        let now_str = default_updated_at();

        if let Some(existing) = node.signatures.iter_mut().find(|s| s.sig_id == norm_id) {
            if !norm_group.is_empty() {
                existing.group = norm_group;
            }
            if !name.trim().is_empty() {
                existing.name = name.trim().to_string();
            }
            if !signal_pct.trim().is_empty() {
                existing.signal_pct = signal_pct.trim().to_string();
            }
            existing.updated_at = now_str;
            self.bump_revision();
            false
        } else if node.signatures.len() >= MAX_SIGS_PER_NODE {
            false
        } else {
            node.signatures.push(CosmicSignature {
                sig_id: norm_id,
                group: norm_group,
                name: name.trim().to_string(),
                signal_pct: if signal_pct.trim().is_empty() {
                    "0%".to_string()
                } else {
                    signal_pct.trim().to_string()
                },
                updated_at: now_str,
            });
            self.bump_revision();
            true
        }
    }

    /// Parse EVE Probe Scanner clipboard copy-paste into cosmic signatures for a node.
    /// Supports both multi-line tab-delimited AND collapsed single-line pastes via
    /// `\b([A-Za-z]{3}-\d{3})\b`.
    pub fn ingest_probe_scanner(&mut self, node_id: usize, raw_text: &str) -> usize {
        let rx = probe_scanner_re();
        let raw_text = cap_utf8(raw_text, MAX_PROBE_SCAN_INPUT_BYTES);
        let Some(node_idx) = self.nodes.iter().position(|n| n.id == node_id) else {
            return 0;
        };

        let spans: Vec<(usize, usize)> = rx
            .sig
            .find_iter(raw_text)
            .map(|m| (m.start(), m.end()))
            .collect();
        if spans.is_empty() {
            return 0;
        }

        let now_str = default_updated_at();
        let node = &mut self.nodes[node_idx];
        let mut sig_index: FxHashMap<String, usize> =
            FxHashMap::with_capacity_and_hasher(node.signatures.len(), Default::default());
        for (i, s) in node.signatures.iter().enumerate() {
            sig_index.insert(s.sig_id.clone(), i);
        }

        let mut cleaned_buf = String::with_capacity(128);
        let mut name_buf = String::with_capacity(128);
        let mut pct_buf = String::with_capacity(16);
        let mut added = 0usize;
        let mut modified = false;

        for (idx, &(start, end)) in spans.iter().enumerate() {
            let chunk_end = spans
                .get(idx + 1)
                .map_or(raw_text.len(), |&(next_start, _)| next_start);
            let chunk = raw_text[end..chunk_end].trim();

            let mut sig_upper_buf = [0u8; 7];
            let norm_id = normalize_sig_id(&raw_text[start..end], &mut sig_upper_buf);

            pct_buf.clear();
            let (group, name_slice) = if chunk.contains('\t') {
                parse_tab_probe_chunk(chunk, rx, &mut pct_buf)
            } else {
                parse_collapsed_probe_chunk(
                    chunk,
                    rx,
                    &mut pct_buf,
                    &mut cleaned_buf,
                    &mut name_buf,
                )
            };

            let (was_added, was_modified) = upsert_parsed_signature(
                node,
                &mut sig_index,
                ParsedSignature {
                    sig_id: &norm_id,
                    group,
                    name: name_slice,
                    signal_pct: &pct_buf,
                },
                &now_str,
            );
            if was_added {
                added += 1;
            }
            modified |= was_modified;
        }

        if modified {
            self.bump_revision();
        }
        added
    }

    /// Look up wormhole weather phenomenon description and stat modifiers for a given class (`C1`–`C6`).
    pub fn weather_effects(
        effect_name: &str,
        wh_class: &str,
    ) -> Option<(&'static str, &'static HashMap<String, f64>)> {
        static EMPTY_MODS: OnceLock<HashMap<String, f64>> = OnceLock::new();
        let phenom = wormhole_data().weather_phenomena.get(effect_name)?;
        let tier_ch = wh_class
            .trim_start_matches(['C', 'c'])
            .chars()
            .next()
            .filter(|c| ('1'..='6').contains(c))
            .unwrap_or('3');
        let tier = match tier_ch {
            '1' => "1",
            '2' => "2",
            '3' => "3",
            '4' => "4",
            '5' => "5",
            '6' => "6",
            _ => "3",
        };
        let mods = phenom
            .effects
            .get(tier)
            .unwrap_or_else(|| EMPTY_MODS.get_or_init(HashMap::new));
        Some((phenom.description.as_str(), mods))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ingest_probe_scanner_parses_tab_delimited_multiline_paste() {
        let mut chain = WormholeChain::default();
        let home_id = chain.set_home_system("J115405", None);
        let paste = "\
            abc-123\tCosmic Signature\tWormhole\tUnstable Wormhole\t100.0%\t4.20 AU\n\
            DEF-456\tCosmic Signature\tRelic Site\tRuined Sansha Crystal Quarry\t75.5 %\t1.10 AU\n\
            GHI-789\tCosmic Signature\t\t\t0.0%\t12.5 AU\n\
        ";
        let added = chain.ingest_probe_scanner(home_id, paste);
        assert_eq!(added, 3);
        let sigs = &chain.nodes[0].signatures;
        assert_eq!(sigs.len(), 3);

        assert_eq!(sigs[0].sig_id, "ABC-123");
        assert_eq!(sigs[0].group, "Wormhole");
        assert_eq!(sigs[0].name, "Unstable Wormhole");
        assert_eq!(sigs[0].signal_pct, "100.0%");

        assert_eq!(sigs[1].sig_id, "DEF-456");
        assert_eq!(sigs[1].group, "Relic Site");
        assert_eq!(sigs[1].name, "Ruined Sansha Crystal Quarry");
        assert_eq!(sigs[1].signal_pct, "75.5%");

        assert_eq!(sigs[2].sig_id, "GHI-789");
        assert_eq!(sigs[2].group, "Cosmic Signature");
        assert_eq!(sigs[2].name, "");
        assert_eq!(sigs[2].signal_pct, "0.0%");
    }

    #[test]
    fn ingest_probe_scanner_parses_collapsed_single_line_and_updates_existing() {
        let mut chain = WormholeChain::default();
        let home_id = chain.set_home_system("J115405", None);
        let collapsed = "JKL-111 Cosmic Signature Gas Site Instrumental Core Reservoir 100.0% 2.3 AU MNO-222 Cosmic Signature Data Site Forgotten Perimeter 50.0% 800 km";
        let added = chain.ingest_probe_scanner(home_id, collapsed);
        assert_eq!(added, 2);

        let sigs = &chain.nodes[0].signatures;
        assert_eq!(sigs[0].sig_id, "JKL-111");
        assert_eq!(sigs[0].group, "Gas Site");
        assert_eq!(sigs[0].name, "Instrumental Core Reservoir");
        assert_eq!(sigs[0].signal_pct, "100.0%");

        assert_eq!(sigs[1].sig_id, "MNO-222");
        assert_eq!(sigs[1].group, "Data Site");
        assert_eq!(sigs[1].name, "Forgotten Perimeter");
        assert_eq!(sigs[1].signal_pct, "50.0%");

        // Re-ingesting updates existing sig without incrementing `added`
        let updated = chain.ingest_probe_scanner(
            home_id,
            "MNO-222\tCosmic Signature\tData Site\tForgotten Perimeter\t100.0%\t1.0 AU",
        );
        assert_eq!(updated, 0);
        assert_eq!(chain.nodes[0].signatures[1].signal_pct, "100.0%");
    }

    #[test]
    fn ingest_probe_scanner_handles_invalid_node_and_empty_input() {
        let mut chain = WormholeChain::default();
        let home_id = chain.set_home_system("J115405", None);
        assert_eq!(
            chain.ingest_probe_scanner(9999, "ABC-123\tWormhole\t100%"),
            0
        );
        assert_eq!(chain.ingest_probe_scanner(home_id, "no signatures here"), 0);
    }

    #[test]
    fn set_home_system_promotes_child_and_reverses_parent_chain() {
        let mut chain = WormholeChain::default();
        let home_id = chain.set_home_system("J115405", None);
        let child_id = chain.add_system("J123456", Some(home_id), "B274");
        let grand_id = chain.add_system("J234567", Some(child_id), "U210");

        let new_home = chain.set_home_system("J234567", None);
        assert_eq!(new_home, grand_id);

        let grand = chain
            .nodes
            .iter()
            .find(|n| n.id == grand_id)
            .expect("grand");
        let child = chain
            .nodes
            .iter()
            .find(|n| n.id == child_id)
            .expect("child");
        let old_home = chain.nodes.iter().find(|n| n.id == home_id).expect("home");

        assert_eq!(grand.parent_id, None);
        assert_eq!(grand.incoming_wh_type, "HOME");
        assert_eq!(child.parent_id, Some(grand_id));
        assert_eq!(child.incoming_wh_type, "U210");
        assert_eq!(old_home.parent_id, Some(child_id));
        assert_eq!(old_home.incoming_wh_type, "B274");
    }

    #[test]
    fn sanitize_after_load_breaks_cycles_and_prunes_invalid_links() {
        let mut chain = WormholeChain::default();
        let n1 = chain.set_home_system("J115405", None);
        let n2 = chain.add_system("J123456", Some(n1), "K162");
        // Introduce a parent cycle (n1 -> n2 -> n1) and invalid/duplicate extra links
        chain.nodes[0].parent_id = Some(n2);
        chain.extra_links.push(WormholeExtraLink {
            from_id: n1,
            to_id: n1,
            wh_type: "K162".to_string(),
            source_sig_id: String::new(),
            target_sig_id: String::new(),
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
            is_locked: false,
            notes: String::new(),
        });
        chain.extra_links.push(WormholeExtraLink {
            from_id: n1,
            to_id: n2,
            wh_type: "K162".to_string(),
            source_sig_id: String::new(),
            target_sig_id: String::new(),
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
            is_locked: false,
            notes: String::new(),
        });
        chain.extra_links.push(WormholeExtraLink {
            from_id: n1,
            to_id: n2,
            wh_type: "K162".to_string(),
            source_sig_id: String::new(),
            target_sig_id: String::new(),
            mass_state: MassState::Fresh,
            lifetime_state: LifetimeState::Stable,
            is_locked: false,
            notes: String::new(),
        });

        chain.sanitize_after_load();
        assert!(chain.nodes.iter().any(|n| n.parent_id.is_none()));
        assert_eq!(chain.extra_links.len(), 1);
        assert!(chain.next_id > n2);
    }
}
