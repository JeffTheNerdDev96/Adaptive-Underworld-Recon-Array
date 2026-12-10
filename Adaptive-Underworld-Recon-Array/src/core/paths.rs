// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Cross-platform application directory resolution (100% Pure Rust):
// - Supports portable mode via `AURA_PORTABLE=1` (stores config/data/logs next
//   to the executable so USB / self-contained folders never touch AppData).
// - Supports explicit environment overrides: `AURA_CONFIG_DIR`, `AURA_DATA_DIR`,
//   and `AURA_LOG_DIR`.
// - Falls back to OS-standard locations via `directories::ProjectDirs`.

//! Cross-platform config, data, and log directory resolution with Portable Mode (`AURA_PORTABLE=1`) and environment overrides.

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

struct DefaultProjectPaths {
    config_dir: PathBuf,
    data_local_dir: PathBuf,
}

fn default_project_paths() -> Option<&'static DefaultProjectPaths> {
    static DEFAULT_DIRS: OnceLock<Option<DefaultProjectPaths>> = OnceLock::new();
    DEFAULT_DIRS
        .get_or_init(|| {
            directories::ProjectDirs::from("com", "JeffTheNerdDev96", "AURA").map(|p| {
                DefaultProjectPaths {
                    config_dir: p.config_dir().to_path_buf(),
                    data_local_dir: p.data_local_dir().to_path_buf(),
                }
            })
        })
        .as_ref()
}

/// Returns `true` if portable mode is enabled via `AURA_PORTABLE=1` (or `true`/`yes`).
pub fn is_portable_mode() -> bool {
    std::env::var("AURA_PORTABLE")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
}

/// Base directory next to the running binary (used in portable mode).
fn portable_root() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Resolve the directory for persistent configuration files (`aura_config.json`,
/// `aura_saved_fits.json`). Does not create directories on read-only lookups.
pub fn config_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("AURA_CONFIG_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if is_portable_mode() {
        portable_root().join("config")
    } else {
        default_config_dir()
    }
}

fn default_config_dir() -> PathBuf {
    default_project_paths()
        .map(|p| p.config_dir.clone())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Resolve the directory for local user data files (saved chains, exports).
/// Does not create directories on read-only lookups.
pub fn data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("AURA_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if is_portable_mode() {
        portable_root().join("data")
    } else {
        default_data_dir()
    }
}

fn default_data_dir() -> PathBuf {
    default_project_paths()
        .map(|p| p.data_local_dir.clone())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Resolve the directory for diagnostic and crash logs (`crash.log`).
/// Does not create directories on read-only lookups.
pub fn logs_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("AURA_LOG_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if is_portable_mode() {
        portable_root().join("logs")
    } else {
        default_logs_dir()
    }
}

fn default_logs_dir() -> PathBuf {
    default_project_paths()
        .map(|p| p.data_local_dir.join("logs"))
        .unwrap_or_else(|| PathBuf::from("logs"))
}

/// Path to the main persistent configuration JSON file.
pub fn config_file_path() -> PathBuf {
    config_dir().join("aura_config.json")
}

/// Path to the rotating diagnostic crash log.
pub fn crash_log_path() -> PathBuf {
    logs_dir().join("crash.log")
}

/// Remove rotated or stale `.log` / `.log.*` files older than `max_age_days`
/// inside `logs_dir()`. Safe against missing directories or locked files.
pub fn cleanup_old_logs(max_age_days: u64) {
    let dir = logs_dir();
    if !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let cutoff = Duration::from_secs(max_age_days.saturating_mul(86_400));
    let now = SystemTime::now();

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // Only clean rotated/auxiliary log files; never delete the active `crash.log`
        let is_old_log =
            (name.ends_with(".log") && name != "crash.log") || name.starts_with("crash.log.");
        if !is_old_log {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
            && let Ok(modified) = meta.modified()
            && now.duration_since(modified).unwrap_or_default() > cutoff
        {
            let _ = fs::remove_file(&path);
        }
    }
}
