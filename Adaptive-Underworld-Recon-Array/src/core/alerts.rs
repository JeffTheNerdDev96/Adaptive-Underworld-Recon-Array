// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tactical Alert Engine & Global Push-to-Talk Key Poller (100% Pure Rust):
// - Synthesized multi-tone alert chimes via `cpal` (no external WAV files)
// - Per-key cooldown deduplication respecting `alert_debounce_sec`
// - In-app tactical toast banner queue + optional Windows desktop toast
// - Global Push-to-Talk key state polling (works while EVE Online has focus)

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::{HashMap, VecDeque};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertTone {
    IntelWarning,
    IntelCritical,
    XmppStratOp,
    XmppCta,
}

#[derive(Debug, Clone)]
pub struct ToastBanner {
    pub title: String,
    pub body: String,
    pub is_critical: bool,
    pub created_at: Instant,
}

pub struct AlertManager {
    last_fired: HashMap<String, Instant>,
    pub toasts: VecDeque<ToastBanner>,
}

impl Default for AlertManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AlertManager {
    pub fn new() -> Self {
        Self {
            last_fired: HashMap::new(),
            toasts: VecDeque::with_capacity(8),
        }
    }

    /// Returns `true` if `key` is outside its debounce cooldown window and records the firing time.
    pub fn should_fire(&mut self, key: &str, debounce_sec: u64) -> bool {
        let now = Instant::now();
        let cooldown = Duration::from_secs(debounce_sec.max(1));
        if let Some(&prev) = self.last_fired.get(key) {
            if now.duration_since(prev) < cooldown {
                return false;
            }
        }
        self.last_fired.insert(key.to_string(), now);
        // Bound map size
        if self.last_fired.len() > 256 {
            self.last_fired.retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(300));
        }
        true
    }

    /// Trigger an alert with optional synthesized audio chime, in-app toast banner, and OS notification.
    #[allow(clippy::too_many_arguments)]
    pub fn trigger(
        &mut self,
        dedup_key: &str,
        title: String,
        body: String,
        tone: AlertTone,
        debounce_sec: u64,
        sound_enabled: bool,
        volume_pct: u32,
        desktop_enabled: bool,
    ) -> bool {
        if !self.should_fire(dedup_key, debounce_sec) {
            return false;
        }
        let is_critical = matches!(tone, AlertTone::IntelCritical | AlertTone::XmppCta);
        self.toasts.push_front(ToastBanner {
            title: title.clone(),
            body: body.clone(),
            is_critical,
            created_at: Instant::now(),
        });
        while self.toasts.len() > 4 {
            self.toasts.pop_back();
        }
        if sound_enabled && volume_pct > 0 {
            play_alert_tone(tone, volume_pct);
        }
        if desktop_enabled {
            dispatch_os_notification(&title, &body);
        }
        true
    }

    pub fn prune_expired_toasts(&mut self) {
        let ttl = Duration::from_secs(8);
        self.toasts.retain(|t| t.created_at.elapsed() < ttl);
    }
}

/// Play a short synthesized chime asynchronously using `cpal`.
pub fn play_alert_tone(tone: AlertTone, volume_pct: u32) {
    let gain = (volume_pct.min(100) as f32 / 100.0) * 0.28;
    let notes: &'static [(f32, u32)] = match tone {
        AlertTone::IntelWarning => &[(660.0, 110), (880.0, 130)],
        AlertTone::IntelCritical => &[(988.0, 100), (1318.0, 110), (988.0, 140)],
        AlertTone::XmppStratOp => &[(523.25, 130), (783.99, 160)],
        AlertTone::XmppCta => &[(783.99, 110), (1046.5, 110), (1318.5, 170)],
    };

    thread::spawn(move || {
        let host = cpal::default_host();
        let Some(dev) = host.default_output_device() else {
            return;
        };
        let Ok(cfg) = dev.default_output_config() else {
            return;
        };
        let rate = cfg.sample_rate().0 as f32;
        let channels = cfg.channels() as usize;
        let fmt = cfg.sample_format();
        let stream_cfg: cpal::StreamConfig = cfg.into();

        // Pre-synthesize mono waveform with smooth 8ms fade-in/out envelope
        let mut mono = Vec::new();
        for &(freq, ms) in notes {
            let n = ((rate * ms as f32) / 1000.0) as usize;
            let fade = ((rate * 0.008) as usize).max(1);
            for i in 0..n {
                let env = if i < fade {
                    i as f32 / fade as f32
                } else if i + fade > n {
                    (n - i) as f32 / fade as f32
                } else {
                    1.0
                };
                let t = i as f32 / rate;
                let s = (2.0 * std::f32::consts::PI * freq * t).sin() * gain * env;
                mono.push(s);
            }
            // 20ms silence gap between notes
            mono.resize(mono.len() + ((rate * 0.020) as usize), 0.0);
        }
        let total_ms: u64 = notes.iter().map(|(_, ms)| *ms as u64 + 20).sum::<u64>() + 80;
        let mut cursor = 0usize;

        let stream = match fmt {
            cpal::SampleFormat::F32 => dev.build_output_stream(
                &stream_cfg,
                move |data: &mut [f32], _| {
                    let ch = channels.max(1);
                    for frame in data.chunks_mut(ch) {
                        let s = mono.get(cursor).copied().unwrap_or(0.0);
                        if cursor < mono.len() {
                            cursor += 1;
                        }
                        for slot in frame.iter_mut() {
                            *slot = s;
                        }
                    }
                },
                |_| {},
                None,
            ),
            cpal::SampleFormat::I16 => dev.build_output_stream(
                &stream_cfg,
                move |data: &mut [i16], _| {
                    let ch = channels.max(1);
                    for frame in data.chunks_mut(ch) {
                        let s = mono.get(cursor).copied().unwrap_or(0.0);
                        if cursor < mono.len() {
                            cursor += 1;
                        }
                        let v = (s * 32767.0).clamp(-32768.0, 32767.0) as i16;
                        for slot in frame.iter_mut() {
                            *slot = v;
                        }
                    }
                },
                |_| {},
                None,
            ),
            _ => return,
        };

        if let Ok(st) = stream {
            if st.play().is_ok() {
                thread::sleep(Duration::from_millis(total_ms));
            }
        }
    });
}

/// Dispatch a non-blocking Windows desktop notification without freezing the UI.
#[cfg(target_os = "windows")]
fn dispatch_os_notification(title: &str, body: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let safe_title = title.replace('\'', "''").chars().take(100).collect::<String>();
    let safe_body = body.replace('\'', "''").replace(['\r', '\n'], " ").chars().take(220).collect::<String>();
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; \
         $n = New-Object System.Windows.Forms.NotifyIcon; \
         $n.Icon = [System.Drawing.SystemIcons]::Warning; \
         $n.Visible = $true; \
         $n.ShowBalloonTip(6000, '{}', '{}', [System.Windows.Forms.ToolTipIcon]::Warning); \
         Start-Sleep -Seconds 7; \
         $n.Dispose()",
        safe_title, safe_body
    );

    thread::spawn(move || {
        let _ = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    });
}

#[cfg(not(target_os = "windows"))]
fn dispatch_os_notification(_title: &str, _body: &str) {}

// ============================================================================
// Global Push-to-Talk Key Polling (Windows Win32 GetAsyncKeyState)
// ============================================================================

pub const PTT_KEY_OPTIONS: &[&str] = &[
    "None (UI Button Only)",
    "RightCtrl",
    "LeftAlt",
    "CapsLock",
    "V",
    "F13",
    "Mouse4 (XButton1)",
    "Mouse5 (XButton2)",
];

#[cfg(target_os = "windows")]
mod win_ptt {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }

    pub fn is_vk_pressed(vk: i32) -> bool {
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }
}

/// Poll whether the configured global Push-to-Talk key is currently held down.
pub fn is_global_ptt_key_pressed(key_name: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        let vk = match key_name {
            "RightCtrl" => 0xA3,          // VK_RCONTROL
            "LeftAlt" => 0xA4,            // VK_LMENU
            "CapsLock" => 0x14,           // VK_CAPITAL
            "V" => 0x56,                  // 'V'
            "F13" => 0x7C,                // VK_F13
            "Mouse4 (XButton1)" => 0x05,  // VK_XBUTTON1
            "Mouse5 (XButton2)" => 0x06,  // VK_XBUTTON2
            _ => return false,
        };
        win_ptt::is_vk_pressed(vk)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = key_name;
        false
    }
}
