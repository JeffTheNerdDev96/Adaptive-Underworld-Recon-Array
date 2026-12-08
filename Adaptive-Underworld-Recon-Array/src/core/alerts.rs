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
        let now = Instant::now();
        if debounce_sec > 0 {
            let cooldown = Duration::from_secs(debounce_sec);
            if let Some(&prev) = self.last_fired.get(key)
                && now.duration_since(prev) < cooldown
            {
                return false;
            }
        }
        self.last_fired.insert(key.to_string(), now);
        // Bound map size
        if self.last_fired.len() > 256 {
            self.last_fired
                .retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(300));
        }
        true
    }

    /// Trigger an alert with optional synthesized audio chime, in-app toast banner, and OS notification.
    pub fn trigger(&mut self, req: AlertRequest<'_>) -> bool {
        if !self.should_fire(req.dedup_key, req.debounce_sec) {
            return false;
        }
        let is_critical = matches!(req.tone, AlertTone::IntelCritical | AlertTone::XmppCta);
        self.toasts.push_front(ToastBanner {
            title: req.title.clone(),
            body: req.body.clone(),
            is_critical,
            created_at: Instant::now(),
        });
        while self.toasts.len() > 4 {
            self.toasts.pop_back();
        }
        if req.sound_enabled && req.volume_pct > 0 {
            play_alert_tone(req.tone, req.volume_pct);
        }
        if req.desktop_enabled {
            dispatch_os_notification(&req.title, &req.body);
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

        if let Ok(st) = stream
            && st.play().is_ok()
        {
            thread::sleep(Duration::from_millis(total_ms));
        }
    });
}

/// Dispatch a non-blocking Windows desktop balloon notification using 100% pure-Rust
/// Win32 FFI (`Shell_NotifyIconW` in `shell32.dll` + message-only window in `user32.dll`).
/// Zero PowerShell, zero external subprocesses, zero extra crates.
#[cfg(target_os = "windows")]
fn dispatch_os_notification(title: &str, body: &str) {
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ICON_ID: AtomicU32 = AtomicU32::new(1);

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

    fn encode_wide_fixed<const N: usize>(text: &str) -> [u16; N] {
        let mut buf = [0u16; N];
        for (i, u) in text.encode_utf16().take(N.saturating_sub(1)).enumerate() {
            buf[i] = u;
        }
        buf
    }

    let title_owned = title.replace(['\r', '\n'], " ");
    let body_owned = body.replace(['\r', '\n'], " ");
    let icon_id = NEXT_ICON_ID.fetch_add(1, Ordering::Relaxed);

    thread::spawn(move || {
        const HWND_MESSAGE: isize = -3;
        const NIM_ADD: u32 = 0x0000_0000;
        const NIM_DELETE: u32 = 0x0000_0002;
        const NIF_ICON: u32 = 0x0000_0002;
        const NIF_TIP: u32 = 0x0000_0004;
        const NIF_INFO: u32 = 0x0000_0010;
        const NIIF_WARNING: u32 = 0x0000_0002;
        const IDI_WARNING: *const u16 = 32515 as *const u16;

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
        // duration of `CreateWindowExW`, and `nid` is a stack-allocated, fully initialized
        // `NotifyIconDataW` whose `cb_size` matches its exact layout. The created message-only
        // window and tray icon are cleaned up before the thread exits.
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
                return;
            }
            let hicon = LoadIconW(0, IDI_WARNING);
            let nid = NotifyIconDataW {
                cb_size: core::mem::size_of::<NotifyIconDataW>() as u32,
                h_wnd: hwnd,
                u_id: icon_id,
                u_flags: NIF_ICON | NIF_TIP | NIF_INFO,
                u_callback_message: 0,
                h_icon: hicon,
                sz_tip: encode_wide_fixed::<128>("A.U.R.A. Tactical Alert"),
                dw_state: 0,
                dw_state_mask: 0,
                sz_info: encode_wide_fixed::<256>(&body_owned),
                u_timeout_or_version: 6000,
                sz_info_title: encode_wide_fixed::<64>(&title_owned),
                dw_info_flags: NIIF_WARNING,
                guid_item: [0u8; 16],
                h_balloon_icon: 0,
            };
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            thread::sleep(Duration::from_secs(6));
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = DestroyWindow(hwnd);
        }
    });
}

#[cfg(target_os = "macos")]
fn dispatch_os_notification(title: &str, body: &str) {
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
    thread::spawn(move || {
        let _ = std::process::Command::new("osascript")
            .arg("-e")
            .arg(script)
            .status();
    });
}

#[cfg(target_os = "linux")]
fn dispatch_os_notification(title: &str, body: &str) {
    let title_owned = title.replace(['\r', '\n'], " ");
    let body_owned = body.replace(['\r', '\n'], " ");
    thread::spawn(move || {
        let _ = std::process::Command::new("notify-send")
            .args(["--app-name=A.U.R.A.", "--", &title_owned, &body_owned])
            .status();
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
        }

        // SAFETY: Win32 clipboard API calls are paired (`OpenClipboard`/`CloseClipboard` and
        // `GlobalLock`/`GlobalUnlock`), `ptr` is checked for null, and the UTF-16 scan is capped
        // at 4M code units before constructing the slice via `from_raw_parts`.
        unsafe {
            if OpenClipboard(0) == 0 {
                return None;
            }
            let result = (|| {
                let handle = GetClipboardData(CF_UNICODETEXT);
                if handle == 0 {
                    return None;
                }
                let ptr = GlobalLock(handle);
                if ptr.is_null() {
                    return None;
                }
                // Scan until NUL terminator (capped at 4M UTF-16 code units for safety)
                let mut len = 0usize;
                while len < 4_000_000 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = core::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);
                let _ = GlobalUnlock(handle);
                Some(text)
            })();
            let _ = CloseClipboard();
            result
        }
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
    use core::ffi::{c_char, c_int, c_ulong, c_void};
    use std::sync::{Mutex, OnceLock};

    const RTLD_LAZY: c_int = 1;

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    type XOpenDisplayFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type XKeysymToKeycodeFn = unsafe extern "C" fn(*mut c_void, c_ulong) -> u8;
    type XQueryKeymapFn = unsafe extern "C" fn(*mut c_void, *mut u8) -> c_int;

    struct X11Api {
        display: *mut c_void,
        keysym_to_keycode: XKeysymToKeycodeFn,
        query_keymap: XQueryKeymapFn,
    }

    // SAFETY: Access to `X11Api` is serialized behind a `Mutex`.
    unsafe impl Send for X11Api {}

    fn x11_api() -> &'static Mutex<Option<X11Api>> {
        static API: OnceLock<Mutex<Option<X11Api>>> = OnceLock::new();
        API.get_or_init(|| {
            // SAFETY: `dlopen`/`dlsym` are called with static NUL-terminated C strings, every
            // returned pointer is null-checked before `transmute` to its exact X11 C signature,
            // and `open_display(NULL)` is checked for null before storing in `X11Api`.
            let api = unsafe {
                let handle = dlopen(c"libX11.so.6".as_ptr(), RTLD_LAZY);
                if handle.is_null() {
                    None
                } else {
                    let open_sym = dlsym(handle, c"XOpenDisplay".as_ptr());
                    let k2k_sym = dlsym(handle, c"XKeysymToKeycode".as_ptr());
                    let qkm_sym = dlsym(handle, c"XQueryKeymap".as_ptr());
                    if open_sym.is_null() || k2k_sym.is_null() || qkm_sym.is_null() {
                        None
                    } else {
                        let open_display: XOpenDisplayFn = core::mem::transmute(open_sym);
                        let keysym_to_keycode: XKeysymToKeycodeFn = core::mem::transmute(k2k_sym);
                        let query_keymap: XQueryKeymapFn = core::mem::transmute(qkm_sym);
                        let display = open_display(core::ptr::null());
                        if display.is_null() {
                            None
                        } else {
                            Some(X11Api {
                                display,
                                keysym_to_keycode,
                                query_keymap,
                            })
                        }
                    }
                }
            };
            Mutex::new(api)
        })
    }

    pub fn is_key_pressed(key_name: &str) -> bool {
        let keysym: c_ulong = match key_name {
            "RightCtrl" => 0xFFE4, // XK_Control_R
            "LeftAlt" => 0xFFE9,   // XK_Alt_L
            "CapsLock" => 0xFFE5,  // XK_Caps_Lock
            "V" => 0x0076,         // XK_v
            "F13" => 0xFFCA,       // XK_F13
            _ => return false,
        };
        let Ok(guard) = x11_api().lock() else {
            return false;
        };
        let Some(ref api) = *guard else {
            return false;
        };
        // SAFETY: `api.display` is a valid X11 `Display*` serialized by the `Mutex` guard,
        // and `keymap` is a 32-byte stack buffer matching `XQueryKeymap`'s fixed `[c_char; 32]`
        // output contract.
        unsafe {
            let kc = (api.keysym_to_keycode)(api.display, keysym);
            if kc == 0 {
                return false;
            }
            let mut keymap = [0u8; 32];
            (api.query_keymap)(api.display, keymap.as_mut_ptr());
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
