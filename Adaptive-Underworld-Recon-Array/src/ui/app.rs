// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

//! Main Desktop Application Shell:
//! - Top status pill bar (`Current System: ...`) + Settings / Credits
//! - Connected 10-tab strip with crimson top accent bar
//! - Burnt-iron framed central content pane
//! - Bottom Orbitron brand footer with GitHub / issue links
//! - Background log monitoring worker and global Push-to-Talk (PTT) poller

use crate::core::alerts::{
    AlertManager, AlertRequest, AlertTone, PTT_KEY_OPTIONS, is_global_ptt_key_pressed,
};
use crate::core::config::{AppConfig, ChannelFilterMode, VoipTxMode};
use crate::core::events::{AppEvent, EventBus};
use crate::core::version;
use crate::subsystems::combat::{CombatLogTailer, CombatPollBatch, CombatService};
use crate::subsystems::fleet_comp::evaluate_matchup;
use crate::subsystems::intel::{
    IntelLogTailer, IntelPollBatch, IntelPollParams, IntelService, ThreatLevel,
};
use crate::subsystems::map::eve_map;
use crate::subsystems::voip_mumble::{VoipConnectionState, VoipService};
use crate::subsystems::wormhole::WormholeChain;
use crate::subsystems::xmpp_chat::{PingUrgency, XmppService};
use crate::ui::tabs::{
    combat_tab::{self, CombatTabState},
    composition_tab::{self, CompositionTabState},
    dscan_tab::{self, DScanTabState},
    fitting_tab::{self, FittingTabState},
    intel_tab::{self, IntelTabState},
    map_tab::{self, MapTabState},
    utilities_tab::{self, UtilitiesTabState},
    voip_tab::{self, VoipTabState},
    wormhole_tab::{self, WormholeTabState},
    xmpp_tab::{self, XmppTabState},
};
use crate::ui::theme;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, TrySendError, bounded};
use egui::{CornerRadius, RichText, Stroke};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// Maximum UI frame rate (Hz) enforced by [`FramePacer`] so high-refresh monitors
/// (240 Hz / 360 Hz) or rapid input bursts stay smooth without burning excess CPU/GPU.
pub const MAX_UI_FPS: u32 = 144;
/// Minimum interval between consecutive UI frames (~6.944 ms for 144 Hz).
pub const MIN_FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / MAX_UI_FPS as u64);

/// Reference window width (in OS logical points) that the UI layout is designed around.
pub const BASE_WINDOW_WIDTH: f32 = 1360.0;
/// Reference window height (in OS logical points) that the UI layout is designed around.
pub const BASE_WINDOW_HEIGHT: f32 = 840.0;
/// Lower bound for automatic window-size scaling before user multiplier.
///
/// This is a readability floor so text does not get microscopic at the minimum window size.
const MIN_WINDOW_SCALE: f32 = 0.62;
/// Upper bound for automatic window-size scaling before user multiplier.
const MAX_WINDOW_SCALE: f32 = 1.85;
/// Lower bound for final effective `egui` zoom factor.
///
/// This is a readability floor so text does not get microscopic at the minimum window size.
const MIN_EFFECTIVE_ZOOM: f32 = 0.62;
/// Upper bound for final effective `egui` zoom factor.
const MAX_EFFECTIVE_ZOOM: f32 = 2.25;

/// Compute the target egui `zoom_factor` from the OS logical window size and user scale preference.
///
/// When `auto_scale` is enabled, the UI scales proportionally against `1360×840` using the smaller
/// axis ratio so all tabs, panels, and controls remain visible without clipping on smaller windows
/// while scaling cleanly up on larger/maximized displays. `user_scale` acts as a multiplier.
pub fn compute_responsive_zoom(
    logical_width: f32,
    logical_height: f32,
    user_scale: f32,
    auto_scale: bool,
) -> f32 {
    let manual = if user_scale.is_finite() {
        user_scale.clamp(0.75, 2.0)
    } else {
        1.0
    };
    if !auto_scale
        || !logical_width.is_finite()
        || !logical_height.is_finite()
        || logical_width <= 1.0
        || logical_height <= 1.0
    {
        return manual;
    }
    let scale_x = logical_width / BASE_WINDOW_WIDTH;
    let scale_y = logical_height / BASE_WINDOW_HEIGHT;
    let window_scale = scale_x
        .min(scale_y)
        .clamp(MIN_WINDOW_SCALE, MAX_WINDOW_SCALE);
    (window_scale * manual.clamp(0.75, 1.75)).clamp(MIN_EFFECTIVE_ZOOM, MAX_EFFECTIVE_ZOOM)
}

/// Snapshot of log-monitoring settings pushed to the background I/O worker.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LogWorkerConfig {
    intel_active: bool,
    combat_active: bool,
    chatlogs_dir: PathBuf,
    gamelogs_dir: PathBuf,
    allowed_channels: Vec<String>,
    allow_local_intel: bool,
    monitored_character: String,
    max_multibox_clients: usize,
    pilot_system: String,
}

/// Raw configuration/state key used to detect when [`LogWorkerConfig`] needs rebuilding.
struct LogWorkerSourceKey {
    intel_active: bool,
    combat_active: bool,
    eve_logs_dir: String,
    channel_filter_mode: ChannelFilterMode,
    custom_intel_channels: String,
    intel_channels: Vec<String>,
    monitored_character: String,
    pilot_name: String,
    max_multibox_clients: usize,
    pilot_system: String,
}

impl LogWorkerSourceKey {
    /// Captures a source key snapshot from the current app config and subsystem state.
    fn from_state(config: &AppConfig, intel: &IntelService, combat: &CombatService) -> Self {
        Self {
            intel_active: intel.monitoring_active,
            combat_active: combat.monitoring_active,
            eve_logs_dir: config.eve_logs_dir.clone(),
            channel_filter_mode: config.channel_filter_mode,
            custom_intel_channels: config.custom_intel_channels.clone(),
            intel_channels: config.intel_channels.clone(),
            monitored_character: config.monitored_character.clone(),
            pilot_name: config.pilot_name.clone(),
            max_multibox_clients: config.max_multibox_clients,
            pilot_system: intel.pilot_system.clone(),
        }
    }

    /// Returns `true` if all tracked source fields match the live app config and subsystems.
    fn matches(&self, config: &AppConfig, intel: &IntelService, combat: &CombatService) -> bool {
        self.intel_active == intel.monitoring_active
            && self.combat_active == combat.monitoring_active
            && self.channel_filter_mode == config.channel_filter_mode
            && self.max_multibox_clients == config.max_multibox_clients
            && self.eve_logs_dir == config.eve_logs_dir
            && self.custom_intel_channels == config.custom_intel_channels
            && self.monitored_character == config.monitored_character
            && self.pilot_name == config.pilot_name
            && self.pilot_system == intel.pilot_system
            && self.intel_channels == config.intel_channels
    }

    /// Updates this key in-place from the live app config and subsystems.
    fn update_from(&mut self, config: &AppConfig, intel: &IntelService, combat: &CombatService) {
        self.intel_active = intel.monitoring_active;
        self.combat_active = combat.monitoring_active;
        self.eve_logs_dir.clone_from(&config.eve_logs_dir);
        self.channel_filter_mode = config.channel_filter_mode;
        self.custom_intel_channels
            .clone_from(&config.custom_intel_channels);
        self.intel_channels.clone_from(&config.intel_channels);
        self.monitored_character
            .clone_from(&config.monitored_character);
        self.pilot_name.clone_from(&config.pilot_name);
        self.max_multibox_clients = config.max_multibox_clients;
        self.pilot_system.clone_from(&intel.pilot_system);
    }
}

/// Control messages sent from the UI thread to the background log worker.
enum LogWorkerCmd {
    UpdateConfig(LogWorkerConfig),
    Shutdown,
}

/// Parsed log batches emitted by the background log worker back to the UI thread.
enum LogWorkerMsg {
    Intel(IntelPollBatch),
    Combat(CombatPollBatch),
}

/// RAII guard that marks a worker's completion condvar on thread exit (including panics).
struct WorkerDoneGuard(Arc<(Mutex<bool>, Condvar)>);

impl Drop for WorkerDoneGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.0;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = true;
        cvar.notify_all();
    }
}

/// Waits up to 150 ms for a worker thread to signal completion, then joins it if finished.
fn wait_and_join_bounded(done: Arc<(Mutex<bool>, Condvar)>, join: Option<thread::JoinHandle<()>>) {
    let (lock, cvar) = &*done;
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let (guard, _) = cvar
        .wait_timeout_while(guard, Duration::from_millis(150), |finished| !*finished)
        .unwrap_or_else(|e| e.into_inner());
    let finished = *guard;
    drop(guard);

    if finished && let Some(jh) = join {
        let _ = jh.join();
    }
}

/// Handle owning channels and lifecycle state for the background EVE log-monitoring thread.
struct LogWorkerHandle {
    cmd_tx: Sender<LogWorkerCmd>,
    ev_rx: Receiver<LogWorkerMsg>,
    stop_flag: Arc<AtomicBool>,
    done: Arc<(Mutex<bool>, Condvar)>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl LogWorkerHandle {
    /// Signals the log worker to exit, drops channels to unblock waits, and joins boundedly.
    fn shutdown_and_join(mut self) {
        self.stop_flag.store(true, Ordering::Release);
        let _ = self.cmd_tx.try_send(LogWorkerCmd::Shutdown);
        let done = Arc::clone(&self.done);
        let join = self.join_handle.take();
        // Drop cmd_tx & ev_rx before waiting so blocked recv/send wakes immediately.
        drop(self);
        wait_and_join_bounded(done, join);
    }
}

/// Drains queued [`LogWorkerCmd`] updates, returning `false` if a shutdown command is seen.
fn drain_log_cmds(cmd_rx: &Receiver<LogWorkerCmd>, cfg: &mut LogWorkerConfig) -> bool {
    while let Ok(cmd) = cmd_rx.try_recv() {
        match cmd {
            LogWorkerCmd::UpdateConfig(c) => *cfg = c,
            LogWorkerCmd::Shutdown => return false,
        }
    }
    true
}

/// Cached directory scan of EVE `Gamelogs/` shared between intel and combat tailers.
struct CachedGamelogsScan {
    scanned_at: Instant,
    dir: PathBuf,
    entries: Vec<(SystemTime, PathBuf)>,
}

/// Outcome of waiting for the next background log-worker polling cycle.
enum LogWorkerTick {
    /// Proceed to poll active log tailers.
    Poll,
    /// Skip polling this cycle (both monitors are disabled) and wait again.
    Skip,
    /// Terminate the worker thread cleanly.
    Shutdown,
}

/// Encapsulates state and polling logic executed on the `aura-log-worker` thread.
struct LogWorkerRunner {
    cfg: LogWorkerConfig,
    intel_tailer: IntelLogTailer,
    combat_tailer: CombatLogTailer,
    cached_gamelogs: Option<CachedGamelogsScan>,
    cmd_rx: Receiver<LogWorkerCmd>,
    ev_tx: Sender<LogWorkerMsg>,
    stop_flag: Arc<AtomicBool>,
    ctx: egui::Context,
}

impl LogWorkerRunner {
    /// Runs the background log-monitoring loop until shutdown or channel disconnect.
    fn run(mut self) {
        loop {
            if self.stop_flag.load(Ordering::Acquire) {
                return;
            }
            match self.wait_for_tick() {
                LogWorkerTick::Poll => {}
                LogWorkerTick::Skip => continue,
                LogWorkerTick::Shutdown => return,
            }
            if self.stop_flag.load(Ordering::Acquire) {
                return;
            }
            self.refresh_shared_gamelogs();
            if !self.poll_and_dispatch() {
                return;
            }
        }
    }

    /// Blocks indefinitely when idle or waits 250 ms between active log polls.
    fn wait_for_tick(&mut self) -> LogWorkerTick {
        if !self.cfg.intel_active && !self.cfg.combat_active {
            self.cached_gamelogs = None;
            // Zero idle CPU wakeups: block indefinitely until re-enabled or Shutdown.
            return match self.cmd_rx.recv() {
                Ok(LogWorkerCmd::UpdateConfig(new_cfg)) => self.apply_config_update(new_cfg),
                Ok(LogWorkerCmd::Shutdown) | Err(_) => LogWorkerTick::Shutdown,
            };
        }

        match self.cmd_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(LogWorkerCmd::UpdateConfig(new_cfg)) => self.apply_config_update(new_cfg),
            Ok(LogWorkerCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                LogWorkerTick::Shutdown
            }
            Err(RecvTimeoutError::Timeout) => LogWorkerTick::Poll,
        }
    }

    /// Applies a received config update and drains any newer queued commands.
    fn apply_config_update(&mut self, new_cfg: LogWorkerConfig) -> LogWorkerTick {
        self.cfg = new_cfg;
        if !drain_log_cmds(&self.cmd_rx, &mut self.cfg) {
            return LogWorkerTick::Shutdown;
        }
        if !self.cfg.intel_active && !self.cfg.combat_active {
            LogWorkerTick::Skip
        } else {
            LogWorkerTick::Poll
        }
    }

    /// Refreshes the shared `Gamelogs/` directory listing on a 4-second cadence when both
    /// intel and combat monitoring are active.
    fn refresh_shared_gamelogs(&mut self) {
        if !(self.cfg.intel_active && self.cfg.combat_active && self.cfg.gamelogs_dir.is_dir()) {
            self.cached_gamelogs = None;
            return;
        }
        let refresh = self.cached_gamelogs.as_ref().is_none_or(|c| {
            c.dir != self.cfg.gamelogs_dir || c.scanned_at.elapsed() >= Duration::from_secs(4)
        });
        if !refresh {
            return;
        }
        self.cached_gamelogs =
            crate::subsystems::intel::scan_txt_logs_by_mtime(&self.cfg.gamelogs_dir)
                .ok()
                .map(|entries| CachedGamelogsScan {
                    scanned_at: Instant::now(),
                    dir: self.cfg.gamelogs_dir.clone(),
                    entries,
                });
    }

    /// Polls active intel and combat tailers, forwarding non-empty batches to the UI thread.
    /// Returns `false` if the UI event channel has disconnected.
    fn poll_and_dispatch(&mut self) -> bool {
        let shared_gamelogs = self.cached_gamelogs.as_ref().map(|c| c.entries.as_slice());
        let mut sent_any = false;

        if self.cfg.intel_active {
            let batch = self.intel_tailer.poll_with_gamelog_entries(
                IntelPollParams {
                    chatlogs_dir: &self.cfg.chatlogs_dir,
                    gamelogs_dir: &self.cfg.gamelogs_dir,
                    allowed_channels: &self.cfg.allowed_channels,
                    allow_local_as_intel: self.cfg.allow_local_intel,
                    monitored_character: &self.cfg.monitored_character,
                    max_multibox_clients: self.cfg.max_multibox_clients,
                    pilot_system: &self.cfg.pilot_system,
                },
                shared_gamelogs,
            );
            if !batch.is_empty() {
                if self.ev_tx.send(LogWorkerMsg::Intel(batch)).is_err() {
                    return false;
                }
                sent_any = true;
            }
        }

        if self.cfg.combat_active {
            let batch = self.combat_tailer.poll_with_entries(
                &self.cfg.gamelogs_dir,
                shared_gamelogs,
                &self.cfg.monitored_character,
                self.cfg.max_multibox_clients,
            );
            if !batch.events.is_empty() || !batch.discovered_characters.is_empty() {
                if self.ev_tx.send(LogWorkerMsg::Combat(batch)).is_err() {
                    return false;
                }
                sent_any = true;
            }
        }

        if sent_any {
            self.ctx.request_repaint();
        }
        true
    }
}

/// Spawns the background EVE chat/gamelog polling worker thread and returns its handle.
fn spawn_log_monitor_worker(initial_cfg: LogWorkerConfig, ctx: egui::Context) -> LogWorkerHandle {
    let (cmd_tx, cmd_rx) = bounded::<LogWorkerCmd>(64);
    let (ev_tx, ev_rx) = bounded::<LogWorkerMsg>(64);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let stop_clone = Arc::clone(&stop_flag);
    let done_clone = Arc::clone(&done);

    let join_handle = thread::Builder::new()
        .name("aura-log-worker".to_string())
        .spawn(move || {
            let _done_guard = WorkerDoneGuard(done_clone);
            LogWorkerRunner {
                cfg: initial_cfg,
                intel_tailer: IntelLogTailer::new(),
                combat_tailer: CombatLogTailer::new(),
                cached_gamelogs: None,
                cmd_rx,
                ev_tx,
                stop_flag: stop_clone,
                ctx,
            }
            .run();
        })
        .ok();

    LogWorkerHandle {
        cmd_tx,
        ev_rx,
        stop_flag,
        done,
        join_handle,
    }
}

/// Handle for the background global Push-to-Talk (PTT) key polling thread.
struct PttPollerHandle {
    ptt_key: String,
    stop_signal: Arc<(Mutex<bool>, Condvar)>,
    done: Arc<(Mutex<bool>, Condvar)>,
    ev_rx: Receiver<bool>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl PttPollerHandle {
    /// Signals the PTT poller thread to stop and waits boundedly for it to join.
    fn stop_and_join(mut self) {
        {
            let (lock, cvar) = &*self.stop_signal;
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            cvar.notify_all();
        }
        let done = Arc::clone(&self.done);
        let join = self.join_handle.take();
        drop(self);
        wait_and_join_bounded(done, join);
    }
}

/// Spawns a 50 Hz background thread that polls the configured global PTT key state.
fn spawn_ptt_poller(ptt_key: String, ctx: egui::Context) -> PttPollerHandle {
    let (ev_tx, ev_rx) = bounded::<bool>(8);
    let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let stop_clone = Arc::clone(&stop_signal);
    let done_clone = Arc::clone(&done);
    let key_clone = ptt_key.clone();

    let join_handle = thread::Builder::new()
        .name("aura-ptt-poller".to_string())
        .spawn(move || {
            let _done_guard = WorkerDoneGuard(done_clone);
            let mut last_held = false;
            loop {
                let held = is_global_ptt_key_pressed(&key_clone);
                if held != last_held && ev_tx.try_send(held).is_ok() {
                    last_held = held;
                    ctx.request_repaint();
                }

                let (lock, cvar) = &*stop_clone;
                let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                if *guard {
                    return;
                }
                let (guard, _) = cvar
                    .wait_timeout_while(guard, Duration::from_millis(20), |stopped| !*stopped)
                    .unwrap_or_else(|e| e.into_inner());
                if *guard {
                    return;
                }
            }
        })
        .ok();

    PttPollerHandle {
        ptt_key,
        stop_signal,
        done,
        ev_rx,
        join_handle,
    }
}

/// Top-level tactical workspace tabs displayed in the central tab strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    /// Tab 1: Live intel chat monitor and threat radar.
    Intel,
    /// Tab 2: Live gamelog combat threat HUD and DPS tracker.
    Combat,
    /// Tab 3: Directional scanner (D-Scan) fleet analyzer.
    DScan,
    /// Tab 4: Friendly vs. hostile fleet composition matchup evaluator.
    Composition,
    /// Tab 5: Offline New Eden star map and jump-bridge router.
    Map,
    /// Tab 6: Wormhole chain mapper (Anokis).
    Anokis,
    /// Tab 7: Industrial & tactical utilities suite.
    Utilities,
    /// Tab 8: Offline ship fitting simulator and EFT importer.
    Fitting,
    /// Tab 9: Fleet XMPP jabber/ping client.
    Xmpp,
    /// Tab 10: Mumble VoIP voice communications client.
    Voip,
}

/// Hard frame-rate pacer that caps UI rendering to [`MAX_UI_FPS`] (144 Hz).
///
/// Uses a reusable high-resolution waitable timer on Windows (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`)
/// so sub-7 ms sleeps stay accurate without changing the system-wide timer tick or busy-spinning.
/// When the app has been idle for at least [`MIN_FRAME_INTERVAL`], [`Self::pace`] returns immediately
/// with zero added input latency.
struct FramePacer {
    min_interval: Duration,
    last_frame: Option<Instant>,
    #[cfg(windows)]
    timer_handle: *mut std::ffi::c_void,
}

#[cfg(windows)]
mod win_timer {
    use std::ffi::c_void;
    use std::time::Duration;

    const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x0000_0002;
    const TIMER_ALL_ACCESS: u32 = 0x001F_0003;
    const INFINITE: u32 = 0xFFFF_FFFF;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateWaitableTimerExW(
            lp_timer_attributes: *const c_void,
            lp_timer_name: *const u16,
            dw_flags: u32,
            dw_desired_access: u32,
        ) -> *mut c_void;
        fn SetWaitableTimer(
            h_timer: *mut c_void,
            lp_due_time: *const i64,
            l_period: i32,
            pfn_completion_routine: *const c_void,
            lp_arg_to_completion_routine: *const c_void,
            f_resume: i32,
        ) -> i32;
        fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub(super) fn create() -> *mut c_void {
        // SAFETY: Passing null security attributes and null name requests an unnamed local
        // high-resolution waitable timer; kernel32 returns null on failure, which callers handle.
        unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        }
    }

    pub(super) fn sleep(handle: *mut c_void, duration: Duration) {
        if handle.is_null() {
            std::thread::sleep(duration);
            return;
        }
        // Negative 100-nanosecond intervals specify a relative wait time for SetWaitableTimer.
        let ticks = (duration.as_nanos() / 100).max(1).min(i64::MAX as u128) as i64;
        let due_time = -ticks;
        // SAFETY: `handle` is a valid non-null handle created by `CreateWaitableTimerExW` and
        // `due_time` points to an initialized stack `i64` for the duration of the call.
        let ok = unsafe {
            SetWaitableTimer(
                handle,
                &due_time,
                0,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if ok != 0 {
            // SAFETY: `handle` is a valid waitable timer armed by `SetWaitableTimer` above.
            unsafe {
                WaitForSingleObject(handle, INFINITE);
            }
        } else {
            std::thread::sleep(duration);
        }
    }

    pub(super) fn close(handle: *mut c_void) {
        if !handle.is_null() {
            // SAFETY: `handle` was returned by `CreateWaitableTimerExW` and is closed once in Drop.
            unsafe {
                CloseHandle(handle);
            }
        }
    }
}

impl FramePacer {
    fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            last_frame: None,
            #[cfg(windows)]
            timer_handle: win_timer::create(),
        }
    }

    /// Sleeps only the remaining fraction of `min_interval` if the previous frame started
    /// less than `min_interval` ago, then stamps the current frame start time.
    fn pace(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.last_frame {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < self.min_interval {
                let remaining = self.min_interval - elapsed;
                #[cfg(windows)]
                win_timer::sleep(self.timer_handle, remaining);
                #[cfg(not(windows))]
                std::thread::sleep(remaining);
            }
        }
        self.last_frame = Some(Instant::now());
    }
}

#[cfg(windows)]
impl Drop for FramePacer {
    fn drop(&mut self) {
        win_timer::close(self.timer_handle);
        self.timer_handle = std::ptr::null_mut();
    }
}

/// Root `eframe` application state owning all subsystems, tab UI states, and worker handles.
pub struct AuraApp {
    footer_logo: egui::TextureHandle,
    active_tab: ActiveTab,
    config: AppConfig,
    bus: EventBus,
    alerts: AlertManager,
    intel: IntelService,
    combat: CombatService,
    xmpp: XmppService,
    voip: VoipService,
    intel_ui: IntelTabState,
    combat_ui: CombatTabState,
    dscan_ui: DScanTabState,
    comp_ui: CompositionTabState,
    map_ui: MapTabState,
    wh_ui: WormholeTabState,
    util_ui: UtilitiesTabState,
    fit_ui: FittingTabState,
    xmpp_ui: XmppTabState,
    voip_ui: VoipTabState,
    show_settings_modal: bool,
    show_credits_modal: bool,
    settings_folder_rx: Option<Receiver<Option<PathBuf>>>,
    last_threat_expiry: Instant,
    log_worker: Option<LogWorkerHandle>,
    last_log_source_key: LogWorkerSourceKey,
    last_log_worker_cfg: Option<LogWorkerConfig>,
    ptt_poller: Option<PttPollerHandle>,
    bus_scratch: Vec<AppEvent>,
    cached_header_sys: String,
    cached_header_text: String,
    zoom_sync_pending: bool,
    frame_pacer: FramePacer,
}

/// Formats the top-bar telemetry string (`Current System: ...`) for a pilot system name.
fn current_system_header_text(system_name: &str) -> String {
    let name = system_name.trim();
    if name.is_empty() {
        return "Current System: Unknown".to_string();
    }
    let (metadata_class, _, _) = WormholeChain::lookup_system_metadata(name);
    let view = eve_map().lookup_system_view(name);
    let security = view.as_ref().map(|(_, v)| v.security);
    let is_thera = name.eq_ignore_ascii_case("Thera");
    let bytes = name.as_bytes();
    let is_j_system = bytes.len() == 7
        && matches!(bytes[0], b'J' | b'j')
        && bytes[1..].iter().all(|b| b.is_ascii_digit());
    let sec_label = match metadata_class.as_str() {
        "Highsec" => Some("High Sec"),
        "Lowsec" => Some("Low Sec"),
        "Nullsec" => Some("Null Sec"),
        "C1" | "C2" | "C3" | "C4" | "C5" | "C6" | "Thera" => Some("Anokis"),
        _ if is_j_system || is_thera => Some("Anokis"),
        _ => security.map(|sec| {
            if sec >= 0.45 {
                "High Sec"
            } else if sec > 0.0 {
                "Low Sec"
            } else {
                "Null Sec"
            }
        }),
    };
    let display_name = if is_thera {
        "Thera:".to_string()
    } else if let Some((_, view)) = &view {
        view.name.to_string()
    } else {
        name.to_string()
    };
    if let (Some(security), Some(sec_label)) = (security, sec_label) {
        format!("Current System: {display_name} {security:.1} {sec_label}")
    } else if sec_label == Some("Anokis") && (is_j_system || is_thera) {
        let security = -1.0;
        format!("Current System: {display_name} {security:.1} Anokis")
    } else {
        format!("Current System: {display_name}")
    }
}

impl AuraApp {
    /// Builds a [`LogWorkerConfig`] snapshot from the current app config and subsystem states.
    fn build_log_worker_config(
        config: &AppConfig,
        intel: &IntelService,
        combat: &CombatService,
    ) -> LogWorkerConfig {
        LogWorkerConfig {
            intel_active: intel.monitoring_active,
            combat_active: combat.monitoring_active,
            chatlogs_dir: config.chatlogs_dir(),
            gamelogs_dir: config.gamelogs_dir(),
            allowed_channels: config.effective_channel_keywords(),
            allow_local_intel: matches!(
                config.channel_filter_mode,
                ChannelFilterMode::LocalOnly | ChannelFilterMode::AllChannels
            ),
            monitored_character: if (config.monitored_character.trim().is_empty()
                || config.monitored_character.eq_ignore_ascii_case("Auto"))
                && !config.pilot_name.trim().is_empty()
            {
                config.pilot_name.clone()
            } else {
                config.monitored_character.clone()
            },
            max_multibox_clients: config.max_multibox_clients,
            pilot_system: intel.pilot_system.clone(),
        }
    }

    /// Constructs the desktop application, applies the Angel Cartel theme, loads persisted
    /// config, and starts background workers when monitoring is enabled.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_angel_cartel_theme(&cc.egui_ctx);
        let footer_logo = cc.egui_ctx.load_texture(
            "aura_footer_logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [64, 64],
                include_bytes!(concat!(env!("OUT_DIR"), "/footer_logo_64.rgba")),
            ),
            egui::TextureOptions::LINEAR,
        );
        let config = AppConfig::load();
        let intel = IntelService::new(
            &config.current_system,
            config.intel_ttl_minutes,
            config.alert_max_hops,
        );
        let mut map_ui = MapTabState::default();
        map_ui.hydrate_from_config(&config);

        let repaint_cb: Arc<dyn Fn() + Send + Sync> = Arc::new({
            let c = cc.egui_ctx.clone();
            move || c.request_repaint()
        });

        let mut xmpp = XmppService::new();
        xmpp.set_client_identity(&config.xmpp_resource, &config.xmpp_nickname);
        xmpp.set_repaint_callback(Arc::clone(&repaint_cb));

        let mut voip = VoipService::new();
        voip.set_volumes(config.voip_input_gain_pct, config.voip_output_gain_pct);
        voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);
        voip.set_repaint_callback(repaint_cb);

        let combat = CombatService::new();
        let last_log_source_key = LogWorkerSourceKey::from_state(&config, &intel, &combat);
        let (log_worker, last_log_worker_cfg) =
            if intel.monitoring_active || combat.monitoring_active {
                let initial_cfg = Self::build_log_worker_config(&config, &intel, &combat);
                let handle = spawn_log_monitor_worker(initial_cfg.clone(), cc.egui_ctx.clone());
                (Some(handle), Some(initial_cfg))
            } else {
                (None, None)
            };

        Self {
            footer_logo,
            active_tab: ActiveTab::Intel,
            config,
            bus: EventBus::new(),
            alerts: AlertManager::new(),
            intel,
            combat,
            xmpp,
            voip,
            intel_ui: IntelTabState::default(),
            combat_ui: CombatTabState::default(),
            dscan_ui: DScanTabState::default(),
            comp_ui: CompositionTabState::default(),
            map_ui,
            wh_ui: WormholeTabState::default(),
            util_ui: UtilitiesTabState::default(),
            fit_ui: FittingTabState::default(),
            xmpp_ui: XmppTabState::default(),
            voip_ui: VoipTabState::default(),
            show_settings_modal: false,
            show_credits_modal: false,
            settings_folder_rx: None,
            last_threat_expiry: Instant::now(),
            log_worker,
            last_log_source_key,
            last_log_worker_cfg,
            ptt_poller: None,
            bus_scratch: Vec::new(),
            cached_header_sys: String::new(),
            cached_header_text: String::new(),
            zoom_sync_pending: false,
            frame_pacer: FramePacer::new(MIN_FRAME_INTERVAL),
        }
    }

    /// Spawns or pushes updated settings to the background EVE log-monitoring worker.
    fn sync_log_worker(&mut self, ctx: &egui::Context) {
        let any_active = self.intel.monitoring_active || self.combat.monitoring_active;
        if self.log_worker.is_none() {
            if !any_active {
                return;
            }
            let cfg = Self::build_log_worker_config(&self.config, &self.intel, &self.combat);
            self.last_log_source_key
                .update_from(&self.config, &self.intel, &self.combat);
            self.log_worker = Some(spawn_log_monitor_worker(cfg.clone(), ctx.clone()));
            self.last_log_worker_cfg = Some(cfg);
            return;
        }
        if self
            .last_log_source_key
            .matches(&self.config, &self.intel, &self.combat)
        {
            return;
        }
        let cur_cfg = Self::build_log_worker_config(&self.config, &self.intel, &self.combat);
        if self.last_log_worker_cfg.as_ref() == Some(&cur_cfg) {
            self.last_log_source_key
                .update_from(&self.config, &self.intel, &self.combat);
            return;
        }
        if let Some(ref worker) = self.log_worker {
            match worker
                .cmd_tx
                .try_send(LogWorkerCmd::UpdateConfig(cur_cfg.clone()))
            {
                Ok(()) => {
                    self.last_log_source_key
                        .update_from(&self.config, &self.intel, &self.combat);
                    self.last_log_worker_cfg = Some(cur_cfg);
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.log_worker = None;
                }
                Err(TrySendError::Full(_)) => {}
            }
        }
    }

    /// Starts, stops, or restarts the global PTT key poller when VoIP connection or key changes.
    fn sync_ptt_poller(&mut self, ctx: &egui::Context) {
        let want_poller = self.voip.state == VoipConnectionState::Connected
            && self.config.voip_tx_mode == VoipTxMode::Ptt;
        if !want_poller {
            if let Some(ptt) = self.ptt_poller.take() {
                ptt.stop_and_join();
            }
            if self.config.voip_tx_mode != VoipTxMode::Ptt && self.voip.ptt_active {
                self.voip.set_ptt_active(false);
            }
            return;
        }
        let key_changed = self
            .ptt_poller
            .as_ref()
            .is_some_and(|p| p.ptt_key != self.config.voip_ptt_key);
        if key_changed && let Some(ptt) = self.ptt_poller.take() {
            ptt.stop_and_join();
        }
        if self.ptt_poller.is_none() {
            self.ptt_poller = Some(spawn_ptt_poller(
                self.config.voip_ptt_key.clone(),
                ctx.clone(),
            ));
        }
    }

    /// Updates the map tab focus (immediately if visible, or deferred until the Map tab opens).
    fn update_map_location(&mut self, system_name: &str) {
        if self.active_tab == ActiveTab::Map {
            self.map_ui
                .focus_system_with_bridges(system_name, &self.config.ansiblex_bridges);
        } else {
            self.map_ui.center_system = system_name.to_string();
            self.map_ui.selected_system = system_name.to_string();
            self.map_ui.pending_focus = Some(system_name.to_string());
        }
    }

    /// Applies a parsed intel or combat log batch and triggers matching threat alerts.
    fn handle_log_worker_msg(&mut self, msg: LogWorkerMsg, min_lvl: ThreatLevel) {
        match msg {
            LogWorkerMsg::Intel(batch) => {
                let (new_loc, new_intel) = self.intel.apply_poll_batch(batch);
                if let Some(loc) = new_loc {
                    self.config.current_system = loc.clone();
                    self.update_map_location(&loc);
                    if self.wh_ui.auto_track_local {
                        self.wh_ui.track_local(&loc);
                    }
                }

                // Trigger Intel audio/desktop alerts respecting alert_min_level & alert_max_hops
                for rep in new_intel {
                    if rep.is_clear || rep.threat_level < min_lvl {
                        continue;
                    }
                    if let Some(hops) = rep.hops_from_pilot
                        && hops <= self.intel.alert_max_hops
                    {
                        let tone = if rep.threat_level >= ThreatLevel::High || rep.has_cyno {
                            AlertTone::IntelCritical
                        } else {
                            AlertTone::IntelWarning
                        };
                        let msg_prefix: String = rep.raw_message.chars().take(80).collect();
                        self.alerts.trigger(AlertRequest {
                            dedup_key: &format!("intel:{}|{}", rep.system_name, msg_prefix),
                            title: format!(
                                "[{}] {} ({}j)",
                                rep.threat_level.as_str(),
                                rep.system_name,
                                hops
                            ),
                            body: rep.raw_message.clone(),
                            tone,
                            debounce_sec: self.config.alert_debounce_sec,
                            sound_enabled: self.config.alert_sound_enabled,
                            volume_pct: self.config.alert_volume_pct,
                            desktop_enabled: self.config.desktop_alerts_enabled,
                        });
                    }
                }
            }
            LogWorkerMsg::Combat(batch) => {
                self.combat.apply_poll_batch(batch);
            }
        }
    }

    /// Dispatches a cross-tab [`AppEvent`] received from the internal event bus.
    fn handle_bus_event(&mut self, ev: AppEvent) {
        match ev {
            AppEvent::FocusSystemOnMap { system_name } => {
                self.map_ui
                    .focus_system_with_bridges(&system_name, &self.config.ansiblex_bridges);
                self.active_tab = ActiveTab::Map;
            }
            AppEvent::ImportEftToFitting { eft_text } => {
                self.fit_ui.load_eft(&eft_text);
                self.active_tab = ActiveTab::Fitting;
            }
            AppEvent::JoinMumbleChannel { channel_path } => {
                let _ = self.voip.join_channel_by_path(&channel_path);
                self.active_tab = ActiveTab::Voip;
            }
            AppEvent::SendDScanToHostileComp { raw_text } => {
                self.comp_ui.hostile_input = raw_text;
                self.comp_ui.assessment =
                    evaluate_matchup(&self.comp_ui.friendly_input, &self.comp_ui.hostile_input);
                self.comp_ui.refresh_cache();
                self.active_tab = ActiveTab::Composition;
            }
            AppEvent::PilotLocationChanged { system_name, .. } => {
                self.intel.pilot_system = system_name.clone();
                self.update_map_location(&system_name);
            }
            AppEvent::IntelThreatDetected {
                system_name,
                threat_level,
                hops,
                summary,
            } => {
                let hops_str = hops.map(|h| format!(" ({}j)", h)).unwrap_or_default();
                self.intel.last_alert_banner = Some(format!(
                    "[{}] {}{}: {}",
                    threat_level, system_name, hops_str, summary
                ));
            }
            AppEvent::XmppPingReceived {
                urgency,
                sender,
                body,
            } => {
                self.alerts.trigger(AlertRequest {
                    dedup_key: &format!("ev:xmpp:{}:{}", urgency, sender),
                    title: format!("XMPP [{}] — {}", urgency, sender),
                    body,
                    tone: if urgency.eq_ignore_ascii_case("CTA") {
                        AlertTone::XmppCta
                    } else {
                        AlertTone::XmppStratOp
                    },
                    debounce_sec: self.config.alert_debounce_sec,
                    sound_enabled: self.config.alert_sound_enabled,
                    volume_pct: self.config.alert_volume_pct,
                    desktop_enabled: self.config.desktop_alerts_enabled,
                });
            }
            AppEvent::FittingCalculated { .. } => {}
            AppEvent::IntelStaleExpired { system_name } => {
                self.intel.active_threats.remove(&system_name);
            }
            AppEvent::StatusMessage(msg) => {
                self.alerts
                    .toasts
                    .push_front(crate::core::alerts::ToastBanner {
                        title: "A.U.R.A. Status".to_string(),
                        body: msg,
                        is_critical: false,
                        created_at: Instant::now(),
                    });
                while self.alerts.toasts.len() > 4 {
                    self.alerts.toasts.pop_back();
                }
            }
        }
    }

    /// Polls the asynchronous native folder picker for the Settings modal.
    fn poll_settings_folder_picker(&mut self) {
        if let Some(ref rx) = self.settings_folder_rx {
            match rx.try_recv() {
                Ok(Some(dir)) => {
                    self.config.eve_logs_dir = dir.to_string_lossy().into_owned();
                    self.settings_folder_rx = None;
                }
                Ok(None) | Err(TryRecvError::Disconnected) => {
                    self.settings_folder_rx = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    /// Drains non-blocking intel and combat batches produced on the background I/O thread.
    fn drain_log_worker_batches(&mut self) {
        let Some(ref worker) = self.log_worker else {
            return;
        };
        let min_lvl = match self.config.alert_min_level.to_ascii_uppercase().as_str() {
            "LOW" => ThreatLevel::Low,
            "HIGH" => ThreatLevel::High,
            "CRITICAL" => ThreatLevel::Critical,
            _ => ThreatLevel::Elevated,
        };
        let mut drained = Vec::new();
        while let Ok(msg) = worker.ev_rx.try_recv() {
            drained.push(msg);
        }
        for msg in drained {
            self.handle_log_worker_msg(msg, min_lvl);
        }
    }

    /// Polls incoming XMPP messages and triggers broadcast ping alerts for CTA/StratOp/Formup.
    fn poll_xmpp_alerts(&mut self) {
        for msg in self.xmpp.poll() {
            if matches!(
                msg.urgency,
                PingUrgency::Cta | PingUrgency::StratOp | PingUrgency::Formup
            ) {
                let tone = if msg.urgency == PingUrgency::Cta {
                    AlertTone::XmppCta
                } else {
                    AlertTone::XmppStratOp
                };
                self.alerts.trigger(AlertRequest {
                    dedup_key: &format!("xmpp:{}:{}", msg.room_or_peer, msg.urgency.as_str()),
                    title: format!("XMPP [{}] — {}", msg.urgency.as_str(), msg.sender),
                    body: msg.body.clone(),
                    tone,
                    debounce_sec: self.config.alert_debounce_sec,
                    sound_enabled: self.config.alert_sound_enabled,
                    volume_pct: self.config.alert_volume_pct,
                    desktop_enabled: self.config.desktop_alerts_enabled,
                });
            }
        }
    }

    /// Applies the latest global PTT key transition from the background poller to VoIP.
    fn poll_ptt_updates(&mut self) {
        let Some(ref ptt) = self.ptt_poller else {
            return;
        };
        let mut latest_ptt = None;
        while let Ok(held) = ptt.ev_rx.try_recv() {
            latest_ptt = Some(held);
        }
        if let Some(held) = latest_ptt
            && held != self.voip.ptt_active
        {
            self.voip.set_ptt_active(held);
        }
    }

    /// Drains and handles all queued cross-tab events from the shared event bus.
    fn drain_event_bus(&mut self) {
        let mut events = std::mem::take(&mut self.bus_scratch);
        events.clear();
        self.bus.drain_into(&mut events);
        for ev in events.drain(..) {
            self.handle_bus_event(ev);
        }
        self.bus_scratch = events;
    }

    /// Runs one frame's non-blocking subsystem polling, alert expiry, and event-bus dispatch.
    fn poll_subsystems(&mut self, ctx: &egui::Context) {
        self.alerts.prune_expired_toasts();
        self.poll_settings_folder_picker();
        self.sync_log_worker(ctx);
        self.drain_log_worker_batches();
        self.poll_xmpp_alerts();
        self.voip.poll();
        self.sync_ptt_poller(ctx);
        self.poll_ptt_updates();
        self.drain_event_bus();

        if self.last_threat_expiry.elapsed() >= Duration::from_secs(2) {
            self.last_threat_expiry = Instant::now();
            let _ = self.intel.expire_old_threats();
        }
    }

    /// Returns the cached top-bar telemetry string (`Current System: ...`), rebuilding on change.
    fn header_telemetry_text(&mut self) -> &str {
        if self.cached_header_text.is_empty() || self.cached_header_sys != self.intel.pilot_system {
            self.cached_header_sys.clone_from(&self.intel.pilot_system);
            self.cached_header_text = current_system_header_text(&self.intel.pilot_system);
            if let Some((_, system)) = eve_map().lookup_system_view(&self.intel.pilot_system) {
                self.cached_header_text.push_str("  ·  ");
                self.cached_header_text.push_str(system.region);
            }
        }
        &self.cached_header_text
    }
}

impl AuraApp {
    /// Renders the top status pill bar (`Current System: ...`) and Settings/Credits buttons.
    fn show_header_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("aura_header_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let w = ui.available_width();
                    let compact = w < 945.;
                    ui.label(
                        RichText::new(chrono::Utc::now().format("%H:%M:%S UTC").to_string())
                            .monospace()
                            .size(15.)
                            .color(theme::COPPER),
                    );
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                    ui.separator();
                    let status_width = if compact { 0. } else { 226. };
                    let label = RichText::new(self.header_telemetry_text())
                        .size(13.5)
                        .color(theme::BONE_WHITE);
                    ui.add_sized(
                        [
                            (ui.available_width() - 202. - status_width).max(90.),
                            theme::CONTROL_HEIGHT,
                        ],
                        egui::Label::new(label).truncate(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let credits_btn = egui::Button::new(
                            RichText::new("Credits")
                                .family(theme::orbitron_family().clone())
                                .size(12.5)
                                .color(theme::BONE_WHITE)
                                .strong(),
                        )
                        .fill(theme::VOID_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                        .min_size(egui::vec2(82.0, theme::CONTROL_HEIGHT));
                        if ui.add(credits_btn).clicked() {
                            self.show_credits_modal = true;
                        }

                        let settings_btn = egui::Button::new(
                            RichText::new("Settings")
                                .family(theme::orbitron_family().clone())
                                .size(12.5)
                                .color(theme::BONE_WHITE)
                                .strong(),
                        )
                        .fill(theme::VOID_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                        .min_size(egui::vec2(86.0, theme::CONTROL_HEIGHT));
                        if ui.add(settings_btn).clicked() {
                            self.show_settings_modal = true;
                        }
                        if !compact {
                            for (label, live) in [
                                ("COMBAT", self.combat.monitoring_active),
                                ("RADAR", self.intel.monitoring_active),
                            ] {
                                ui.separator();
                                ui.label(
                                    RichText::new(format!(
                                        "{} {}",
                                        label,
                                        if live { "LIVE" } else { "OFF" }
                                    ))
                                    .monospace()
                                    .size(12.)
                                    .color(if live {
                                        theme::STATUS_ONLINE
                                    } else {
                                        theme::BONE_MUTED
                                    }),
                                );
                                theme::presence_dot(
                                    ui,
                                    if live {
                                        theme::STATUS_ONLINE
                                    } else {
                                        theme::HUD_AMBER
                                    },
                                    live,
                                );
                            }
                        }
                    });
                });

                let rect = ui.max_rect();
                super::instruments::rail(ui, rect.bottom() + 5., -1.);
                ui.painter().line_segment(
                    [
                        egui::pos2(rect.left() - 12.0, rect.bottom() + 5.0),
                        egui::pos2(rect.right() + 12.0, rect.bottom() + 5.0),
                    ],
                    Stroke::new(1.5_f32, theme::CARTEL_CRIMSON),
                );
            });
    }

    /// Renders the bottom Orbitron brand footer with GitHub and issue-tracker links.
    fn show_footer_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("aura_footer_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                super::instruments::rail(ui, rect.top() - 7., 1.);
                ui.painter().line_segment(
                    [
                        egui::pos2(rect.left() - 14.0, rect.top() - 7.0),
                        egui::pos2(rect.right() + 14.0, rect.top() - 7.0),
                    ],
                    Stroke::new(1.5_f32, theme::CARTEL_CRIMSON),
                );

                ui.horizontal(|ui| {
                    ui.add(egui::Image::new(egui::load::SizedTexture::new(
                        self.footer_logo.id(),
                        egui::vec2(26.0, 26.0),
                    )));
                    let compact = ui.available_width() < 920.;
                    ui.label(
                        RichText::new("Adaptive Underworld Recon Array (A.U.R.A.)")
                            .family(theme::orbitron_family().clone())
                            .size(if compact { 10. } else { 14. })
                            .color(theme::BONE_WHITE)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(if compact {
                            format!("v{}", version::APP_VERSION)
                        } else {
                            format!("Standard Edition v{}", version::APP_VERSION)
                        })
                        .color(theme::HUD_AMBER)
                        .size(12.5),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("By JeffTheNerdDev96")
                            .color(theme::BONE_MUTED)
                            .size(12.5),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.hyperlink_to(
                            RichText::new("Report a bug")
                                .color(theme::CARTEL_VERMILION)
                                .size(12.5),
                            format!("{}/issues", version::REPO_URL),
                        );
                        ui.add_space(4.0);
                        ui.hyperlink_to(
                            RichText::new("GitHub")
                                .color(theme::CARTEL_VERMILION)
                                .size(12.5),
                            version::REPO_URL,
                        );
                    });
                });
            });
    }

    /// Renders the central panel containing the 10-tab navigation strip and active tab body.
    fn show_central_tabs(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_OBSIDIAN)
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ctx, |ui| {
                self.show_tab_strip(ui);
                egui::Frame::NONE
                    .fill(theme::BURNT_IRON)
                    .stroke(Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER))
                    .inner_margin(egui::Margin::same(8))
                    .corner_radius(CornerRadius {
                        nw: 0,
                        ne: 6,
                        sw: 6,
                        se: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.spacing_mut().item_spacing.y = 4.0;
                        self.show_active_tab_content(ui);
                    });
            });
    }

    /// Renders the adaptive 10-tab strip with a vermilion top accent on the active tab.
    fn show_tab_strip(&mut self, ui: &mut egui::Ui) {
        let tabs = [
            (ActiveTab::Intel, "Live Intel Radar"),
            (ActiveTab::Combat, "Combat Threat HUD"),
            (ActiveTab::DScan, "D-Scan"),
            (ActiveTab::Composition, "Composition"),
            (ActiveTab::Map, "Map"),
            (ActiveTab::Anokis, "Anokis"),
            (ActiveTab::Utilities, "Utilities"),
            (ActiveTab::Fitting, "Fitting"),
            (ActiveTab::Xmpp, "XMPP"),
            (ActiveTab::Voip, "VOIP"),
        ];

        ui.spacing_mut().item_spacing.y = 0.;
        super::instruments::tabs(ui, tabs, &mut self.active_tab);
    }

    /// Dispatches rendering to the currently selected tab module.
    fn show_active_tab_content(&mut self, ui: &mut egui::Ui) {
        match self.active_tab {
            ActiveTab::Intel => {
                intel_tab::show(
                    ui,
                    &mut self.intel_ui,
                    &mut self.intel,
                    &mut self.config,
                    &self.bus,
                );
            }
            ActiveTab::Combat => {
                combat_tab::show(ui, &mut self.combat_ui, &mut self.combat);
            }
            ActiveTab::DScan => {
                dscan_tab::show(ui, &mut self.dscan_ui, &self.bus);
            }
            ActiveTab::Composition => {
                composition_tab::show(ui, &mut self.comp_ui);
            }
            ActiveTab::Map => {
                map_tab::show(ui, &mut self.map_ui, &self.intel, &mut self.config);
            }
            ActiveTab::Anokis => {
                wormhole_tab::show(ui, &mut self.wh_ui);
            }
            ActiveTab::Utilities => {
                utilities_tab::show(ui, &mut self.util_ui, &mut self.combat, &self.bus);
            }
            ActiveTab::Fitting => {
                fitting_tab::show(ui, &mut self.fit_ui);
            }
            ActiveTab::Xmpp => {
                xmpp_tab::show(ui, &mut self.xmpp_ui, &mut self.xmpp, &self.bus);
            }
            ActiveTab::Voip => {
                voip_tab::show(ui, &mut self.voip_ui, &mut self.voip, &mut self.config);
            }
        }
    }

    /// Renders floating dismissible alert toast banners anchored to the top-right corner.
    fn show_toast_overlay(&mut self, ctx: &egui::Context) {
        if self.alerts.toasts.is_empty() {
            return;
        }
        let mut dismiss_idx: Option<usize> = None;
        egui::Area::new(egui::Id::new("aura_toast_overlay"))
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 52.0))
            .show(ctx, |ui| {
                for (idx, toast) in self.alerts.toasts.iter().enumerate() {
                    let border = if toast.is_critical {
                        theme::CARTEL_ALERT
                    } else {
                        theme::HUD_AMBER
                    };
                    egui::Frame::NONE
                        .fill(theme::VOID_PANEL)
                        .stroke(Stroke::new(1.5_f32, border))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .corner_radius(CornerRadius::same(6))
                        .show(ui, |ui| {
                            ui.set_max_width(340.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&toast.title).color(border).strong().small(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("×").clicked() {
                                            dismiss_idx = Some(idx);
                                        }
                                    },
                                );
                            });
                            ui.label(RichText::new(&toast.body).color(theme::BONE_WHITE).small());
                        });
                    ui.add_space(10.0);
                }
            });
        if let Some(idx) = dismiss_idx {
            self.alerts.toasts.remove(idx);
        }
    }

    /// Renders the A.U.R.A. Settings modal window when open.
    fn show_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.show_settings_modal {
            return;
        }
        let mut open = true;
        let mut close_after_save = false;
        theme::dialog(ctx, "A.U.R.A. Settings")
            .open(&mut open)
            .resizable(false)
            .default_width(540.)
            .default_pos(ctx.screen_rect().center() - egui::vec2(270., 205.))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("aura_settings_modal_scroll")
                    .max_height((ctx.screen_rect().height() - 115.).clamp(100., 520.))
                    .show(ui, |ui| {
                        theme::card_frame().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            theme::readout(ui, "LOGS & CHANNELS");
                            self.show_settings_intel_rows(ui, ctx);
                        });
                        self.show_settings_alert_and_display_rows(ui, ctx);
                    });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::crimson_button("Save Settings")).clicked() {
                        let _ = self.config.save();
                        close_after_save = true;
                    }
                });
            });
        if !open || close_after_save {
            self.intel.ttl_minutes = self.config.intel_ttl_minutes;
            self.intel.alert_max_hops = self.config.alert_max_hops;
            self.show_settings_modal = false;
        }
    }

    /// Renders the EVE logs directory, TTL/hops/multibox, channel filter, and keyword settings rows.
    fn show_settings_intel_rows(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal_wrapped(|ui| {
            ui.label("EVE Logs Directory:");
            ui.add(egui::TextEdit::singleline(&mut self.config.eve_logs_dir).desired_width(280.0));
            let picking = self.settings_folder_rx.is_some();
            let browse_lbl = if picking { "Picking..." } else { "Browse..." };
            if ui
                .add_enabled(!picking, theme::slate_button(browse_lbl))
                .clicked()
            {
                let (tx, rx) = bounded(1);
                let repaint_ctx = ctx.clone();
                self.settings_folder_rx = Some(rx);
                thread::spawn(move || {
                    let picked = rfd::FileDialog::new().pick_folder();
                    let _ = tx.send(picked);
                    repaint_ctx.request_repaint();
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Intel TTL (minutes):");
            ui.add(egui::DragValue::new(&mut self.config.intel_ttl_minutes).range(1..=120));
            ui.label("Alert Hops:");
            ui.add(egui::DragValue::new(&mut self.config.alert_max_hops).range(0..=20));
            ui.label("Multibox Clients:");
            ui.add(egui::DragValue::new(&mut self.config.max_multibox_clients).range(1..=32));
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Channel Filter:");
            egui::ComboBox::from_id_salt("settings_ch_filter")
                .selected_text(self.config.channel_filter_mode.label())
                .width(230.0)
                .show_ui(ui, |ui| {
                    for m in ChannelFilterMode::ALL {
                        ui.selectable_value(&mut self.config.channel_filter_mode, m, m.label());
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Character:");
            ui.add(
                egui::TextEdit::singleline(&mut self.config.monitored_character)
                    .desired_width(230.0),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Custom Keywords:");
            ui.add(
                egui::TextEdit::singleline(&mut self.config.custom_intel_channels)
                    .desired_width(340.0),
            );
        });
    }

    /// Renders alert thresholds, notification toggles, UI scaling, chime volume, and VoIP PTT key rows.
    fn show_settings_alert_and_display_rows(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        theme::card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            theme::readout(ui, "ALERTS & FILTERS");
            ui.horizontal_wrapped(|ui| {
                ui.label("Alert Min Level:");
                egui::ComboBox::from_id_salt("settings_alert_min")
                    .selected_text(&self.config.alert_min_level)
                    .width(100.0)
                    .show_ui(ui, |ui| {
                        for lvl in ["LOW", "ELEVATED", "HIGH", "CRITICAL"] {
                            ui.selectable_value(
                                &mut self.config.alert_min_level,
                                lvl.to_string(),
                                lvl,
                            );
                        }
                    });
                ui.label("Debounce (s):");
                ui.add(egui::DragValue::new(&mut self.config.alert_debounce_sec).range(0..=120));
                ui.checkbox(&mut self.config.feed_in_range_only, "In-Range Only");
                ui.checkbox(&mut self.config.feed_hide_system_clears, "Hide CLR");
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.config.alert_sound_enabled, "Audio Alert Chimes");
                ui.checkbox(
                    &mut self.config.desktop_alerts_enabled,
                    "Desktop Notifications",
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Alert Volume:");
                ui.add(egui::Slider::new(&mut self.config.alert_volume_pct, 0..=100).suffix("%"));
                if ui.add(theme::slate_button("Test Chime")).clicked() {
                    crate::core::alerts::play_alert_tone(
                        AlertTone::IntelWarning,
                        self.config.alert_volume_pct,
                    );
                }
            });
        });
        theme::card_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            theme::readout(ui, "DISPLAY & PUSH TO TALK");
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.config.auto_ui_scale, "Auto-Scale to Window")
                    .on_hover_text(
                        "Automatically scale the UI proportionally to the window dimensions",
                    );
                ui.add_space(8.);
                ui.separator();
                ui.add_space(8.);
                ui.label("UI Scale:");
                ui.add(
                    egui::Slider::new(&mut self.config.ui_scale, 0.75..=1.75)
                        .step_by(0.05)
                        .suffix("x"),
                );
                ui.label(
                    RichText::new(format!("({:.0}%)", ctx.zoom_factor() * 100.0))
                        .color(theme::BONE_MUTED)
                        .small(),
                );
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Global VOIP PTT Key:");
                egui::ComboBox::from_id_salt("settings_ptt_key")
                    .selected_text(&self.config.voip_ptt_key)
                    .width(160.0)
                    .show_ui(ui, |ui| {
                        for &k in PTT_KEY_OPTIONS {
                            ui.selectable_value(&mut self.config.voip_ptt_key, k.to_string(), k);
                        }
                    });
            });
        });
    }

    /// Renders the About & Credits modal window when open.
    fn show_credits_modal(&mut self, ctx: &egui::Context) {
        if !self.show_credits_modal {
            return;
        }
        let mut open = true;
        theme::dialog(ctx,"About & Credits — A.U.R.A.")
            .open(&mut open)
            .resizable(true)
            .default_size([520.0, 420.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        RichText::new(version::APP_FULL_NAME)
                            .family(theme::orbitron_family().clone())
                            .color(theme::HUD_AMBER)
                            .strong()
                            .size(16.0),
                    );
                    ui.label(format!(
                        "Standard Edition v{}  |  100% Pure Rust  |  License: {}",
                        version::APP_VERSION,
                        version::LICENSE_ID
                    ));
                    ui.separator();
                    ui.label("Adaptive Underworld Recon Array is an unofficial, offline-first EVE Online tactical companion built in 100% Pure Rust with zero ESI calls, zero cloud telemetry, and zero AI/LLM dependencies.");
                    ui.add_space(8.0);
                    theme::readout(ui,"Community Inspirations & Data Sources");
                    ui.label("• Tactical & Fitting Inspiration: RIFT, PYFA, dscan.info, Tripwire, Pathfinder, Wanderer");
                    ui.label("• Map & Static Data Export (SDE): CCP Games SDE & Fuzzwork Enterprises");
                    ui.label("• Communications Specifications: XMPP Standards Foundation (RFC 6120/6121, XEP-0045/0048/0199/0280) & The Mumble Project (Protobuf + Opus)");
                    ui.label("• Typography: Orbitron Display Font (SIL Open Font License 1.1)");
                    ui.add_space(8.0);
                    theme::readout(ui,"Rust Ecosystem Crates");
                    ui.label("• GUI & Rendering: eframe / egui / rfd");
                    ui.label("• Serialization & Data: pure-Rust binary SDE / serde / serde_json / regex / chrono / directories");
                    ui.label("• Concurrency & Networking: crossbeam-channel / native-tls / zeroize");
                    ui.label("• Audio & Voice: cpal / rusty-opus (pure-Rust Opus VoIP codec)");
                    ui.add_space(8.0);
                    theme::readout(ui,"Legal & Trademark Notice");
                    ui.label("EVE Online, the EVE logo, and all associated logos, designs, artwork, and game mechanics are intellectual property of Fenris Creations / CCP Games. A.U.R.A. is an unofficial, fan-made open-source tool with zero affiliation or endorsement.");
                });
            });
        if !open {
            self.show_credits_modal = false;
        }
    }
    /// Synchronizes `egui` zoom factor with the current logical window size and user scale.
    fn update_responsive_zoom(&mut self, ctx: &egui::Context) {
        let (screen_size, minimized) = ctx.input(|i| {
            (
                i.screen_rect().size(),
                i.viewport().minimized.unwrap_or(false),
            )
        });
        if minimized || screen_size.x <= 1.0 || screen_size.y <= 1.0 {
            return;
        }
        let current_zoom = ctx.zoom_factor().max(0.1);
        // Multiply by current zoom to recover the zoom-independent OS logical window size.
        let logical_size = screen_size * current_zoom;
        let target_zoom = compute_responsive_zoom(
            logical_size.x,
            logical_size.y,
            self.config.ui_scale,
            self.config.auto_ui_scale,
        );
        if (current_zoom - target_zoom).abs() > 0.005 {
            ctx.set_zoom_factor(target_zoom);
            self.zoom_sync_pending = true;
        } else if self.zoom_sync_pending {
            self.zoom_sync_pending = false;
            ctx.request_repaint();
        }
    }

    /// Schedules bounded background repaints for intel expiry, VoIP level meters, and toast TTLs.
    fn schedule_periodic_repaints(&self, ctx: &egui::Context) {
        if !self.intel.active_threats.is_empty() || !self.intel.reports.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        if self.voip.state == VoipConnectionState::Connected && self.active_tab == ActiveTab::Voip {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if !self.alerts.toasts.is_empty() {
            let ttl = Duration::from_secs(8);
            let min_remaining = self
                .alerts
                .toasts
                .iter()
                .map(|t| ttl.saturating_sub(t.created_at.elapsed()))
                .min()
                .unwrap_or(Duration::from_millis(50));
            ctx.request_repaint_after(min_remaining.max(Duration::from_millis(50)));
        }
    }
}

impl eframe::App for AuraApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Clean teardown: stop PTT poller & background log worker with bounded joins,
        // delete any active OS tray icon, disconnect live comms sessions (wiping
        // volatile credentials), and flush settings.
        if let Some(ptt) = self.ptt_poller.take() {
            ptt.stop_and_join();
        }
        if let Some(worker) = self.log_worker.take() {
            worker.shutdown_and_join();
        }
        crate::core::alerts::shutdown();
        self.xmpp.disconnect();
        self.voip.disconnect();
        let _ = self.config.save();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_pacer.pace();
        self.update_responsive_zoom(ctx);
        self.poll_subsystems(ctx);

        self.show_header_bar(ctx);
        self.show_footer_bar(ctx);
        self.show_central_tabs(ctx);
        self.show_toast_overlay(ctx);
        self.show_settings_modal(ctx);
        self.show_credits_modal(ctx);

        // React immediately to UI actions that enabled monitoring or changed PTT config this frame.
        self.sync_log_worker(ctx);
        self.sync_ptt_poller(ctx);

        self.schedule_periodic_repaints(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_system_header_text_highsec() {
        assert_eq!(
            current_system_header_text("Jita"),
            "Current System: Jita 0.9 High Sec"
        );
    }

    #[test]
    fn current_system_header_text_nullsec() {
        assert_eq!(
            current_system_header_text("1DQ1-A"),
            "Current System: 1DQ1-A -0.4 Null Sec"
        );
    }

    #[test]
    fn current_system_header_text_j_system() {
        assert_eq!(
            current_system_header_text("J222222"),
            "Current System: J222222 -1.0 Anokis"
        );
    }

    #[test]
    fn current_system_header_text_thera() {
        assert_eq!(
            current_system_header_text("Thera"),
            "Current System: Thera: -1.0 Anokis"
        );
    }

    #[test]
    fn current_system_header_text_empty() {
        assert_eq!(current_system_header_text(""), "Current System: Unknown");
    }

    #[test]
    fn frame_pacer_caps_burst_at_144_hz() {
        let mut pacer = FramePacer::new(MIN_FRAME_INTERVAL);
        let frames = 12_u32;
        let start = Instant::now();
        for _ in 0..frames {
            pacer.pace();
        }
        let elapsed = start.elapsed();
        let min_expected = MIN_FRAME_INTERVAL * (frames - 1);
        assert!(
            elapsed >= min_expected.saturating_sub(Duration::from_millis(2)),
            "12 paced frames completed too fast: {elapsed:?} < {min_expected:?}"
        );
        // Guard against coarse 15.6 ms OS timer overshoot (11 * 15.6 ms ≈ 172 ms).
        assert!(
            elapsed < Duration::from_millis(150),
            "12 paced frames overshot 144 Hz target excessively: {elapsed:?}"
        );
    }

    #[test]
    fn frame_pacer_zero_delay_when_idle() {
        let mut pacer = FramePacer::new(MIN_FRAME_INTERVAL);
        pacer.pace();
        std::thread::sleep(MIN_FRAME_INTERVAL + Duration::from_millis(4));
        let start = Instant::now();
        pacer.pace();
        assert!(
            start.elapsed() < Duration::from_millis(2),
            "idle wake-up should not sleep"
        );
    }
}
