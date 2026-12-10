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
use crate::core::paths;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub eve_logs_dir: String,
    pub pilot_name: String,
    pub monitored_character: String,
    pub current_system: String,
    pub intel_channels: Vec<String>,
    pub channel_filter_mode: ChannelFilterMode,
    pub custom_intel_channels: String,
    pub max_multibox_clients: usize,
    pub alert_max_hops: usize,
    pub alert_sound_enabled: bool,
    pub alert_volume_pct: u32,
    pub desktop_alerts_enabled: bool,
    pub alert_min_level: String,
    pub alert_debounce_sec: u64,
    pub feed_in_range_only: bool,
    pub feed_hide_system_clears: bool,
    pub intel_ttl_minutes: u64,
    pub map_max_hops: usize,
    pub avoided_systems: Vec<String>,
    pub ansiblex_bridges: Vec<(String, String)>,
    pub voip_ptt_key: String,
    pub voip_tx_mode: VoipTxMode,
    pub voip_vad_threshold: f32,
    pub voip_input_gain_pct: u32,
    pub voip_output_gain_pct: u32,
    pub xmpp_resource: String,
    pub xmpp_nickname: String,
    pub ui_scale: f32,
    pub auto_ui_scale: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_logs = detect_eve_logs_dir().unwrap_or_default();
        Self {
            eve_logs_dir: default_logs,
            pilot_name: String::new(),
            monitored_character: "Auto".to_string(),
            current_system: "Jita".to_string(),
            intel_channels: vec!["Intel".to_string(), "Local".to_string()],
            channel_filter_mode: ChannelFilterMode::IntelChannels,
            custom_intel_channels: "imperium, delve, horde, frt, winter, init, brave, snuff, standing, dock, recon, defense, scout, pvp".to_string(),
            max_multibox_clients: 4,
            alert_max_hops: 5,
            alert_sound_enabled: true,
            alert_volume_pct: 75,
            desktop_alerts_enabled: true,
            alert_min_level: "ELEVATED".to_string(),
            alert_debounce_sec: 20,
            feed_in_range_only: false,
            feed_hide_system_clears: false,
            intel_ttl_minutes: 15,
            map_max_hops: 3,
            avoided_systems: Vec::new(),
            ansiblex_bridges: Vec::new(),
            voip_ptt_key: "RightCtrl".to_string(),
            voip_tx_mode: VoipTxMode::Ptt,
            voip_vad_threshold: 0.06,
            voip_input_gain_pct: 100,
            voip_output_gain_pct: 100,
            xmpp_resource: "AURA-Standard".to_string(),
            xmpp_nickname: String::new(),
            ui_scale: 1.0,
            auto_ui_scale: true,
        }
    }
}

impl AppConfig {
    /// Resolve active channel keywords based on the selected `ChannelFilterMode`.
    pub fn effective_channel_keywords(&self) -> Vec<String> {
        let default_intel = || {
            vec![
                "intel".to_string(),
                "imperium".to_string(),
                "delve".to_string(),
                "horde".to_string(),
                "frt".to_string(),
                "winter".to_string(),
                "init".to_string(),
                "brave".to_string(),
                "snuff".to_string(),
                "standing".to_string(),
                "dock".to_string(),
                "recon".to_string(),
                "defense".to_string(),
                "scout".to_string(),
                "pvp".to_string(),
            ]
        };
        match self.channel_filter_mode {
            ChannelFilterMode::AllChannels => Vec::new(),
            ChannelFilterMode::LocalOnly => vec!["local".to_string()],
            ChannelFilterMode::AllianceOnly => {
                let mut kws = default_intel();
                kws.push("alliance".to_string());
                kws
            }
            ChannelFilterMode::CorpOnly => vec!["corp".to_string()],
            ChannelFilterMode::IntelChannels => {
                let mut kws = default_intel();
                for extra in self
                    .custom_intel_channels
                    .split(',')
                    .chain(self.intel_channels.iter().map(String::as_str))
                {
                    let t = extra.trim().to_lowercase();
                    if !t.is_empty() && t != "local" && !kws.contains(&t) {
                        kws.push(t);
                    }
                }
                kws
            }
            ChannelFilterMode::CustomKeywords => self
                .custom_intel_channels
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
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
        if let Ok(content) = fs::read_to_string(&path) {
            match serde_json::from_str::<AppConfig>(&content) {
                Ok(cfg) => return cfg,
                Err(e) => {
                    log_diagnostic_error(
                        AuraErrorCode::ConfigLoadFailed,
                        "AppConfig::load",
                        &format!("Failed to parse {}: {}", path.display(), e),
                    );
                }
            }
        }
        Self::default()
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
        fs::write(&path, json).map_err(|e| {
            log_diagnostic_error(
                AuraErrorCode::ConfigSaveFailed,
                "AppConfig::save",
                &format!("write failed for {}: {}", path.display(), e),
            );
            e.to_string()
        })
    }

    pub fn chatlogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Chatlogs")
    }

    pub fn gamelogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Gamelogs")
    }
}
