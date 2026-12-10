// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Main Desktop Application Shell:
// - Top status pill bar (System · Region · Hull · Edition) + Settings / Credits
// - Connected 10-tab strip with crimson top accent bar
// - Burnt-iron framed central content pane
// - Bottom Orbitron brand footer with GitHub / issue links

use crate::core::alerts::{
    AlertManager, AlertRequest, AlertTone, PTT_KEY_OPTIONS, is_global_ptt_key_pressed,
};
use crate::core::config::{AppConfig, ChannelFilterMode};
use crate::core::events::{AppEvent, EventBus};
use crate::core::version;
use crate::subsystems::combat::{CombatLogTailer, CombatPollBatch, CombatService};
use crate::subsystems::fleet_comp::evaluate_matchup;
use crate::subsystems::intel::{
    IntelLogTailer, IntelPollBatch, IntelPollParams, IntelService, ThreatLevel,
};
use crate::subsystems::map::eve_map;
use crate::subsystems::voip_mumble::{VoipConnectionState, VoipService};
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
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use egui::{CornerRadius, FontFamily, RichText, Stroke};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

/// Reference window dimensions (in OS logical points) that the UI layout is designed around.
pub const BASE_WINDOW_WIDTH: f32 = 1360.0;
pub const BASE_WINDOW_HEIGHT: f32 = 840.0;
const MIN_WINDOW_SCALE: f32 = 0.55;
const MAX_WINDOW_SCALE: f32 = 1.85;
const MIN_EFFECTIVE_ZOOM: f32 = 0.55;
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

enum LogWorkerCmd {
    UpdateConfig(LogWorkerConfig),
    Shutdown,
}

enum LogWorkerMsg {
    Intel(IntelPollBatch),
    Combat(CombatPollBatch),
}

fn spawn_log_monitor_worker(
    initial_cfg: LogWorkerConfig,
) -> (Sender<LogWorkerCmd>, Receiver<LogWorkerMsg>) {
    let (cmd_tx, cmd_rx) = unbounded::<LogWorkerCmd>();
    let (ev_tx, ev_rx) = unbounded::<LogWorkerMsg>();

    thread::spawn(move || {
        let mut cfg = initial_cfg;
        let mut intel_tailer = IntelLogTailer::new();
        let mut combat_tailer = CombatLogTailer::new();

        loop {
            match cmd_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(LogWorkerCmd::UpdateConfig(new_cfg)) => {
                    cfg = new_cfg;
                    while let Ok(cmd) = cmd_rx.try_recv() {
                        match cmd {
                            LogWorkerCmd::UpdateConfig(c) => cfg = c,
                            LogWorkerCmd::Shutdown => return,
                        }
                    }
                }
                Ok(LogWorkerCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }

            if cfg.intel_active {
                let batch = intel_tailer.poll(IntelPollParams {
                    chatlogs_dir: &cfg.chatlogs_dir,
                    gamelogs_dir: &cfg.gamelogs_dir,
                    allowed_channels: &cfg.allowed_channels,
                    allow_local_as_intel: cfg.allow_local_intel,
                    monitored_character: &cfg.monitored_character,
                    max_multibox_clients: cfg.max_multibox_clients,
                    pilot_system: &cfg.pilot_system,
                });
                if ev_tx.send(LogWorkerMsg::Intel(batch)).is_err() {
                    return;
                }
            }

            if cfg.combat_active {
                let batch = combat_tailer.poll(
                    &cfg.gamelogs_dir,
                    &cfg.monitored_character,
                    cfg.max_multibox_clients,
                );
                if ev_tx.send(LogWorkerMsg::Combat(batch)).is_err() {
                    return;
                }
            }
        }
    });

    (cmd_tx, ev_rx)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Intel,
    Combat,
    DScan,
    Composition,
    Map,
    Anokis,
    Utilities,
    Fitting,
    Xmpp,
    Voip,
}

pub struct AuraApp {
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
    last_poll: Instant,
    log_cmd_tx: Sender<LogWorkerCmd>,
    log_ev_rx: Receiver<LogWorkerMsg>,
    last_log_worker_cfg: LogWorkerConfig,
    cached_header_sys: String,
    cached_header_hull: String,
    cached_header_text: String,
    zoom_sync_pending: bool,
}

impl AuraApp {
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

    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_angel_cartel_theme(&cc.egui_ctx);
        let config = AppConfig::load();
        let intel = IntelService::new(
            &config.current_system,
            config.intel_ttl_minutes,
            config.alert_max_hops,
        );
        let mut map_ui = MapTabState::default();
        map_ui.hydrate_from_config(&config);

        let mut xmpp = XmppService::new();
        xmpp.set_client_identity(&config.xmpp_resource, &config.xmpp_nickname);

        let mut voip = VoipService::new();
        voip.set_volumes(config.voip_input_gain_pct, config.voip_output_gain_pct);
        voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);

        let combat = CombatService::new();
        let initial_log_cfg = Self::build_log_worker_config(&config, &intel, &combat);
        let (log_cmd_tx, log_ev_rx) = spawn_log_monitor_worker(initial_log_cfg.clone());

        Self {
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
            last_poll: Instant::now(),
            log_cmd_tx,
            log_ev_rx,
            last_log_worker_cfg: initial_log_cfg,
            cached_header_sys: String::new(),
            cached_header_hull: String::new(),
            cached_header_text: String::new(),
            zoom_sync_pending: false,
        }
    }

    fn poll_subsystems(&mut self) {
        self.alerts.prune_expired_toasts();

        // Poll global Push-to-Talk key even when on another tab or while EVE has focus
        if self.voip.state == VoipConnectionState::Connected
            && self.active_tab != ActiveTab::Voip
            && self.config.voip_tx_mode == crate::core::config::VoipTxMode::Ptt
        {
            let held = is_global_ptt_key_pressed(&self.config.voip_ptt_key);
            if held != self.voip.ptt_active {
                self.voip.set_ptt_active(held);
            }
        }

        if self.last_poll.elapsed() >= Duration::from_millis(250) {
            self.last_poll = Instant::now();
            let _ = self.intel.expire_old_threats();

            // Push any config/monitoring changes to the background log worker thread
            let cur_log_cfg =
                Self::build_log_worker_config(&self.config, &self.intel, &self.combat);
            if cur_log_cfg != self.last_log_worker_cfg {
                let _ = self
                    .log_cmd_tx
                    .send(LogWorkerCmd::UpdateConfig(cur_log_cfg.clone()));
                self.last_log_worker_cfg = cur_log_cfg;
            }

            // Drain non-blocking log batches produced on the background I/O thread
            let min_lvl = match self.config.alert_min_level.to_ascii_uppercase().as_str() {
                "LOW" => ThreatLevel::Low,
                "HIGH" => ThreatLevel::High,
                "CRITICAL" => ThreatLevel::Critical,
                _ => ThreatLevel::Elevated,
            };
            while let Ok(msg) = self.log_ev_rx.try_recv() {
                match msg {
                    LogWorkerMsg::Intel(batch) => {
                        let (new_loc, new_intel) = self.intel.apply_poll_batch(batch);
                        if let Some(loc) = new_loc {
                            self.config.current_system = loc.clone();
                            self.map_ui
                                .focus_system_with_bridges(&loc, &self.config.ansiblex_bridges);
                            if self.wh_ui.auto_track_local {
                                let next_id = self
                                    .wh_ui
                                    .chain
                                    .track_pilot_jump(&loc, self.wh_ui.selected_node_id);
                                self.wh_ui.selected_node_id = next_id;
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
                                let tone = if rep.threat_level >= ThreatLevel::High || rep.has_cyno
                                {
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

            // Trigger XMPP broadcast ping alerts for CTA / StratOp / Formup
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

            self.voip.poll();
        }

        for ev in self.bus.drain() {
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
                    self.active_tab = ActiveTab::Composition;
                }
                AppEvent::PilotLocationChanged { system_name, .. } => {
                    self.intel.pilot_system = system_name.clone();
                    self.map_ui
                        .focus_system_with_bridges(&system_name, &self.config.ansiblex_bridges);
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
                AppEvent::FittingCalculated {
                    ship_name,
                    fit_name,
                    ..
                } => {
                    if !ship_name.is_empty() {
                        self.cached_header_hull = format!("{} ({})", ship_name, fit_name);
                        self.cached_header_text.clear();
                    }
                }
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
    }

    fn header_telemetry_text(&mut self) -> &str {
        let hull = if self.fit_ui.fit.hull.is_empty() {
            "Unspecified"
        } else {
            &self.fit_ui.fit.hull
        };
        if self.cached_header_text.is_empty()
            || self.cached_header_sys != self.intel.pilot_system
            || self.cached_header_hull != hull
        {
            self.cached_header_sys = self.intel.pilot_system.clone();
            self.cached_header_hull = hull.to_string();
            let sys_info = eve_map()
                .lookup_system(&self.intel.pilot_system)
                .map(|(_, s)| format!("{} {:.1} · {}", s.name, s.security, s.region))
                .unwrap_or_else(|| self.intel.pilot_system.clone());
            self.cached_header_text = format!(
                "System: {}  ·  Hull: {}  ·  Standard Edition v{} (Offline-First · No ESI · No AI)",
                sys_info,
                hull,
                version::APP_VERSION
            );
        }
        &self.cached_header_text
    }
}

impl AuraApp {
    fn show_header_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("aura_header_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let pill_width = (ui.available_width() - 196.0).max(120.0);
                    egui::Frame::NONE
                        .fill(theme::BURNT_IRON)
                        .stroke(Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER))
                        .inner_margin(egui::Margin::symmetric(14, 6))
                        .corner_radius(CornerRadius::same(14))
                        .show(ui, |ui| {
                            ui.set_min_width(pill_width);
                            ui.set_max_width(pill_width);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(self.header_telemetry_text())
                                        .color(theme::BONE_IVORY)
                                        .size(12.0),
                                )
                                .truncate(),
                            );
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let credits_btn = egui::Button::new(
                            RichText::new("Credits")
                                .family(FontFamily::Name("Orbitron".into()))
                                .size(11.5)
                                .color(theme::BONE_WHITE)
                                .strong(),
                        )
                        .fill(theme::VOID_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                        .min_size(egui::vec2(82.0, 28.0));
                        if ui.add(credits_btn).clicked() {
                            self.show_credits_modal = true;
                        }

                        let settings_btn = egui::Button::new(
                            RichText::new("Settings")
                                .family(FontFamily::Name("Orbitron".into()))
                                .size(11.5)
                                .color(theme::BONE_WHITE)
                                .strong(),
                        )
                        .fill(theme::VOID_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                        .min_size(egui::vec2(86.0, 28.0));
                        if ui.add(settings_btn).clicked() {
                            self.show_settings_modal = true;
                        }
                    });
                });

                let rect = ui.max_rect();
                ui.painter().line_segment(
                    [
                        egui::pos2(rect.left() - 12.0, rect.bottom() + 7.0),
                        egui::pos2(rect.right() + 12.0, rect.bottom() + 7.0),
                    ],
                    Stroke::new(1.5_f32, theme::CARTEL_CRIMSON),
                );
            });
    }

    fn show_footer_bar(ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("aura_footer_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_GRAY)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                ui.painter().line_segment(
                    [
                        egui::pos2(rect.left() - 14.0, rect.top() - 7.0),
                        egui::pos2(rect.right() + 14.0, rect.top() - 7.0),
                    ],
                    Stroke::new(1.5_f32, theme::CARTEL_CRIMSON),
                );

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("┃")
                            .color(theme::CARTEL_VERMILION)
                            .size(16.0)
                            .strong(),
                    );
                    ui.label(
                        RichText::new("Adaptive Underworld Recon Array (A.U.R.A.)")
                            .family(FontFamily::Name("Orbitron".into()))
                            .size(13.5)
                            .color(theme::BONE_WHITE)
                            .strong(),
                    );
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("By JeffTheNerdDev96")
                            .color(theme::BONE_MUTED)
                            .size(11.5),
                    );

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.hyperlink_to(
                            RichText::new("Report a bug")
                                .color(theme::CARTEL_VERMILION)
                                .size(11.5),
                            format!("{}/issues", version::REPO_URL),
                        );
                        ui.add_space(10.0);
                        ui.hyperlink_to(
                            RichText::new("GitHub")
                                .color(theme::CARTEL_VERMILION)
                                .size(11.5),
                            version::REPO_URL,
                        );
                    });
                });
            });
    }

    fn show_central_tabs(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::VOID_OBSIDIAN)
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ctx, |ui| {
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

                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::horizontal()
                    .id_salt("aura_main_tabs_scroll")
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (tab, label) in tabs {
                                let selected = self.active_tab == tab;
                                let fill = if selected {
                                    theme::BURNT_IRON
                                } else {
                                    theme::BURNT_IRON_DARK
                                };
                                let stroke = if selected {
                                    Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER)
                                } else {
                                    Stroke::new(1.0_f32, theme::GRAPHITE)
                                };
                                let text_col = if selected {
                                    theme::BONE_WHITE
                                } else {
                                    theme::BONE_IVORY
                                };
                                let btn = egui::Button::new(
                                    RichText::new(label).color(text_col).size(12.5).strong(),
                                )
                                .fill(fill)
                                .stroke(stroke)
                                .corner_radius(CornerRadius {
                                    nw: 6,
                                    ne: 6,
                                    sw: 0,
                                    se: 0,
                                })
                                .min_size(egui::vec2(64.0, 32.0));
                                let resp = ui.add(btn);
                                if selected {
                                    let r = resp.rect;
                                    ui.painter().line_segment(
                                        [
                                            egui::pos2(r.left() + 3.0, r.top() + 1.0),
                                            egui::pos2(r.right() - 3.0, r.top() + 1.0),
                                        ],
                                        Stroke::new(2.5_f32, theme::CARTEL_VERMILION),
                                    );
                                }
                                if resp.clicked() {
                                    self.active_tab = tab;
                                }
                            }
                        });
                    });

                egui::Frame::NONE
                    .fill(theme::BURNT_IRON)
                    .stroke(Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER))
                    .inner_margin(egui::Margin::same(12))
                    .corner_radius(CornerRadius {
                        nw: 0,
                        ne: 6,
                        sw: 6,
                        se: 6,
                    })
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ui.spacing_mut().item_spacing.y = 6.0;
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
                                utilities_tab::show(
                                    ui,
                                    &mut self.util_ui,
                                    &mut self.combat,
                                    &self.bus,
                                );
                            }
                            ActiveTab::Fitting => {
                                fitting_tab::show(ui, &mut self.fit_ui);
                            }
                            ActiveTab::Xmpp => {
                                xmpp_tab::show(ui, &mut self.xmpp_ui, &mut self.xmpp, &self.bus);
                            }
                            ActiveTab::Voip => {
                                voip_tab::show(
                                    ui,
                                    &mut self.voip_ui,
                                    &mut self.voip,
                                    &mut self.config,
                                );
                            }
                        }
                    });
            });
    }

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
                    ui.add_space(4.0);
                }
            });
        if let Some(idx) = dismiss_idx {
            self.alerts.toasts.remove(idx);
        }
    }

    fn show_settings_modal(&mut self, ctx: &egui::Context) {
        if !self.show_settings_modal {
            return;
        }
        let mut open = true;
        let mut close_after_save = false;
        egui::Window::new("A.U.R.A. Settings")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("EVE Logs Directory:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.config.eve_logs_dir)
                            .desired_width(280.0),
                    );
                    if ui.add(theme::slate_button("Browse...")).clicked()
                        && let Some(dir) = rfd::FileDialog::new().pick_folder()
                    {
                        self.config.eve_logs_dir = dir.to_string_lossy().into_owned();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Intel TTL (minutes):");
                    ui.add(egui::DragValue::new(&mut self.config.intel_ttl_minutes).range(1..=120));
                    ui.label("Alert Hops:");
                    ui.add(egui::DragValue::new(&mut self.config.alert_max_hops).range(1..=15));
                    ui.label("Multibox Clients:");
                    ui.add(
                        egui::DragValue::new(&mut self.config.max_multibox_clients).range(1..=32),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Channel Filter:");
                    egui::ComboBox::from_id_salt("settings_ch_filter")
                        .selected_text(self.config.channel_filter_mode.label())
                        .width(230.0)
                        .show_ui(ui, |ui| {
                            for m in ChannelFilterMode::ALL {
                                ui.selectable_value(
                                    &mut self.config.channel_filter_mode,
                                    m,
                                    m.label(),
                                );
                            }
                        });
                    ui.label("Character:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.config.monitored_character)
                            .desired_width(110.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Custom Keywords:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.config.custom_intel_channels)
                            .desired_width(340.0),
                    );
                });
                ui.horizontal(|ui| {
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
                    ui.add(
                        egui::DragValue::new(&mut self.config.alert_debounce_sec).range(0..=120),
                    );
                    ui.checkbox(&mut self.config.feed_in_range_only, "In-Range Only");
                    ui.checkbox(&mut self.config.feed_hide_system_clears, "Hide CLR");
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.config.alert_sound_enabled, "Audio Alert Chimes");
                    ui.checkbox(
                        &mut self.config.desktop_alerts_enabled,
                        "Desktop Notifications",
                    );
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.config.auto_ui_scale, "Auto-Scale to Window")
                        .on_hover_text(
                            "Automatically scale the UI proportionally to the window dimensions",
                        );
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
                ui.horizontal(|ui| {
                    ui.label("Alert Volume:");
                    ui.add(
                        egui::Slider::new(&mut self.config.alert_volume_pct, 0..=100).suffix("%"),
                    );
                    if ui.add(theme::slate_button("Test Chime")).clicked() {
                        crate::core::alerts::play_alert_tone(
                            AlertTone::IntelWarning,
                            self.config.alert_volume_pct,
                        );
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Global VOIP PTT Key:");
                    egui::ComboBox::from_id_salt("settings_ptt_key")
                        .selected_text(&self.config.voip_ptt_key)
                        .width(160.0)
                        .show_ui(ui, |ui| {
                            for &k in PTT_KEY_OPTIONS {
                                ui.selectable_value(
                                    &mut self.config.voip_ptt_key,
                                    k.to_string(),
                                    k,
                                );
                            }
                        });
                });
                ui.add_space(6.0);
                if ui.add(theme::crimson_button("Save Settings")).clicked() {
                    self.intel.ttl_minutes = self.config.intel_ttl_minutes;
                    self.intel.alert_max_hops = self.config.alert_max_hops;
                    let _ = self.config.save();
                    close_after_save = true;
                }
            });
        if !open || close_after_save {
            self.show_settings_modal = false;
        }
    }

    fn show_credits_modal(&mut self, ctx: &egui::Context) {
        if !self.show_credits_modal {
            return;
        }
        let mut open = true;
        egui::Window::new("About & Credits — A.U.R.A.")
            .open(&mut open)
            .resizable(true)
            .default_size([520.0, 420.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        RichText::new(version::APP_FULL_NAME)
                            .family(FontFamily::Name("Orbitron".into()))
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
                    ui.label(RichText::new("Community Inspirations & Data Sources").color(theme::HUD_AMBER).strong());
                    ui.label("• Tactical & Fitting Inspiration: RIFT, PYFA, dscan.info, Tripwire, Pathfinder, Wanderer");
                    ui.label("• Map & Static Data Export (SDE): CCP Games SDE & Fuzzwork Enterprises");
                    ui.label("• Communications Specifications: XMPP Standards Foundation (RFC 6120/6121, XEP-0045/0048/0199/0280) & The Mumble Project (Protobuf + Opus)");
                    ui.label("• Typography: Orbitron Display Font (SIL Open Font License 1.1)");
                    ui.add_space(8.0);
                    ui.label(RichText::new("Rust Ecosystem Crates").color(theme::HUD_AMBER).strong());
                    ui.label("• GUI & Rendering: eframe / egui / egui_extras / image / rfd");
                    ui.label("• Serialization & Data: serde / serde_json / regex / chrono / directories");
                    ui.label("• Concurrency & Networking: crossbeam-channel / native-tls / zeroize");
                    ui.label("• Audio & Voice: cpal / rusty-opus (pure-Rust Opus VoIP codec)");
                    ui.add_space(8.0);
                    ui.label(RichText::new("Legal & Trademark Notice").color(theme::HUD_AMBER).strong());
                    ui.label("EVE Online, the EVE logo, and all associated logos, designs, artwork, and game mechanics are intellectual property of Fenris Creations / CCP Games. A.U.R.A. is an unofficial, fan-made open-source tool with zero affiliation or endorsement.");
                });
            });
        if !open {
            self.show_credits_modal = false;
        }
    }
}

impl eframe::App for AuraApp {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Clean teardown: stop background log worker, disconnect live comms sessions
        // (wiping volatile credentials), stop audio capture/playback streams, and flush settings.
        let _ = self.log_cmd_tx.send(LogWorkerCmd::Shutdown);
        self.xmpp.disconnect();
        self.voip.disconnect();
        let _ = self.config.save();
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (screen_size, minimized) = ctx.input(|i| {
            (
                i.screen_rect().size(),
                i.viewport().minimized.unwrap_or(false),
            )
        });
        if !minimized && screen_size.x > 1.0 && screen_size.y > 1.0 {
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
        self.poll_subsystems();

        if self.intel.monitoring_active
            || self.combat.monitoring_active
            || self.xmpp.state != crate::subsystems::xmpp_chat::XmppConnectionState::Disconnected
            || self.voip.state != crate::subsystems::voip_mumble::VoipConnectionState::Disconnected
        {
            ctx.request_repaint_after(Duration::from_millis(250));
        }

        self.show_header_bar(ctx);
        Self::show_footer_bar(ctx);
        self.show_central_tabs(ctx);
        self.show_toast_overlay(ctx);
        self.show_settings_modal(ctx);
        self.show_credits_modal(ctx);
    }
}
