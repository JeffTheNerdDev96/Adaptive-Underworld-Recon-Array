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
use std::path::PathBuf;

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
    pub fn label(&self) -> &'static str {
        match self {
            Self::Ptt => "Push-to-Talk (PTT)",
            Self::Vad => "Voice Activity (VAD)",
            Self::OpenMic => "Open Mic",
        }
    }

    pub const ALL: [VoipTxMode; 3] = [Self::Ptt, Self::Vad, Self::OpenMic];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ChannelFilterMode {
    #[default]
    IntelChannels,
    CustomKeywords,
    AllChannels,
    AllianceOnly,
    CorpOnly,
    LocalOnly,
}

impl ChannelFilterMode {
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

    pub const ALL: [ChannelFilterMode; 6] = [
        ChannelFilterMode::IntelChannels,
        ChannelFilterMode::CustomKeywords,
        ChannelFilterMode::AllChannels,
        ChannelFilterMode::AllianceOnly,
        ChannelFilterMode::CorpOnly,
        ChannelFilterMode::LocalOnly,
    ];
}

fn default_eve_logs_dir() -> String {
    detect_eve_logs_dir().unwrap_or_default()
}
fn default_monitored_character() -> String {
    "Auto".to_string()
}
fn default_current_system() -> String {
    "Jita".to_string()
}
fn default_intel_channels() -> Vec<String> {
    vec!["Intel".to_string(), "Local".to_string()]
}
fn default_custom_intel_channels() -> String {
    "imperium, delve, horde, frt, winter, init, brave, snuff, standing, dock, recon, defense, scout, pvp"
        .to_string()
}
fn default_max_multibox_clients() -> usize {
    4
}
fn default_alert_max_hops() -> usize {
    5
}
fn default_true() -> bool {
    true
}
fn default_alert_volume_pct() -> u32 {
    75
}
fn default_alert_min_level() -> String {
    "ELEVATED".to_string()
}
fn default_alert_debounce_sec() -> u64 {
    20
}
fn default_intel_ttl_minutes() -> u64 {
    15
}
fn default_map_max_hops() -> usize {
    3
}
fn default_voip_ptt_key() -> String {
    "RightCtrl".to_string()
}
fn default_voip_vad_threshold() -> f32 {
    0.06
}
fn default_gain_pct() -> u32 {
    100
}
fn default_xmpp_resource() -> String {
    "AURA-Standard".to_string()
}
fn default_ui_scale() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_eve_logs_dir")]
    pub eve_logs_dir: String,
    #[serde(default)]
    pub pilot_name: String,
    #[serde(default = "default_monitored_character")]
    pub monitored_character: String,
    #[serde(default = "default_current_system")]
    pub current_system: String,
    #[serde(default = "default_intel_channels")]
    pub intel_channels: Vec<String>,
    #[serde(default)]
    pub channel_filter_mode: ChannelFilterMode,
    #[serde(default = "default_custom_intel_channels")]
    pub custom_intel_channels: String,
    #[serde(default = "default_max_multibox_clients")]
    pub max_multibox_clients: usize,
    #[serde(default = "default_alert_max_hops")]
    pub alert_max_hops: usize,
    #[serde(default = "default_true")]
    pub alert_sound_enabled: bool,
    #[serde(default = "default_alert_volume_pct")]
    pub alert_volume_pct: u32,
    #[serde(default = "default_true")]
    pub desktop_alerts_enabled: bool,
    #[serde(default = "default_alert_min_level")]
    pub alert_min_level: String,
    #[serde(default = "default_alert_debounce_sec")]
    pub alert_debounce_sec: u64,
    #[serde(default)]
    pub feed_in_range_only: bool,
    #[serde(default)]
    pub feed_hide_system_clears: bool,
    #[serde(default = "default_intel_ttl_minutes")]
    pub intel_ttl_minutes: u64,
    #[serde(default = "default_map_max_hops")]
    pub map_max_hops: usize,
    #[serde(default)]
    pub avoided_systems: Vec<String>,
    #[serde(default)]
    pub ansiblex_bridges: Vec<(String, String)>,
    #[serde(default = "default_voip_ptt_key")]
    pub voip_ptt_key: String,
    #[serde(default)]
    pub voip_tx_mode: VoipTxMode,
    #[serde(default = "default_voip_vad_threshold")]
    pub voip_vad_threshold: f32,
    #[serde(default = "default_gain_pct")]
    pub voip_input_gain_pct: u32,
    #[serde(default = "default_gain_pct")]
    pub voip_output_gain_pct: u32,
    #[serde(default = "default_xmpp_resource")]
    pub xmpp_resource: String,
    #[serde(default)]
    pub xmpp_nickname: String,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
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

impl AppConfig {
    /// Clamp numeric config fields to valid finite ranges after deserialization.
    pub fn sanitize(&mut self) {
        if !self.ui_scale.is_finite() {
            self.ui_scale = 1.0;
        } else {
            self.ui_scale = self.ui_scale.clamp(0.75, 2.0);
        }
        if !self.voip_vad_threshold.is_finite() {
            self.voip_vad_threshold = 0.06;
        } else {
            self.voip_vad_threshold = self.voip_vad_threshold.clamp(0.005, 0.5);
        }
        self.alert_volume_pct = self.alert_volume_pct.min(100);
        self.max_multibox_clients = self.max_multibox_clients.clamp(1, 32);
        self.intel_ttl_minutes = self.intel_ttl_minutes.clamp(1, 120);
        self.alert_max_hops = self.alert_max_hops.min(20);
        self.map_max_hops = self.map_max_hops.clamp(1, 5);
        self.alert_debounce_sec = self.alert_debounce_sec.min(120);
    }

    /// Resolve active channel keywords based on the selected `ChannelFilterMode`.
    pub fn effective_channel_keywords(&self) -> Vec<String> {
        match self.channel_filter_mode {
            ChannelFilterMode::AllChannels => Vec::new(),
            ChannelFilterMode::LocalOnly => vec!["local".to_string()],
            ChannelFilterMode::AllianceOnly => {
                let mut kws: Vec<String> = Vec::with_capacity(DEFAULT_INTEL_KEYWORDS.len() + 1);
                for &kw in DEFAULT_INTEL_KEYWORDS {
                    kws.push(kw.to_string());
                }
                kws.push("alliance".to_string());
                kws
            }
            ChannelFilterMode::CorpOnly => vec!["corp".to_string()],
            ChannelFilterMode::IntelChannels => {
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
            ChannelFilterMode::CustomKeywords => {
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
        }
    }
}

pub fn config_file_path() -> PathBuf {
    paths::config_file_path()
}

pub fn detect_eve_logs_dir() -> Option<String> {
    if let Some(user_dirs) = directories::UserDirs::new() {
        if let Some(docs) = user_dirs.document_dir() {
            let eve_logs = docs.join("EVE").join("logs");
            if eve_logs.is_dir() {
                return Some(eve_logs.to_string_lossy().into_owned());
            }
        }
        // Cross-platform fallback: Steam Proton / Flatpak / Lutris / Wine on Linux
        let home = user_dirs.home_dir();
        let proton_candidates = [
            home.join(".local/share/Steam/steamapps/compatdata/8500/pfx/drive_c/users/steamuser/Documents/EVE/logs"),
            home.join(".steam/steam/steamapps/compatdata/8500/pfx/drive_c/users/steamuser/Documents/EVE/logs"),
            home.join(".var/app/com.valvesoftware.Steam/data/Steam/steamapps/compatdata/8500/pfx/drive_c/users/steamuser/Documents/EVE/logs"),
            home.join("Games/eve-online/drive_c/users").join(whoami_fallback()).join("Documents/EVE/logs"),
        ];
        for cand in proton_candidates {
            if cand.is_dir() {
                return Some(cand.to_string_lossy().into_owned());
            }
        }
        if let Some(docs) = user_dirs.document_dir() {
            return Some(docs.join("EVE").join("logs").to_string_lossy().into_owned());
        }
    }
    None
}

fn whoami_fallback() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "steamuser".to_string())
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_file_path();
        match fs::read_to_string(&path) {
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

    pub fn save(&self) -> Result<(), String> {
        let path = config_file_path();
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

        let mut tmp_name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| "aura_config.json".into());
        tmp_name.push(".tmp");
        let tmp_path = path.with_file_name(tmp_name);

        let write_res = (|| -> std::io::Result<()> {
            let mut file = File::create(&tmp_path)?;
            file.write_all(json.as_bytes())?;
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp_path);
            log_diagnostic_error(
                AuraErrorCode::ConfigSaveFailed,
                "AppConfig::save",
                &format!("temp write failed for {}: {}", tmp_path.display(), e),
            );
            return Err(e.to_string());
        }

        if let Err(rename_err) = fs::rename(&tmp_path, &path) {
            if matches!(
                rename_err.kind(),
                ErrorKind::AlreadyExists | ErrorKind::PermissionDenied
            ) || cfg!(windows)
            {
                let _ = fs::remove_file(&path);
                if let Err(e2) = fs::rename(&tmp_path, &path) {
                    let _ = fs::remove_file(&tmp_path);
                    log_diagnostic_error(
                        AuraErrorCode::ConfigSaveFailed,
                        "AppConfig::save",
                        &format!("atomic rename failed for {}: {}", path.display(), e2),
                    );
                    return Err(e2.to_string());
                }
            } else {
                let _ = fs::remove_file(&tmp_path);
                log_diagnostic_error(
                    AuraErrorCode::ConfigSaveFailed,
                    "AppConfig::save",
                    &format!(
                        "atomic rename failed for {}: {}",
                        path.display(),
                        rename_err
                    ),
                );
                return Err(rename_err.to_string());
            }
        }
        Ok(())
    }

    pub fn chatlogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Chatlogs")
    }

    pub fn gamelogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Gamelogs")
    }
}
