// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Custom Pure-Rust Diagnostic Error Registry & Rotating Crash Logger:
// - Standardized `AURA-ERR-xxxx` codes matching the A.U.R.A. diagnostic registry.
// - Thread-safe writer appending to `<logs_dir>/crash.log` with automatic
//   5 MiB rotation (`crash.log` -> `crash.log.1`).
// - Automatic OPSEC redaction of JIDs (`user@domain`), passwords, and tokens
//   before any diagnostic entry is written to disk.
// - Global `std::panic::set_hook` capturing unhandled panics + backtraces.

//! Standardized `AURA-ERR-xxxx` diagnostic taxonomy, rotating `crash.log` writer with OPSEC redaction, and global panic hook.

use crate::core::paths;
use chrono::Utc;
use regex::Regex;
use std::backtrace::Backtrace;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock, TryLockError};

/// Maximum crash log size before rotating to `crash.log.1` (5 MiB).
pub const MAX_CRASH_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Standardized A.U.R.A. diagnostic error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuraErrorCode {
    /// Failed to load or parse `aura_config.json`.
    ConfigLoadFailed,
    /// Failed to persist `aura_config.json`.
    ConfigSaveFailed,
    /// Configured EVE logs directory does not exist or cannot be read.
    LogDirInaccessible,
    /// A log file failed symlink or root-directory containment checks.
    LogPathBlocked,
    /// Embedded SDE dataset failed integrity or deserialization checks.
    SdeIntegrityError,
    /// Dogma fitting evaluation encountered an unexpected error.
    DogmaEvalError,
    /// XMPP TLS negotiation or certificate validation failed.
    XmppTlsError,
    /// XMPP SASL authentication was rejected by the server.
    XmppAuthFailed,
    /// XMPP XML framing, XXE guard, or protocol violation detected.
    XmppProtocolError,
    /// Mumble TLS connection or certificate check failed.
    VoipTlsError,
    /// Mumble server rejected authentication (`MSG_REJECT`).
    VoipAuthRejected,
    /// Audio capture or playback device initialization/stream failed.
    VoipAudioDeviceError,
    /// Unhandled Rust thread panic captured by the global panic hook.
    UnhandledPanic,
}

impl AuraErrorCode {
    /// Canonical `AURA-ERR-xxxx` identifier.
    pub fn code(&self) -> &'static str {
        match self {
            Self::ConfigLoadFailed => "AURA-ERR-1001",
            Self::ConfigSaveFailed => "AURA-ERR-1002",
            Self::LogDirInaccessible => "AURA-ERR-2001",
            Self::LogPathBlocked => "AURA-ERR-2002",
            Self::SdeIntegrityError => "AURA-ERR-3001",
            Self::DogmaEvalError => "AURA-ERR-3002",
            Self::XmppTlsError => "AURA-ERR-4001",
            Self::XmppAuthFailed => "AURA-ERR-4002",
            Self::XmppProtocolError => "AURA-ERR-4003",
            Self::VoipTlsError => "AURA-ERR-4101",
            Self::VoipAuthRejected => "AURA-ERR-4102",
            Self::VoipAudioDeviceError => "AURA-ERR-4103",
            Self::UnhandledPanic => "AURA-ERR-5001",
        }
    }

    /// Short human-readable summary for diagnostic logs and UI banners.
    pub fn title(&self) -> &'static str {
        match self {
            Self::ConfigLoadFailed => "Configuration Load Failed",
            Self::ConfigSaveFailed => "Configuration Save Failed",
            Self::LogDirInaccessible => "EVE Logs Directory Inaccessible",
            Self::LogPathBlocked => "Blocked Unsafe Log Path",
            Self::SdeIntegrityError => "Embedded SDE Integrity Error",
            Self::DogmaEvalError => "Dogma Engine Evaluation Error",
            Self::XmppTlsError => "XMPP TLS Connection Error",
            Self::XmppAuthFailed => "XMPP Authentication Rejected",
            Self::XmppProtocolError => "XMPP Protocol / Framing Error",
            Self::VoipTlsError => "Mumble TLS Connection Error",
            Self::VoipAuthRejected => "Mumble Authentication Rejected",
            Self::VoipAudioDeviceError => "VOIP Audio Device Error",
            Self::UnhandledPanic => "Unhandled Application Panic",
        }
    }
}

fn log_mutex() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Redact sensitive operational security tokens (JIDs, emails, password/token fields,
/// quoted secrets, and Bearer tokens) before writing any diagnostic string to disk.
pub fn redact_sensitive(input: &str) -> String {
    static RE_JID: OnceLock<Regex> = OnceLock::new();
    static RE_SECRET: OnceLock<Regex> = OnceLock::new();
    static RE_BEARER: OnceLock<Regex> = OnceLock::new();

    let re_jid = RE_JID.get_or_init(|| {
        Regex::new(r"(?i)\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}(?:/[^\s,;'\x22<>]+)?")
            .expect("valid static regex")
    });
    let re_secret = RE_SECRET.get_or_init(|| {
        Regex::new(
            r#"(?i)\b(password|passwd|pwd|token|secret)\s*[:=]\s*(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s,;]+)"#,
        )
        .expect("valid static regex")
    });
    let re_bearer = RE_BEARER.get_or_init(|| {
        Regex::new(r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]+").expect("valid static regex")
    });

    let step1 = re_jid.replace_all(input, "[REDACTED-JID]");
    let step2 = re_bearer.replace_all(&step1, "Bearer [REDACTED]");
    re_secret.replace_all(&step2, "$1=[REDACTED]").into_owned()
}

/// Write a redacted diagnostic entry to `<logs_dir>/crash.log`, rotating at 5 MiB.
pub fn log_diagnostic_error(code: AuraErrorCode, context: &str, detail: &str) {
    let path = paths::crash_log_path();
    let _ = write_diagnostic_entry_inner(&path, MAX_CRASH_LOG_BYTES, code, context, detail, false);
}

/// Internal testable writer allowing callers/tests to target a custom log path and rotation cap.
pub fn write_diagnostic_entry(
    log_path: &Path,
    max_bytes: u64,
    code: AuraErrorCode,
    context: &str,
    detail: &str,
) -> std::io::Result<()> {
    write_diagnostic_entry_inner(log_path, max_bytes, code, context, detail, false)
}

fn write_diagnostic_entry_inner(
    log_path: &Path,
    max_bytes: u64,
    code: AuraErrorCode,
    context: &str,
    detail: &str,
    nonblocking: bool,
) -> std::io::Result<()> {
    let guard = if nonblocking {
        match log_mutex().try_lock() {
            Ok(g) => Some(g),
            Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    } else {
        Some(log_mutex().lock().unwrap_or_else(|e| e.into_inner()))
    };

    if let Some(parent) = log_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }

    // Rotate if active log meets or exceeds max_bytes (only while mutex is held)
    if guard.is_some()
        && let Ok(meta) = fs::metadata(log_path)
        && meta.len() >= max_bytes
    {
        let mut rotated_os = log_path.as_os_str().to_os_string();
        rotated_os.push(".1");
        let rotated = PathBuf::from(rotated_os);
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(log_path, &rotated);
    }

    let safe_ctx = redact_sensitive(context);
    let safe_detail = redact_sensitive(detail);
    let ts = Utc::now().format("%Y-%m-%d %H:%M:%S UTC");
    let line = format!(
        "[{}] [{}] ({}) [{}] {}\n",
        ts,
        code.code(),
        code.title(),
        safe_ctx,
        safe_detail
    );

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)?;
    file.write_all(line.as_bytes())
}

/// Install a global panic hook that records panics and backtraces to `crash.log`.
/// Guarded with `std::sync::Once` so repeated calls never nest hooks.
pub fn install_panic_hook() {
    static PANIC_HOOK_ONCE: Once = Once::new();
    PANIC_HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let location = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "unknown".to_string());
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            };
            let bt = Backtrace::capture();
            let path = paths::crash_log_path();
            let _ = write_diagnostic_entry_inner(
                &path,
                MAX_CRASH_LOG_BYTES,
                AuraErrorCode::UnhandledPanic,
                &location,
                &format!("{}\nBacktrace:\n{}", payload, bt),
                true,
            );
            prev(info);
        }));
    });
}
