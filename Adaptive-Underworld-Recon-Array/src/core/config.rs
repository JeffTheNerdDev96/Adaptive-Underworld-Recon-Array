// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Persistent local configuration.
// SECURITY NOTICE: XMPP and Mumble credentials are NEVER stored here or written
// to disk. They exist strictly in volatile memory for the active session only.

//! Persistent JSON user configuration (`aura_config.json`), channel filter modes, and VOIP transmit mode definitions.

use crate::core::error_handler::{AuraErrorCode, log_diagnostic_error};
use crate::core::fast_hash::FxHashSet;
use crate::core::paths;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Built-in EVE Online intel channel keywords matched when `ChannelFilterMode::IntelChannels` or `AllianceOnly` is active.
static DEFAULT_INTEL_KEYWORDS: &[&str] = &[
    "intel", "imperium", "delve", "horde", "frt", "winter", "init", "brave", "snuff", "standing",
    "dock", "recon", "defense", "scout", "pvp",
];

/// Transmit gating mode for the built-in Mumble VOIP client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VoipTxMode {
    /// Transmit only while Push-to-Talk button or global hotkey is held.
    #[default]
    Ptt,
    /// Voice Activity Detection: transmit automatically when mic RMS exceeds threshold.
    Vad,
    /// Open Microphone: continuously transmit whenever unmuted/undeafened.
    OpenMic,
}

impl VoipTxMode {
    /// Human-readable UI label for this VOIP transmit mode.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Ptt => "Push-to-Talk (PTT)",
            Self::Vad => "Voice Activity (VAD)",
            Self::OpenMic => "Open Mic",
        }
    }

    /// All supported VOIP transmit modes in UI display order.
    pub const ALL: [VoipTxMode; 3] = [Self::Ptt, Self::Vad, Self::OpenMic];
}

/// Strategy for selecting which EVE chatlog channels are monitored for intel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ChannelFilterMode {
    /// Match built-in intel keywords plus user-configured custom and explicit intel channels (excluding Local).
    #[default]
    IntelChannels,
    /// Match only the comma-separated custom channel keywords configured by the user.
    CustomKeywords,
    /// Monitor every EVE chatlog channel without keyword filtering.
    AllChannels,
    /// Match built-in intel keywords plus the `"alliance"` channel keyword.
    AllianceOnly,
    /// Monitor only corporation chat channels.
    CorpOnly,
    /// Monitor only Local chat channels.
    LocalOnly,
}

impl ChannelFilterMode {
    /// Human-readable UI label for this channel filter mode.
    pub fn label(&self) -> &'static str {
        match self {
            ChannelFilterMode::IntelChannels => {
                "Intel Channels (*.intel, *.imperium, *.horde, etc.)"
            }
            ChannelFilterMode::CustomKeywords => "Custom Channel Keywords...",
            ChannelFilterMode::AllChannels => "All Channels",
            ChannelFilterMode::AllianceOnly => "Alliance Only",
            ChannelFilterMode::CorpOnly => "Corp Only",
            ChannelFilterMode::LocalOnly => "Local Only",
        }
    }

    /// All supported channel filter modes in UI display order.
    pub const ALL: [ChannelFilterMode; 6] = [
        ChannelFilterMode::IntelChannels,
        ChannelFilterMode::CustomKeywords,
        ChannelFilterMode::AllChannels,
        ChannelFilterMode::AllianceOnly,
        ChannelFilterMode::CorpOnly,
        ChannelFilterMode::LocalOnly,
    ];
}

/// Default EVE logs directory discovered from standard OS/Proton paths.
fn default_eve_logs_dir() -> String {
    detect_eve_logs_dir().unwrap_or_default()
}
/// Default monitored character selection (`"Auto"`).
fn default_monitored_character() -> String {
    "Auto".to_string()
}
/// Default starting solar system (`"Jita"`).
fn default_current_system() -> String {
    "Jita".to_string()
}
/// Default explicit intel channel names.
fn default_intel_channels() -> Vec<String> {
    vec!["Intel".to_string(), "Local".to_string()]
}
/// Default comma-separated custom intel channel keywords.
fn default_custom_intel_channels() -> String {
    "imperium, delve, horde, frt, winter, init, brave, snuff, standing, dock, recon, defense, scout, pvp"
        .to_string()
}
/// Default maximum number of concurrent multibox EVE clients to track.
fn default_max_multibox_clients() -> usize {
    4
}
/// Default maximum jump distance for triggering proximity alerts.
fn default_alert_max_hops() -> usize {
    5
}
/// Serde helper returning `true` for boolean flags enabled by default.
fn default_true() -> bool {
    true
}
/// Default alert sound volume percentage (0..=100).
fn default_alert_volume_pct() -> u32 {
    75
}
/// Default minimum threat severity level that triggers alerts.
fn default_alert_min_level() -> String {
    "ELEVATED".to_string()
}
/// Default cooldown in seconds between repeated alerts for the same system.
fn default_alert_debounce_sec() -> u64 {
    20
}
/// Default time-to-live in minutes before intel entries expire.
fn default_intel_ttl_minutes() -> u64 {
    15
}
/// Default jump radius rendered on the tactical map.
fn default_map_max_hops() -> usize {
    3
}
/// Default Push-to-Talk hotkey name.
fn default_voip_ptt_key() -> String {
    "RightCtrl".to_string()
}
/// Default Voice Activity Detection RMS threshold.
fn default_voip_vad_threshold() -> f32 {
    0.06
}
/// Default VOIP audio gain percentage (`100` = unity gain).
fn default_gain_pct() -> u32 {
    100
}
/// Default XMPP JID resource identifier.
fn default_xmpp_resource() -> String {
    "AURA-Standard".to_string()
}
/// Default UI scaling factor (`1.0`).
fn default_ui_scale() -> f32 {
    1.0
}

/// Persistent application settings serialized to `aura_config.json`.
///
/// Credentials (XMPP and Mumble passwords) are intentionally excluded and kept
/// strictly in volatile memory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Path to the EVE Online logs root directory (containing `Chatlogs` and `Gamelogs`).
    #[serde(default = "default_eve_logs_dir")]
    pub eve_logs_dir: String,
    /// Active pilot display name.
    #[serde(default)]
    pub pilot_name: String,
    /// Character name to monitor, or `"Auto"` to follow the most recently active client.
    #[serde(default = "default_monitored_character")]
    pub monitored_character: String,
    /// Current solar system name used as the origin for jump-distance calculations.
    #[serde(default = "default_current_system")]
    pub current_system: String,
    /// Explicit chat channel names monitored when `ChannelFilterMode::IntelChannels` is active.
    #[serde(default = "default_intel_channels")]
    pub intel_channels: Vec<String>,
    /// Channel filtering strategy applied to EVE chatlog files.
    #[serde(default)]
    pub channel_filter_mode: ChannelFilterMode,
    /// Comma-separated custom keywords matched against chatlog filenames.
    #[serde(default = "default_custom_intel_channels")]
    pub custom_intel_channels: String,
    /// Maximum number of concurrent multibox EVE clients to monitor (`1..=32`).
    #[serde(default = "default_max_multibox_clients")]
    pub max_multibox_clients: usize,
    /// Maximum jump distance from the current system that triggers alerts (`0..=20`).
    #[serde(default = "default_alert_max_hops")]
    pub alert_max_hops: usize,
    /// Whether audible alert chimes are enabled.
    #[serde(default = "default_true")]
    pub alert_sound_enabled: bool,
    /// Audible alert volume percentage (`0..=100`).
    #[serde(default = "default_alert_volume_pct")]
    pub alert_volume_pct: u32,
    /// Whether OS desktop notifications are enabled for threat alerts.
    #[serde(default = "default_true")]
    pub desktop_alerts_enabled: bool,
    /// Minimum threat level label (e.g. `"ELEVATED"`) required to trigger alerts.
    #[serde(default = "default_alert_min_level")]
    pub alert_min_level: String,
    /// Minimum seconds between repeated alerts for the same system (`0..=120`).
    #[serde(default = "default_alert_debounce_sec")]
    pub alert_debounce_sec: u64,
    /// When `true`, filter the intel feed to systems within `alert_max_hops`.
    #[serde(default)]
    pub feed_in_range_only: bool,
    /// When `true`, hide `"clr"` / system-clear reports from the intel feed.
    #[serde(default)]
    pub feed_hide_system_clears: bool,
    /// Minutes before an intel report ages out (`1..=120`).
    #[serde(default = "default_intel_ttl_minutes")]
    pub intel_ttl_minutes: u64,
    /// Maximum jump radius shown on the tactical star map (`1..=5`).
    #[serde(default = "default_map_max_hops")]
    pub map_max_hops: usize,
    /// Solar system names avoided during route planning.
    #[serde(default)]
    pub avoided_systems: Vec<String>,
    /// User-defined Ansiblex jump bridge pairs `(origin_system, destination_system)`.
    #[serde(default)]
    pub ansiblex_bridges: Vec<(String, String)>,
    /// Global Push-to-Talk key identifier for Mumble VOIP.
    #[serde(default = "default_voip_ptt_key")]
    pub voip_ptt_key: String,
    /// Active VOIP transmit gating mode (`Ptt`, `Vad`, or `OpenMic`).
    #[serde(default)]
    pub voip_tx_mode: VoipTxMode,
    /// Voice Activity Detection RMS threshold (`0.005..=0.5`).
    #[serde(default = "default_voip_vad_threshold")]
    pub voip_vad_threshold: f32,
    /// VOIP microphone input gain percentage.
    #[serde(default = "default_gain_pct")]
    pub voip_input_gain_pct: u32,
    /// VOIP speaker output gain percentage.
    #[serde(default = "default_gain_pct")]
    pub voip_output_gain_pct: u32,
    /// XMPP resource identifier bound on login.
    #[serde(default = "default_xmpp_resource")]
    pub xmpp_resource: String,
    /// Preferred nickname used when joining XMPP MUC rooms.
    #[serde(default)]
    pub xmpp_nickname: String,
    /// UI zoom multiplier (`0.75..=2.0`).
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Whether UI scale is automatically adapted to display DPI/size.
    #[serde(default = "default_true")]
    pub auto_ui_scale: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            eve_logs_dir: default_eve_logs_dir(),
            pilot_name: String::new(),
            monitored_character: default_monitored_character(),
            current_system: default_current_system(),
            intel_channels: default_intel_channels(),
            channel_filter_mode: ChannelFilterMode::IntelChannels,
            custom_intel_channels: default_custom_intel_channels(),
            max_multibox_clients: default_max_multibox_clients(),
            alert_max_hops: default_alert_max_hops(),
            alert_sound_enabled: true,
            alert_volume_pct: default_alert_volume_pct(),
            desktop_alerts_enabled: true,
            alert_min_level: default_alert_min_level(),
            alert_debounce_sec: default_alert_debounce_sec(),
            feed_in_range_only: false,
            feed_hide_system_clears: false,
            intel_ttl_minutes: default_intel_ttl_minutes(),
            map_max_hops: default_map_max_hops(),
            avoided_systems: Vec::new(),
            ansiblex_bridges: Vec::new(),
            voip_ptt_key: default_voip_ptt_key(),
            voip_tx_mode: VoipTxMode::Ptt,
            voip_vad_threshold: default_voip_vad_threshold(),
            voip_input_gain_pct: default_gain_pct(),
            voip_output_gain_pct: default_gain_pct(),
            xmpp_resource: default_xmpp_resource(),
            xmpp_nickname: String::new(),
            ui_scale: default_ui_scale(),
            auto_ui_scale: true,
        }
    }
}

/// Clamp `value` to `[min, max]`, substituting `fallback` if `value` is NaN or infinite.
fn clamp_finite(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

/// Build the keyword list for `ChannelFilterMode::AllianceOnly`.
fn collect_alliance_keywords() -> Vec<String> {
    let mut kws: Vec<String> = Vec::with_capacity(DEFAULT_INTEL_KEYWORDS.len() + 1);
    for &kw in DEFAULT_INTEL_KEYWORDS {
        kws.push(kw.to_string());
    }
    kws.push("alliance".to_string());
    kws
}

impl AppConfig {
    /// Clamp numeric config fields to valid finite ranges after deserialization.
    pub fn sanitize(&mut self) {
        self.ui_scale = clamp_finite(self.ui_scale, 1.0, 0.75, 2.0);
        self.voip_vad_threshold = clamp_finite(self.voip_vad_threshold, 0.06, 0.005, 0.5);
        self.alert_volume_pct = self.alert_volume_pct.min(100);
        self.max_multibox_clients = self.max_multibox_clients.clamp(1, 32);
        self.intel_ttl_minutes = self.intel_ttl_minutes.clamp(1, 120);
        self.alert_max_hops = self.alert_max_hops.min(20);
        self.map_max_hops = self.map_max_hops.clamp(1, 5);
        self.alert_debounce_sec = self.alert_debounce_sec.min(120);
    }

    /// Collect deduplicated keywords for `ChannelFilterMode::IntelChannels` (excluding `"local"`).
    fn collect_intel_channel_keywords(&self) -> Vec<String> {
        let mut seen: FxHashSet<String> = FxHashSet::with_capacity_and_hasher(
            DEFAULT_INTEL_KEYWORDS.len() + 8,
            Default::default(),
        );
        let mut kws: Vec<String> = Vec::with_capacity(DEFAULT_INTEL_KEYWORDS.len() + 8);
        for &kw in DEFAULT_INTEL_KEYWORDS {
            let s = kw.to_string();
            seen.insert(s.clone());
            kws.push(s);
        }
        for extra in self
            .custom_intel_channels
            .split(',')
            .chain(self.intel_channels.iter().map(String::as_str))
        {
            let t = extra.trim().to_lowercase();
            if !t.is_empty() && t != "local" && seen.insert(t.clone()) {
                kws.push(t);
            }
        }
        kws
    }

    /// Collect deduplicated, lowercased custom channel keywords from `custom_intel_channels`.
    fn collect_custom_keywords(&self) -> Vec<String> {
        let mut seen: FxHashSet<String> = FxHashSet::default();
        let mut kws = Vec::new();
        for part in self.custom_intel_channels.split(',') {
            let t = part.trim().to_lowercase();
            if !t.is_empty() && seen.insert(t.clone()) {
                kws.push(t);
            }
        }
        kws
    }

    /// Resolve active channel keywords based on the selected `ChannelFilterMode`.
    pub fn effective_channel_keywords(&self) -> Vec<String> {
        match self.channel_filter_mode {
            ChannelFilterMode::AllChannels => Vec::new(),
            ChannelFilterMode::LocalOnly => vec!["local".to_string()],
            ChannelFilterMode::AllianceOnly => collect_alliance_keywords(),
            ChannelFilterMode::CorpOnly => vec!["corp".to_string()],
            ChannelFilterMode::IntelChannels => self.collect_intel_channel_keywords(),
            ChannelFilterMode::CustomKeywords => self.collect_custom_keywords(),
        }
    }
}

/// Return the canonical path to the persistent `aura_config.json` file.
pub fn config_file_path() -> PathBuf {
    paths::config_file_path()
}

/// Return Linux Steam/Proton/Flatpak/Lutris candidate paths for EVE Online logs.
fn proton_eve_log_candidates(home: &Path) -> [PathBuf; 4] {
    [
        home.join(".local/share/Steam/steamapps/compatdata/8500/pfx/drive_c/users/steamuser/Documents/EVE/logs"),
        home.join(".steam/steam/steamapps/compatdata/8500/pfx/drive_c/users/steamuser/Documents/EVE/logs"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam/steamapps/compatdata/8500/pfx/drive_c/users/steamuser/Documents/EVE/logs"),
        home.join("Games/eve-online/drive_c/users")
            .join(whoami_fallback())
            .join("Documents/EVE/logs"),
    ]
}

/// Auto-detect the EVE Online logs directory across native Documents and Linux Proton/Wine prefixes.
pub fn detect_eve_logs_dir() -> Option<String> {
    let user_dirs = directories::UserDirs::new()?;
    if let Some(docs) = user_dirs.document_dir() {
        let eve_logs = docs.join("EVE").join("logs");
        if eve_logs.is_dir() {
            return Some(eve_logs.to_string_lossy().into_owned());
        }
    }
    for cand in proton_eve_log_candidates(user_dirs.home_dir()) {
        if cand.is_dir() {
            return Some(cand.to_string_lossy().into_owned());
        }
    }
    user_dirs
        .document_dir()
        .map(|docs| docs.join("EVE").join("logs").to_string_lossy().into_owned())
}

/// Resolve the current OS username from environment variables, falling back to `"steamuser"`.
fn whoami_fallback() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "steamuser".to_string())
}

/// Compute the sibling `.tmp` staging path used for atomic config writes.
fn config_temp_path(path: &Path) -> PathBuf {
    let mut tmp_name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "aura_config.json".into());
    tmp_name.push(".tmp");
    path.with_file_name(tmp_name)
}

/// Write and `fsync` serialized JSON contents into the staging temp file.
fn write_temp_config_file(tmp_path: &Path, json: &str) -> std::io::Result<()> {
    let mut file = File::create(tmp_path)?;
    file.write_all(json.as_bytes())?;
    file.flush()?;
    file.sync_all()?;
    Ok(())
}

/// Atomically move `tmp_path` onto `dest_path`, retrying after removing `dest_path` on Windows/conflicts.
fn replace_config_file(tmp_path: &Path, dest_path: &Path) -> std::io::Result<()> {
    match fs::rename(tmp_path, dest_path) {
        Ok(()) => Ok(()),
        Err(rename_err)
            if matches!(
                rename_err.kind(),
                ErrorKind::AlreadyExists | ErrorKind::PermissionDenied
            ) || cfg!(windows) =>
        {
            let _ = fs::remove_file(dest_path);
            fs::rename(tmp_path, dest_path)
        }
        Err(rename_err) => Err(rename_err),
    }
}

impl AppConfig {
    /// Load configuration from `path`, falling back to `Self::default()` on missing or invalid JSON.
    fn load_from_path(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(content) => match serde_json::from_str::<AppConfig>(&content) {
                Ok(mut cfg) => {
                    if cfg.eve_logs_dir.trim().is_empty() {
                        cfg.eve_logs_dir = detect_eve_logs_dir().unwrap_or_default();
                    }
                    cfg.sanitize();
                    cfg
                }
                Err(e) => {
                    log_diagnostic_error(
                        AuraErrorCode::ConfigLoadFailed,
                        "AppConfig::load",
                        &format!("Failed to parse {}: {}", path.display(), e),
                    );
                    Self::default()
                }
            },
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    log_diagnostic_error(
                        AuraErrorCode::ConfigLoadFailed,
                        "AppConfig::load",
                        &format!("Failed to read {}: {}", path.display(), e),
                    );
                }
                Self::default()
            }
        }
    }

    /// Persist this configuration atomically to `path` via a synced `.tmp` staging file.
    fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            log_diagnostic_error(
                AuraErrorCode::ConfigSaveFailed,
                "AppConfig::save",
                &format!("create_dir_all failed: {}", e),
            );
            return Err(e.to_string());
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| {
            log_diagnostic_error(
                AuraErrorCode::ConfigSaveFailed,
                "AppConfig::save",
                &format!("serialization failed: {}", e),
            );
            e.to_string()
        })?;

        let tmp_path = config_temp_path(path);
        if let Err(e) = write_temp_config_file(&tmp_path, &json) {
            let _ = fs::remove_file(&tmp_path);
            log_diagnostic_error(
                AuraErrorCode::ConfigSaveFailed,
                "AppConfig::save",
                &format!("temp write failed for {}: {}", tmp_path.display(), e),
            );
            return Err(e.to_string());
        }

        if let Err(e) = replace_config_file(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            log_diagnostic_error(
                AuraErrorCode::ConfigSaveFailed,
                "AppConfig::save",
                &format!("atomic rename failed for {}: {}", path.display(), e),
            );
            return Err(e.to_string());
        }
        Ok(())
    }

    /// Load persistent configuration from `config_file_path()`, returning defaults if absent or corrupt.
    pub fn load() -> Self {
        Self::load_from_path(&config_file_path())
    }

    /// Atomically save this configuration to `config_file_path()`.
    pub fn save(&self) -> Result<(), String> {
        self.save_to_path(&config_file_path())
    }

    /// Return the EVE `Chatlogs` subdirectory under `eve_logs_dir`.
    pub fn chatlogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Chatlogs")
    }

    /// Return the EVE `Gamelogs` subdirectory under `eve_logs_dir`.
    pub fn gamelogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Gamelogs")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn defaults_are_consistent() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.monitored_character, "Auto");
        assert_eq!(cfg.current_system, "Jita");
        assert_eq!(cfg.alert_volume_pct, 75);
        assert_eq!(cfg.max_multibox_clients, 4);
        assert_eq!(cfg.alert_max_hops, 5);
        assert_eq!(cfg.map_max_hops, 3);
        assert_eq!(cfg.voip_tx_mode, VoipTxMode::Ptt);
        assert_eq!(cfg.channel_filter_mode, ChannelFilterMode::IntelChannels);
        assert!((cfg.ui_scale - 1.0).abs() < f32::EPSILON);
        assert!(cfg.auto_ui_scale);
    }

    #[test]
    fn enum_metadata_and_log_paths_are_consistent() {
        assert_eq!(VoipTxMode::ALL.len(), 3);
        assert!(VoipTxMode::ALL.iter().all(|m| !m.label().is_empty()));
        assert_eq!(ChannelFilterMode::ALL.len(), 6);
        assert!(ChannelFilterMode::ALL.iter().all(|m| !m.label().is_empty()));

        let custom = AppConfig {
            eve_logs_dir: "/tmp/eve".to_string(),
            ..AppConfig::default()
        };
        assert_eq!(
            custom.chatlogs_dir(),
            PathBuf::from("/tmp/eve").join("Chatlogs")
        );
        assert_eq!(
            custom.gamelogs_dir(),
            PathBuf::from("/tmp/eve").join("Gamelogs")
        );
    }

    #[test]
    fn sanitize_clamps_bounds_and_recovers_non_finite_floats() {
        let mut cfg = AppConfig {
            ui_scale: f32::NAN,
            voip_vad_threshold: f32::INFINITY,
            alert_volume_pct: 250,
            max_multibox_clients: 0,
            intel_ttl_minutes: 999,
            alert_max_hops: 50,
            map_max_hops: 0,
            alert_debounce_sec: 500,
            ..AppConfig::default()
        };
        cfg.sanitize();
        assert!((cfg.ui_scale - 1.0).abs() < f32::EPSILON);
        assert!((cfg.voip_vad_threshold - 0.06).abs() < f32::EPSILON);
        assert_eq!(cfg.alert_volume_pct, 100);
        assert_eq!(cfg.max_multibox_clients, 1);
        assert_eq!(cfg.intel_ttl_minutes, 120);
        assert_eq!(cfg.alert_max_hops, 20);
        assert_eq!(cfg.map_max_hops, 1);
        assert_eq!(cfg.alert_debounce_sec, 120);

        cfg.ui_scale = 0.2;
        cfg.voip_vad_threshold = 0.9;
        cfg.max_multibox_clients = 99;
        cfg.intel_ttl_minutes = 0;
        cfg.map_max_hops = 12;
        cfg.sanitize();
        assert!((cfg.ui_scale - 0.75).abs() < f32::EPSILON);
        assert!((cfg.voip_vad_threshold - 0.5).abs() < f32::EPSILON);
        assert_eq!(cfg.max_multibox_clients, 32);
        assert_eq!(cfg.intel_ttl_minutes, 1);
        assert_eq!(cfg.map_max_hops, 5);
    }

    #[test]
    fn effective_channel_keywords_handles_every_filter_mode() {
        let mut cfg = AppConfig {
            channel_filter_mode: ChannelFilterMode::AllChannels,
            ..AppConfig::default()
        };
        assert!(cfg.effective_channel_keywords().is_empty());

        cfg.channel_filter_mode = ChannelFilterMode::LocalOnly;
        assert_eq!(cfg.effective_channel_keywords(), vec!["local"]);

        cfg.channel_filter_mode = ChannelFilterMode::CorpOnly;
        assert_eq!(cfg.effective_channel_keywords(), vec!["corp"]);

        cfg.channel_filter_mode = ChannelFilterMode::AllianceOnly;
        let alliance = cfg.effective_channel_keywords();
        assert!(alliance.contains(&"alliance".to_string()));
        assert!(alliance.contains(&"intel".to_string()));

        cfg.channel_filter_mode = ChannelFilterMode::CustomKeywords;
        cfg.custom_intel_channels = " Alpha, beta , ALPHA , , ".to_string();
        assert_eq!(cfg.effective_channel_keywords(), vec!["alpha", "beta"]);

        cfg.channel_filter_mode = ChannelFilterMode::IntelChannels;
        cfg.intel_channels = vec!["Local".to_string(), "CustomRoom".to_string()];
        let intel = cfg.effective_channel_keywords();
        assert!(!intel.contains(&"local".to_string()));
        assert!(intel.contains(&"customroom".to_string()));
        assert!(intel.contains(&"alpha".to_string()));
    }

    #[test]
    fn json_serialization_round_trip_and_missing_fields_default() {
        let from_empty: AppConfig = serde_json::from_str("{}").expect("empty json defaults");
        assert_eq!(from_empty.current_system, "Jita");
        assert_eq!(from_empty.alert_min_level, "ELEVATED");

        let original = AppConfig {
            pilot_name: "Recon Pilot".to_string(),
            current_system: "1DQ1-A".to_string(),
            voip_tx_mode: VoipTxMode::Vad,
            channel_filter_mode: ChannelFilterMode::CustomKeywords,
            avoided_systems: vec!["Uedama".to_string()],
            ansiblex_bridges: vec![("1DQ1-A".to_string(), "T5ZI-S".to_string())],
            ui_scale: 1.25,
            ..AppConfig::default()
        };

        let json = serde_json::to_string_pretty(&original).expect("serialize");
        let decoded: AppConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(decoded.pilot_name, "Recon Pilot");
        assert_eq!(decoded.current_system, "1DQ1-A");
        assert_eq!(decoded.voip_tx_mode, VoipTxMode::Vad);
        assert_eq!(
            decoded.channel_filter_mode,
            ChannelFilterMode::CustomKeywords
        );
        assert_eq!(decoded.avoided_systems, vec!["Uedama"]);
        assert_eq!(
            decoded.ansiblex_bridges,
            vec![("1DQ1-A".to_string(), "T5ZI-S".to_string())]
        );
        assert!((decoded.ui_scale - 1.25).abs() < f32::EPSILON);
    }

    #[test]
    fn save_and_load_round_trip_sanitizes_persisted_config() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("aura_cfg_test_{}_{}", std::process::id(), nanos));
        let path = dir.join("aura_config.json");

        let cfg = AppConfig {
            eve_logs_dir: "/custom/eve/logs".to_string(),
            current_system: "MJ-5F9".to_string(),
            alert_volume_pct: 180, // should clamp to 100 on load
            ..AppConfig::default()
        };

        cfg.save_to_path(&path).expect("save config");
        let loaded = AppConfig::load_from_path(&path);
        assert_eq!(loaded.eve_logs_dir, "/custom/eve/logs");
        assert_eq!(loaded.current_system, "MJ-5F9");
        assert_eq!(loaded.alert_volume_pct, 100);

        let _ = fs::remove_file(&path);
        let _ = fs::remove_dir(&dir);
    }
}
