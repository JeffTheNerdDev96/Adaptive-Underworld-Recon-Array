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

//! Synthesized pure-Rust `cpal` audio chimes, debounced in-app toast banners, OS desktop notifications, clipboard access, and global PTT polling.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Sender, bounded};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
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

/// Parameters for triggering a debounced tactical alert.
pub struct AlertRequest<'a> {
    pub dedup_key: &'a str,
    pub title: String,
    pub body: String,
    pub tone: AlertTone,
    pub debounce_sec: u64,
    pub sound_enabled: bool,
    pub volume_pct: u32,
    pub desktop_enabled: bool,
}

impl AlertManager {
    pub fn new() -> Self {
        Self {
            last_fired: HashMap::new(),
            toasts: VecDeque::with_capacity(8),
        }
    }

    /// Returns `true` if `key` is outside its debounce cooldown window and records the firing time.
    /// When `debounce_sec == 0`, debouncing is disabled and alerts always fire immediately.
    pub fn should_fire(&mut self, key: &str, debounce_sec: u64) -> bool {
        const MAX_COOLDOWN_ENTRIES: usize = 512;
        if debounce_sec == 0 {
            return true;
        }
        let now = Instant::now();
        let cooldown = Duration::from_secs(debounce_sec);
        if let Some(prev) = self.last_fired.get_mut(key) {
            if now.duration_since(*prev) < cooldown {
                return false;
            }
            *prev = now;
            return true;
        }
        if self.last_fired.len() >= MAX_COOLDOWN_ENTRIES {
            self.last_fired
                .retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(300));
            if self.last_fired.len() >= MAX_COOLDOWN_ENTRIES {
                // Evict oldest half when all entries are within 300s
                let mut entries: Vec<(String, Instant)> = self.last_fired.drain().collect();
                entries.sort_by_key(|(_, ts)| *ts);
                let keep_from = entries.len() / 2;
                for (k, ts) in entries.into_iter().skip(keep_from) {
                    self.last_fired.insert(k, ts);
                }
            }
            if self.last_fired.capacity() > MAX_COOLDOWN_ENTRIES * 2 {
                self.last_fired.shrink_to(MAX_COOLDOWN_ENTRIES);
            }
        }
        self.last_fired.insert(key.to_string(), now);
        true
    }

    /// Trigger an alert with optional synthesized audio chime, in-app toast banner, and OS notification.
    pub fn trigger(&mut self, req: AlertRequest<'_>) -> bool {
        if !self.should_fire(req.dedup_key, req.debounce_sec) {
            return false;
        }
        if req.sound_enabled && req.volume_pct > 0 {
            play_alert_tone(req.tone, req.volume_pct);
        }
        if req.desktop_enabled {
            dispatch_os_notification(&req.title, &req.body);
        }
        let is_critical = matches!(req.tone, AlertTone::IntelCritical | AlertTone::XmppCta);
        self.toasts.push_front(ToastBanner {
            title: req.title,
            body: req.body,
            is_critical,
            created_at: Instant::now(),
        });
        while self.toasts.len() > 4 {
            self.toasts.pop_back();
        }
        true
    }

    pub fn prune_expired_toasts(&mut self) {
        let ttl = Duration::from_secs(8);
        self.toasts.retain(|t| t.created_at.elapsed() < ttl);
    }
}

/// Encode `text` into a fixed-size NUL-terminated UTF-16 buffer without splitting surrogate pairs.
pub fn encode_wide_fixed<const N: usize>(text: &str) -> [u16; N] {
    let mut buf = [0u16; N];
    let max_units = N.saturating_sub(1);
    let mut used = 0usize;
    let mut tmp = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut tmp);
        if used + encoded.len() > max_units {
            break;
        }
        for &u in &*encoded {
            buf[used] = u;
            used += 1;
        }
    }
    buf
}

enum AlertWorkerCmd {
    PlayTone { tone: AlertTone, volume_pct: u32 },
    Notify { title: String, body: String },
    Shutdown,
}

struct AlertWorkerHandle {
    tx: Sender<AlertWorkerCmd>,
    stop_flag: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
    join: Option<thread::JoinHandle<()>>,
}

static ALERT_WORKER: Mutex<Option<AlertWorkerHandle>> = Mutex::new(None);

fn send_worker_cmd(cmd: AlertWorkerCmd) {
    let mut guard = ALERT_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let need_spawn = match guard.as_ref() {
        Some(h) => h.stop_flag.load(Ordering::Acquire),
        None => true,
    };
    if need_spawn {
        let (tx, rx) = bounded::<AlertWorkerCmd>(16);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let stop_clone = Arc::clone(&stop_flag);
        let done_clone = Arc::clone(&done);
        if let Ok(handle) = thread::Builder::new()
            .name("aura-alert-worker".to_string())
            .spawn(move || run_alert_worker(rx, stop_clone, done_clone))
        {
            *guard = Some(AlertWorkerHandle {
                tx,
                stop_flag,
                done,
                join: Some(handle),
            });
        } else {
            return;
        }
    }
    if let Some(ref handle) = *guard {
        let _ = handle.tx.try_send(cmd);
    }
}

/// Immediately shut down the background alert worker, delete any active OS tray notification,
/// and wait up to 150 ms for clean termination.
pub fn shutdown() {
    let maybe_handle = {
        let mut guard = ALERT_WORKER.lock().unwrap_or_else(|e| e.into_inner());
        guard.take()
    };
    let Some(mut handle) = maybe_handle else {
        return;
    };
    handle.stop_flag.store(true, Ordering::Release);
    let _ = handle.tx.try_send(AlertWorkerCmd::Shutdown);

    let (lock, cvar) = &*handle.done;
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let (guard, _) = cvar
        .wait_timeout_while(guard, Duration::from_millis(150), |finished| !*finished)
        .unwrap_or_else(|e| e.into_inner());
    let finished = *guard;
    drop(guard);

    if finished && let Some(jh) = handle.join.take() {
        let _ = jh.join();
    }
}

struct WorkerDoneGuard(Arc<(Mutex<bool>, Condvar)>);
impl Drop for WorkerDoneGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = true;
        cvar.notify_all();
    }
}

fn run_alert_worker(
    rx: crossbeam_channel::Receiver<AlertWorkerCmd>,
    stop_flag: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
) {
    let _done_guard = WorkerDoneGuard(done);
    #[cfg(target_os = "windows")]
    let mut win_tray = win_notify::WinTrayState::new();

    loop {
        if stop_flag.load(Ordering::Acquire) {
            break;
        }
        #[cfg(target_os = "windows")]
        let timeout = win_tray.next_timeout();
        #[cfg(not(target_os = "windows"))]
        let timeout: Option<Duration> = None;

        let cmd = match timeout {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(c) => c,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    #[cfg(target_os = "windows")]
                    win_tray.expire_if_due();
                    continue;
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            },
        };

        match cmd {
            AlertWorkerCmd::PlayTone { tone, volume_pct } => {
                play_tone_sync(tone, volume_pct, &stop_flag);
            }
            AlertWorkerCmd::Notify { title, body } => {
                #[cfg(target_os = "windows")]
                win_tray.show(&title, &body);
                #[cfg(not(target_os = "windows"))]
                show_non_windows_notification(&title, &body);
            }
            AlertWorkerCmd::Shutdown => break,
        }

        #[cfg(target_os = "windows")]
        win_tray.expire_if_due();
    }

    #[cfg(target_os = "windows")]
    win_tray.cleanup();
}

fn play_tone_sync(tone: AlertTone, volume_pct: u32, stop_flag: &AtomicBool) {
    if stop_flag.load(Ordering::Acquire) {
        return;
    }
    let gain = (volume_pct.min(100) as f32 / 100.0) * 0.28;
    let notes: &'static [(f32, u32)] = match tone {
        AlertTone::IntelWarning => &[(660.0, 110), (880.0, 130)],
        AlertTone::IntelCritical => &[(988.0, 100), (1318.0, 110), (988.0, 140)],
        AlertTone::XmppStratOp => &[(523.25, 130), (783.99, 160)],
        AlertTone::XmppCta => &[(783.99, 110), (1046.5, 110), (1318.5, 170)],
    };

    let host = cpal::default_host();
    let Some(dev) = host.default_output_device() else {
        return;
    };
    let Ok(cfg) = dev.default_output_config() else {
        return;
    };
    let rate = cfg.sample_rate().0 as f32;
    let channels = (cfg.channels() as usize).max(1);
    let fmt = cfg.sample_format();
    let stream_cfg: cpal::StreamConfig = cfg.into();

    let total_samples: usize = notes
        .iter()
        .map(|(_, ms)| ((rate * *ms as f32) / 1000.0) as usize + ((rate * 0.020) as usize))
        .sum();
    let mut mono = Vec::with_capacity(total_samples);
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
        mono.resize(mono.len() + ((rate * 0.020) as usize), 0.0);
    }

    let total_ms: u64 = notes.iter().map(|(_, ms)| *ms as u64 + 20).sum::<u64>() + 80;
    let mut cursor = 0usize;

    let stream = match fmt {
        cpal::SampleFormat::F32 => dev.build_output_stream(
            &stream_cfg,
            move |data: &mut [f32], _| {
                for frame in data.chunks_mut(channels) {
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
                for frame in data.chunks_mut(channels) {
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
        cpal::SampleFormat::U16 => dev.build_output_stream(
            &stream_cfg,
            move |data: &mut [u16], _| {
                for frame in data.chunks_mut(channels) {
                    let s = mono.get(cursor).copied().unwrap_or(0.0);
                    if cursor < mono.len() {
                        cursor += 1;
                    }
                    let v = ((s * 32767.0).clamp(-32768.0, 32767.0) as i32 + 32768) as u16;
                    for slot in frame.iter_mut() {
                        *slot = v;
                    }
                }
            },
            |_| {},
            None,
        ),
        cpal::SampleFormat::I32 => dev.build_output_stream(
            &stream_cfg,
            move |data: &mut [i32], _| {
                for frame in data.chunks_mut(channels) {
                    let s = mono.get(cursor).copied().unwrap_or(0.0);
                    if cursor < mono.len() {
                        cursor += 1;
                    }
                    let v = (s as f64 * 2_147_483_647.0).clamp(-2_147_483_648.0, 2_147_483_647.0)
                        as i32;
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

    if let Ok(st) = stream
        && st.play().is_ok()
    {
        let deadline = Instant::now() + Duration::from_millis(total_ms);
        while !stop_flag.load(Ordering::Acquire) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            thread::sleep((deadline - now).min(Duration::from_millis(15)));
        }
    }
}

/// Play a short synthesized chime asynchronously using `cpal`.
pub fn play_alert_tone(tone: AlertTone, volume_pct: u32) {
    send_worker_cmd(AlertWorkerCmd::PlayTone { tone, volume_pct });
}

#[cfg(target_os = "windows")]
mod win_notify {
    use super::encode_wide_fixed;
    use std::time::{Duration, Instant};

    const HWND_MESSAGE: isize = -3;
    const NIM_ADD: u32 = 0x0000_0000;
    const NIM_MODIFY: u32 = 0x0000_0001;
    const NIM_DELETE: u32 = 0x0000_0002;
    const NIF_ICON: u32 = 0x0000_0002;
    const NIF_TIP: u32 = 0x0000_0004;
    const NIF_INFO: u32 = 0x0000_0010;
    const NIIF_WARNING: u32 = 0x0000_0002;
    const IDI_WARNING: *const u16 = 32515 as *const u16;
    const TRAY_ICON_ID: u32 = 1;

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        h_wnd: isize,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: isize,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_timeout_or_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        h_balloon_icon: isize,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: isize,
            menu: isize,
            instance: isize,
            param: *mut core::ffi::c_void,
        ) -> isize;
        fn DestroyWindow(h_wnd: isize) -> i32;
        fn LoadIconW(instance: isize, icon_name: *const u16) -> isize;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
    }

    pub(super) struct WinTrayState {
        hwnd: isize,
        hicon: isize,
        icon_added: bool,
        expires_at: Option<Instant>,
    }

    impl WinTrayState {
        pub(super) fn new() -> Self {
            Self {
                hwnd: 0,
                hicon: 0,
                icon_added: false,
                expires_at: None,
            }
        }

        pub(super) fn next_timeout(&self) -> Option<Duration> {
            self.expires_at
                .map(|exp| exp.saturating_duration_since(Instant::now()))
        }

        fn ensure_window(&mut self) -> bool {
            if self.hwnd != 0 {
                return true;
            }
            let class_static: [u16; 7] = [
                b'S' as u16,
                b'T' as u16,
                b'A' as u16,
                b'T' as u16,
                b'I' as u16,
                b'C' as u16,
                0,
            ];
            let win_name: [u16; 5] = [b'A' as u16, b'U' as u16, b'R' as u16, b'A' as u16, 0];
            // SAFETY: `class_static` and `win_name` are NUL-terminated UTF-16 buffers valid for the
            // duration of `CreateWindowExW`, and `LoadIconW(0, IDI_WARNING)` loads a system icon.
            unsafe {
                let hwnd = CreateWindowExW(
                    0,
                    class_static.as_ptr(),
                    win_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    0,
                    0,
                    core::ptr::null_mut(),
                );
                if hwnd == 0 {
                    return false;
                }
                self.hwnd = hwnd;
                self.hicon = LoadIconW(0, IDI_WARNING);
            }
            true
        }

        pub(super) fn show(&mut self, title: &str, body: &str) {
            if !self.ensure_window() {
                return;
            }
            let nid = NotifyIconDataW {
                cb_size: core::mem::size_of::<NotifyIconDataW>() as u32,
                h_wnd: self.hwnd,
                u_id: TRAY_ICON_ID,
                u_flags: NIF_ICON | NIF_TIP | NIF_INFO,
                u_callback_message: 0,
                h_icon: self.hicon,
                sz_tip: encode_wide_fixed::<128>("A.U.R.A. Tactical Alert"),
                dw_state: 0,
                dw_state_mask: 0,
                sz_info: encode_wide_fixed::<256>(body),
                u_timeout_or_version: 6000,
                sz_info_title: encode_wide_fixed::<64>(title),
                dw_info_flags: NIIF_WARNING,
                guid_item: [0u8; 16],
                h_balloon_icon: 0,
            };
            let msg = if self.icon_added { NIM_MODIFY } else { NIM_ADD };
            // SAFETY: `nid` is a stack-allocated, fully initialized `NotifyIconDataW` whose
            // `cb_size` matches its layout and whose `h_wnd` is a valid message-only window.
            let ok = unsafe { Shell_NotifyIconW(msg, &nid) };
            if ok != 0 {
                self.icon_added = true;
                self.expires_at = Some(Instant::now() + Duration::from_secs(6));
            }
        }

        pub(super) fn expire_if_due(&mut self) {
            if let Some(exp) = self.expires_at
                && Instant::now() >= exp
            {
                self.remove_icon();
            }
        }

        fn remove_icon(&mut self) {
            if self.icon_added && self.hwnd != 0 {
                let mut nid: NotifyIconDataW = NotifyIconDataW {
                    cb_size: core::mem::size_of::<NotifyIconDataW>() as u32,
                    h_wnd: self.hwnd,
                    u_id: TRAY_ICON_ID,
                    u_flags: 0,
                    u_callback_message: 0,
                    h_icon: 0,
                    sz_tip: [0u16; 128],
                    dw_state: 0,
                    dw_state_mask: 0,
                    sz_info: [0u16; 256],
                    u_timeout_or_version: 0,
                    sz_info_title: [0u16; 64],
                    dw_info_flags: 0,
                    guid_item: [0u8; 16],
                    h_balloon_icon: 0,
                };
                nid.cb_size = core::mem::size_of::<NotifyIconDataW>() as u32;
                // SAFETY: `nid` identifies the active `(h_wnd, u_id)` tray icon to delete.
                unsafe {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                }
            }
            self.icon_added = false;
            self.expires_at = None;
        }

        pub(super) fn cleanup(&mut self) {
            self.remove_icon();
            if self.hwnd != 0 {
                // SAFETY: `self.hwnd` was created by `CreateWindowExW` and has not been destroyed.
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
                self.hwnd = 0;
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn show_non_windows_notification(title: &str, body: &str) {
    let sanitize = |s: &str| {
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace(['\r', '\n'], " ")
    };
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        sanitize(body),
        sanitize(title)
    );
    let _ = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .status();
}

#[cfg(target_os = "linux")]
fn show_non_windows_notification(title: &str, body: &str) {
    let _ = std::process::Command::new("notify-send")
        .args(["--app-name=A.U.R.A.", "--", title, body])
        .status();
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn show_non_windows_notification(_title: &str, _body: &str) {}

/// Dispatch a non-blocking desktop notification via the shared background alert worker.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn dispatch_os_notification(title: &str, body: &str) {
    let title_owned = title.replace(['\r', '\n'], " ");
    let body_owned = body.replace(['\r', '\n'], " ");
    send_worker_cmd(AlertWorkerCmd::Notify {
        title: title_owned,
        body: body_owned,
    });
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn dispatch_os_notification(_title: &str, _body: &str) {}

// ============================================================================
// Pure-Rust System Clipboard Reader (Windows Win32 CF_UNICODETEXT)
// ============================================================================

/// Read UTF-8 text from the OS clipboard using 100% pure-Rust Win32 FFI.
/// Returns `None` if the clipboard is empty, locked, non-text, or on non-Windows.
pub fn read_system_clipboard_text() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        const CF_UNICODETEXT: u32 = 13;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn OpenClipboard(h_wnd_new_owner: isize) -> i32;
            fn CloseClipboard() -> i32;
            fn GetClipboardData(u_format: u32) -> isize;
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalLock(h_mem: isize) -> *const u16;
            fn GlobalUnlock(h_mem: isize) -> i32;
            fn GlobalSize(h_mem: isize) -> usize;
        }

        struct ClipboardGuard;
        impl Drop for ClipboardGuard {
            fn drop(&mut self) {
                // SAFETY: `ClipboardGuard` is constructed only after `OpenClipboard(0)` succeeds.
                unsafe {
                    let _ = CloseClipboard();
                }
            }
        }

        struct GlobalLockGuard {
            handle: isize,
        }
        impl Drop for GlobalLockGuard {
            fn drop(&mut self) {
                // SAFETY: `GlobalLockGuard` is constructed only after `GlobalLock` returns non-null.
                unsafe {
                    let _ = GlobalUnlock(self.handle);
                }
            }
        }

        // SAFETY: `OpenClipboard(0)` is paired with `ClipboardGuard::drop` -> `CloseClipboard()`.
        if unsafe { OpenClipboard(0) } == 0 {
            return None;
        }
        let _clipboard_guard = ClipboardGuard;

        // SAFETY: Clipboard is open; `GetClipboardData` returns 0 or a valid `HGLOBAL`.
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
        if handle == 0 {
            return None;
        }
        // SAFETY: `handle` is non-zero; `GlobalSize` returns its allocated byte count (or 0).
        let byte_size = unsafe { GlobalSize(handle) };
        let max_u16 = (byte_size / 2).min(4_000_000);
        if max_u16 == 0 {
            return None;
        }
        // SAFETY: `handle` is valid; `GlobalLock` is paired with `GlobalLockGuard::drop`.
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            return None;
        }
        let _lock_guard = GlobalLockGuard { handle };

        let mut len = 0usize;
        // SAFETY: `ptr` points to a locked global buffer of at least `byte_size` bytes (`>= max_u16` UTF-16 units).
        while len < max_u16 && unsafe { *ptr.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: `ptr` is non-null, `u16`-aligned, and `len <= max_u16` is strictly within bounds.
        let slice = unsafe { core::slice::from_raw_parts(ptr, len) };
        Some(String::from_utf16_lossy(slice))
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("pbpaste").output().ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        if text.is_empty() { None } else { Some(text) }
    }
    #[cfg(target_os = "linux")]
    {
        let candidates: &[(&str, &[&str])] = &[
            ("wl-paste", &["--no-newline"]),
            ("xclip", &["-selection", "clipboard", "-o"]),
            ("xsel", &["--clipboard", "--output"]),
        ];
        for (cmd, args) in candidates {
            if let Ok(out) = std::process::Command::new(cmd).args(*args).output() {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout).into_owned();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
        }
        None
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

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
        // SAFETY: `GetAsyncKeyState` is a stateless Win32 query taking a virtual-key code `i32`.
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }
}

#[cfg(target_os = "macos")]
mod macos_ptt {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
        fn CGEventSourceButtonState(state_id: i32, button: u32) -> bool;
    }

    const K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION: i32 = 0;

    pub fn is_key_pressed(key_name: &str) -> bool {
        // SAFETY: `CGEventSourceKeyState` and `CGEventSourceButtonState` are read-only
        // CoreGraphics queries taking integer key/button codes.
        unsafe {
            match key_name {
                "RightCtrl" => {
                    CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, 0x3E)
                }
                "LeftAlt" => CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, 0x3A),
                "CapsLock" => CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, 0x39),
                "V" => CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, 0x09),
                "F13" => CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, 0x69),
                "Mouse4 (XButton1)" => {
                    CGEventSourceButtonState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, 3)
                }
                "Mouse5 (XButton2)" => {
                    CGEventSourceButtonState(K_CG_EVENT_SOURCE_STATE_COMBINED_SESSION, 4)
                }
                _ => false,
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_ptt {
    use core::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
    use std::sync::{Mutex, OnceLock};

    const RTLD_LAZY: c_int = 1;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type XKeysymToKeycodeFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> u8;
    type XQueryKeymapFn = unsafe extern "C" fn(*mut c_void, *mut u8) -> c_int;
    type XDefaultRootWindowFn = unsafe extern "C" fn(*mut c_void) -> c_ulong;
    type XQueryPointerFn = unsafe extern "C" fn(
        *mut c_void,
        c_ulong,
        *mut c_ulong,
        *mut c_ulong,
        *mut c_int,
        *mut c_int,
        *mut c_int,
        *mut c_int,
        *mut c_uint,
    ) -> c_int;

    #[derive(Clone, Copy)]
    struct X11Syms {
        open_display: XOpenDisplayFn,
        keysym_to_keycode: XKeysymToKeycodeFn,
        query_keymap: XQueryKeymapFn,
        default_root_window: Option<XDefaultRootWindowFn>,
        query_pointer: Option<XQueryPointerFn>,
    }

    struct X11Api {
        display: *mut c_void,
        syms: X11Syms,
        cached_keycodes: [Option<u8>; 5],
    }

    // SAFETY: Access to `X11Api` is serialized behind a `Mutex`.
    unsafe impl Send for X11Api {}

    fn x11_syms() -> Option<&'static X11Syms> {
        static SYMS: OnceLock<Option<X11Syms>> = OnceLock::new();
        SYMS.get_or_init(|| {
            // SAFETY: `dlopen`/`dlsym` are called with static NUL-terminated C strings, and every
            // returned pointer is null-checked before `transmute` to its exact X11 C signature.
            unsafe {
                let handle = dlopen(c"libX11.so.6".as_ptr(), RTLD_LAZY);
                if handle.is_null() {
                    return None;
                }
                let open_sym = dlsym(handle, c"XOpenDisplay".as_ptr());
                let k2k_sym = dlsym(handle, c"XKeysymToKeycode".as_ptr());
                let qkm_sym = dlsym(handle, c"XQueryKeymap".as_ptr());
                if open_sym.is_null() || k2k_sym.is_null() || qkm_sym.is_null() {
                    return None;
                }
                let root_sym = dlsym(handle, c"XDefaultRootWindow".as_ptr());
                let ptr_sym = dlsym(handle, c"XQueryPointer".as_ptr());
                Some(X11Syms {
                    open_display: core::mem::transmute(open_sym),
                    keysym_to_keycode: core::mem::transmute(k2k_sym),
                    query_keymap: core::mem::transmute(qkm_sym),
                    default_root_window: if root_sym.is_null() {
                        None
                    } else {
                        Some(core::mem::transmute(root_sym))
                    },
                    query_pointer: if ptr_sym.is_null() {
                        None
                    } else {
                        Some(core::mem::transmute(ptr_sym))
                    },
                })
            }
        })
        .as_ref()
    }

    static API_STATE: Mutex<Option<X11Api>> = Mutex::new(None);

    pub fn is_key_pressed(key_name: &str) -> bool {
        let key_slot: Option<(usize, c_ulong)> = match key_name {
            "RightCtrl" => Some((0, 0xFFE4)), // XK_Control_R
            "LeftAlt" => Some((1, 0xFFE9)),   // XK_Alt_L
            "CapsLock" => Some((2, 0xFFE5)),  // XK_Caps_Lock
            "V" => Some((3, 0x0076)),         // XK_v
            "F13" => Some((4, 0xFFCA)),       // XK_F13
            _ => None,
        };
        let mouse_mask: Option<c_uint> = match key_name {
            "Mouse4 (XButton1)" => Some(1 << 11), // Button4Mask
            "Mouse5 (XButton2)" => Some(1 << 12), // Button5Mask
            _ => None,
        };
        if key_slot.is_none() && mouse_mask.is_none() {
            return false;
        }

        let Ok(mut guard) = API_STATE.lock() else {
            return false;
        };
        if guard.is_none() {
            let Some(&syms) = x11_syms() else {
                return false;
            };
            // SAFETY: `syms.open_display` is a validated X11 function pointer and null is checked.
            let display = unsafe { (syms.open_display)(core::ptr::null()) };
            if display.is_null() {
                return false;
            }
            *guard = Some(X11Api {
                display,
                syms,
                cached_keycodes: [None; 5],
            });
        }
        let Some(ref mut api) = *guard else {
            return false;
        };

        if let Some(mask_bit) = mouse_mask {
            let (Some(get_root), Some(query_ptr)) =
                (api.syms.default_root_window, api.syms.query_pointer)
            else {
                return false;
            };
            // SAFETY: `api.display` is a valid X11 `Display*` serialized by `API_STATE` mutex,
            // and all out-pointers point to valid initialized stack variables.
            unsafe {
                let root = get_root(api.display);
                let mut root_ret: c_ulong = 0;
                let mut child_ret: c_ulong = 0;
                let mut rx: c_int = 0;
                let mut ry: c_int = 0;
                let mut wx: c_int = 0;
                let mut wy: c_int = 0;
                let mut mask: c_uint = 0;
                let ok = query_ptr(
                    api.display,
                    root,
                    &mut root_ret,
                    &mut child_ret,
                    &mut rx,
                    &mut ry,
                    &mut wx,
                    &mut wy,
                    &mut mask,
                );
                return ok != 0 && (mask & mask_bit) != 0;
            }
        }

        let Some((slot, keysym)) = key_slot else {
            return false;
        };
        let kc = match api.cached_keycodes[slot] {
            Some(cached) => cached,
            None => {
                // SAFETY: `api.display` is a valid X11 `Display*` serialized by the `Mutex`.
                let fetched = unsafe { (api.syms.keysym_to_keycode)(api.display, keysym) };
                if fetched != 0 {
                    api.cached_keycodes[slot] = Some(fetched);
                }
                fetched
            }
        };
        if kc == 0 {
            return false;
        }
        // SAFETY: `api.display` is a valid X11 `Display*` serialized by the `Mutex` guard,
        // and `keymap` is a 32-byte stack buffer matching `XQueryKeymap`'s `[c_char; 32]` contract.
        unsafe {
            let mut keymap = [0u8; 32];
            (api.syms.query_keymap)(api.display, keymap.as_mut_ptr());
            let byte_idx = (kc as usize) / 8;
            let bit_mask = 1u8 << ((kc as usize) % 8);
            byte_idx < 32 && (keymap[byte_idx] & bit_mask) != 0
        }
    }
}

/// Poll whether the configured global Push-to-Talk key is currently held down.
pub fn is_global_ptt_key_pressed(key_name: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        let vk = match key_name {
            "RightCtrl" => 0xA3,         // VK_RCONTROL
            "LeftAlt" => 0xA4,           // VK_LMENU
            "CapsLock" => 0x14,          // VK_CAPITAL
            "V" => 0x56,                 // 'V'
            "F13" => 0x7C,               // VK_F13
            "Mouse4 (XButton1)" => 0x05, // VK_XBUTTON1
            "Mouse5 (XButton2)" => 0x06, // VK_XBUTTON2
            _ => return false,
        };
        win_ptt::is_vk_pressed(vk)
    }
    #[cfg(target_os = "macos")]
    {
        macos_ptt::is_key_pressed(key_name)
    }
    #[cfg(target_os = "linux")]
    {
        linux_ptt::is_key_pressed(key_name)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = key_name;
        false
    }
}
