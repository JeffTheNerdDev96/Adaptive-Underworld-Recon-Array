// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Persistent local configuration.
// SECURITY NOTICE: XMPP and Mumble credentials are NEVER stored here or written
// to disk. They exist strictly in volatile memory for the active session only.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub eve_logs_dir: String,
    pub pilot_name: String,
    pub current_system: String,
    pub intel_channels: Vec<String>,
    pub alert_max_hops: usize,
    pub alert_sound_enabled: bool,
    pub intel_ttl_minutes: u64,
    pub map_max_hops: usize,
    pub avoided_systems: Vec<String>,
    pub ui_scale: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        let default_logs = detect_eve_logs_dir().unwrap_or_default();
        Self {
            eve_logs_dir: default_logs,
            pilot_name: String::new(),
            current_system: "Jita".to_string(),
            intel_channels: vec![
                "Intel".to_string(),
                "Local".to_string(),
            ],
            alert_max_hops: 5,
            alert_sound_enabled: true,
            intel_ttl_minutes: 15,
            map_max_hops: 3,
            avoided_systems: Vec::new(),
            ui_scale: 1.0,
        }
    }
}

pub fn config_file_path() -> PathBuf {
    if let Some(proj) = directories::ProjectDirs::from("com", "JeffTheNerdDev96", "AURA-Rust") {
        let dir = proj.config_dir();
        let _ = fs::create_dir_all(dir);
        return dir.join("aura_config.json");
    }
    PathBuf::from("aura_config.json")
}

pub fn detect_eve_logs_dir() -> Option<String> {
    if let Some(user_dirs) = directories::UserDirs::new() {
        if let Some(docs) = user_dirs.document_dir() {
            let eve_logs = docs.join("EVE").join("logs");
            if eve_logs.is_dir() {
                return Some(eve_logs.to_string_lossy().into_owned());
            }
            return Some(eve_logs.to_string_lossy().into_owned());
        }
    }
    None
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_file_path();
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&content) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_file_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, json).map_err(|e| e.to_string())
    }

    pub fn chatlogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Chatlogs")
    }

    pub fn gamelogs_dir(&self) -> PathBuf {
        PathBuf::from(&self.eve_logs_dir).join("Gamelogs")
    }
}
