// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 1: Live Intel Radar & Radar Options Modal

use crate::core::config::{AppConfig, ChannelFilterMode};
use crate::core::events::{AppEvent, EventBus};
use crate::core::fast_hash::FxHasher;
use crate::subsystems::intel::{IntelService, ThreatLevel, parse_intel_line};
use crate::subsystems::map::eve_map;
use crate::ui::theme;
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Color32, RichText, ScrollArea, Stroke};
use std::fmt::Write as _;
use std::hash::Hasher;
use std::thread;

const INTEL_CARD_HEIGHT: f32 = 68.0;
const INTEL_ROW_STRIDE: f32 = 74.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntelFeedFilter {
    AllActivity,
    LowAndUp,
    ElevatedAndUp,
    HighAndCritical,
    CriticalOnly,
}

impl IntelFeedFilter {
    fn label(&self) -> &'static str {
        match self {
            IntelFeedFilter::AllActivity => "All Activity",
            IntelFeedFilter::LowAndUp => "LOW & Above",
            IntelFeedFilter::ElevatedAndUp => "ELEVATED & Above",
            IntelFeedFilter::HighAndCritical => "HIGH & CRITICAL",
            IntelFeedFilter::CriticalOnly => "CRITICAL Only",
        }
    }

    fn matches(&self, t: ThreatLevel) -> bool {
        match self {
            IntelFeedFilter::AllActivity => true,
            IntelFeedFilter::LowAndUp => t >= ThreatLevel::Low,
            IntelFeedFilter::ElevatedAndUp => t >= ThreatLevel::Elevated,
            IntelFeedFilter::HighAndCritical => t >= ThreatLevel::High,
            IntelFeedFilter::CriticalOnly => t == ThreatLevel::Critical,
        }
    }
}

#[derive(PartialEq, Eq)]
struct SubheaderCacheKey {
    channel_filter_mode: ChannelFilterMode,
    monitored_character: String,
    max_multibox_clients: usize,
    tailed_channels_hash: u64,
    pilot_system: String,
    alert_max_hops: usize,
    feed_in_range_only: bool,
    feed_hide_system_clears: bool,
    desktop_alerts_enabled: bool,
}

#[derive(PartialEq, Eq)]
struct FeedCacheKey {
    intel_revision: u64,
    feed_filter: IntelFeedFilter,
    feed_in_range_only: bool,
    feed_hide_system_clears: bool,
    pilot_location_known: bool,
    alert_max_hops: usize,
}

struct CachedIntelCard {
    time_badge: String,
    system_name: String,
    system_upper: String,
    meta_suffix: String,
    hostiles_line: String,
    message_line: String,
    raw_message: String,
    border_col: Color32,
    bg_col: Color32,
    badge_col: Color32,
    body_col: Color32,
}

pub struct IntelTabState {
    pub feed_filter: IntelFeedFilter,
    pub show_radar_options: bool,
    pub manual_input: String,
    cached_pilot_system: String,
    cached_region_sec_label: String,
    cached_subheader_key: Option<SubheaderCacheKey>,
    cached_subheader_line1: String,
    cached_subheader_line2: String,
    cached_feed_key: Option<FeedCacheKey>,
    cached_filtered_indices: Vec<usize>,
    cached_cards: Vec<CachedIntelCard>,
    folder_picker_rx: Option<Receiver<Option<String>>>,
}

impl Default for IntelTabState {
    fn default() -> Self {
        Self {
            feed_filter: IntelFeedFilter::AllActivity,
            show_radar_options: false,
            manual_input: String::new(),
            cached_pilot_system: String::new(),
            cached_region_sec_label: String::new(),
            cached_subheader_key: None,
            cached_subheader_line1: String::new(),
            cached_subheader_line2: String::new(),
            cached_feed_key: None,
            cached_filtered_indices: Vec::new(),
            cached_cards: Vec::new(),
            folder_picker_rx: None,
        }
    }
}

fn hash_str_slice(items: &[String]) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(items.len());
    for s in items {
        h.write_usize(s.len());
        h.write(s.as_bytes());
    }
    h.finish()
}

fn threat_colors(t: ThreatLevel) -> (Color32, Color32, Color32) {
    match t {
        ThreatLevel::Clear => (
            theme::STATUS_ONLINE,
            Color32::from_rgb(0x10, 0x24, 0x1B),
            theme::STATUS_ONLINE,
        ),
        ThreatLevel::Low => (
            theme::HUD_CYAN,
            Color32::from_rgb(0x10, 0x1D, 0x26),
            theme::HUD_CYAN,
        ),
        ThreatLevel::Elevated => (
            Color32::from_rgb(0xD4, 0xAF, 0x17),
            Color32::from_rgb(0x26, 0x20, 0x0A),
            theme::HUD_AMBER,
        ),
        ThreatLevel::High => (
            Color32::from_rgb(0xEA, 0x58, 0x0C),
            Color32::from_rgb(0x2B, 0x16, 0x0B),
            Color32::from_rgb(0xFB, 0x92, 0x3C),
        ),
        ThreatLevel::Critical => (
            theme::CARTEL_ALERT,
            Color32::from_rgb(0x2E, 0x10, 0x10),
            theme::CARTEL_ALERT,
        ),
    }
}

fn refresh_subheader_cache(state: &mut IntelTabState, intel: &IntelService, config: &AppConfig) {
    if state.cached_pilot_system != intel.pilot_system || state.cached_region_sec_label.is_empty() {
        state.cached_pilot_system = intel.pilot_system.clone();
        state.cached_region_sec_label = eve_map()
            .lookup_system_view(&intel.pilot_system)
            .map(|(_, s)| format!("{} ({:.1}) · {}", s.name, s.security, s.region))
            .unwrap_or_else(|| intel.pilot_system.clone());
    }

    let tailed_hash = hash_str_slice(&intel.active_tailed_channels);
    let key_matches = state.cached_subheader_key.as_ref().is_some_and(|k| {
        k.channel_filter_mode == config.channel_filter_mode
            && k.monitored_character == config.monitored_character
            && k.max_multibox_clients == config.max_multibox_clients
            && k.tailed_channels_hash == tailed_hash
            && k.pilot_system == intel.pilot_system
            && k.alert_max_hops == intel.alert_max_hops
            && k.feed_in_range_only == config.feed_in_range_only
            && k.feed_hide_system_clears == config.feed_hide_system_clears
            && k.desktop_alerts_enabled == config.desktop_alerts_enabled
    });

    if key_matches {
        return;
    }

    let active_mode = config.channel_filter_mode.label();
    state.cached_subheader_line1.clear();
    let _ = write!(
        state.cached_subheader_line1,
        "Channel Filter: {}  ·  Tracker: {}  ·  Multibox Limit: {}",
        active_mode, config.monitored_character, config.max_multibox_clients
    );
    if !intel.active_tailed_channels.is_empty() {
        state.cached_subheader_line1.push_str("  ·  Tailing: ");
        for (idx, ch) in intel.active_tailed_channels.iter().enumerate() {
            if idx > 0 {
                state.cached_subheader_line1.push_str(", ");
            }
            state.cached_subheader_line1.push_str(ch);
        }
    }

    state.cached_subheader_line2.clear();
    let _ = write!(
        state.cached_subheader_line2,
        "Current system: {} — alerting within {} jumps.",
        state.cached_region_sec_label, intel.alert_max_hops
    );
    let mut has_flag = false;
    let mut push_flag = |flag: &str| {
        if !has_flag {
            state.cached_subheader_line2.push_str("  [");
            has_flag = true;
        } else {
            state.cached_subheader_line2.push_str(" · ");
        }
        state.cached_subheader_line2.push_str(flag);
    };
    if config.feed_in_range_only {
        push_flag("In-Range Only");
    }
    if config.feed_hide_system_clears {
        push_flag("Hiding CLR");
    }
    if config.desktop_alerts_enabled {
        push_flag("Desktop Alerts ON");
    }
    if has_flag {
        state.cached_subheader_line2.push(']');
    }

    state.cached_subheader_key = Some(SubheaderCacheKey {
        channel_filter_mode: config.channel_filter_mode,
        monitored_character: config.monitored_character.clone(),
        max_multibox_clients: config.max_multibox_clients,
        tailed_channels_hash: tailed_hash,
        pilot_system: intel.pilot_system.clone(),
        alert_max_hops: intel.alert_max_hops,
        feed_in_range_only: config.feed_in_range_only,
        feed_hide_system_clears: config.feed_hide_system_clears,
        desktop_alerts_enabled: config.desktop_alerts_enabled,
    });
}

fn refresh_feed_cache(state: &mut IntelTabState, intel: &IntelService, config: &AppConfig) {
    let cur_key = FeedCacheKey {
        intel_revision: intel.revision(),
        feed_filter: state.feed_filter,
        feed_in_range_only: config.feed_in_range_only,
        feed_hide_system_clears: config.feed_hide_system_clears,
        pilot_location_known: intel.pilot_location_known,
        alert_max_hops: intel.alert_max_hops,
    };

    if state.cached_feed_key.as_ref() == Some(&cur_key) {
        return;
    }

    state.cached_filtered_indices.clear();
    state.cached_cards.clear();

    for (idx, rep) in intel.reports.iter().enumerate() {
        if !state.feed_filter.matches(rep.threat_level) {
            continue;
        }
        if config.feed_hide_system_clears && rep.is_clear {
            continue;
        }
        if config.feed_in_range_only
            && intel.pilot_location_known
            && rep
                .hops_from_pilot
                .is_some_and(|h| h > intel.alert_max_hops)
        {
            continue;
        }

        state.cached_filtered_indices.push(idx);

        let out_of_range = intel.pilot_location_known
            && rep
                .hops_from_pilot
                .is_some_and(|h| h > intel.alert_max_hops);
        let (mut border_col, bg_col, mut badge_col) = threat_colors(rep.threat_level);
        if out_of_range {
            let dim = Color32::from_rgb(0x64, 0x74, 0x8B);
            border_col = dim;
            badge_col = dim;
        }
        let body_col = if out_of_range {
            badge_col
        } else {
            theme::BONE_WHITE
        };

        let time_short = rep
            .timestamp_str
            .split_whitespace()
            .last()
            .unwrap_or(&rep.timestamp_str);
        let time_badge = format!("[{}]", time_short);

        let mut meta_suffix = String::with_capacity(48);
        meta_suffix.push_str(" · range ");
        match rep.hops_from_pilot {
            Some(0) => meta_suffix.push_str("LOCAL"),
            Some(h) => {
                let _ = write!(meta_suffix, "{}j", h);
            }
            None => meta_suffix.push('?'),
        }
        let _ = write!(
            meta_suffix,
            " · {} · [{}]",
            rep.threat_level.as_str(),
            rep.channel
        );

        let mut hostiles_line = format!("  • {} Hostile(s)", rep.pilot_count);
        if !rep.ship_classes.is_empty() {
            hostiles_line.push_str("  [");
            for (s_idx, ship) in rep.ship_classes.iter().enumerate() {
                if s_idx > 0 {
                    hostiles_line.push_str(", ");
                }
                hostiles_line.push_str(ship);
            }
            hostiles_line.push(']');
        }
        for flag in &rep.status_flags {
            let _ = write!(hostiles_line, " [{}]", flag);
        }

        let message_line = format!("  {} > \"{}\"", rep.reporter, rep.raw_message);

        state.cached_cards.push(CachedIntelCard {
            time_badge,
            system_name: rep.system_name.clone(),
            system_upper: rep.system_name.to_uppercase(),
            meta_suffix,
            hostiles_line,
            message_line,
            raw_message: rep.raw_message.clone(),
            border_col,
            bg_col,
            badge_col,
            body_col,
        });
    }

    state.cached_feed_key = Some(cur_key);
}

fn show_radar_options_modal(
    ctx: &egui::Context,
    state: &mut IntelTabState,
    intel: &mut IntelService,
    config: &mut AppConfig,
) {
    let mut open = true;
    let mut close_done = false;
    egui::Window::new("A.U.R.A. — Live Intel Radar Options")
        .open(&mut open)
        .resizable(true)
        .default_width(560.0)
        .show(ctx, |ui| {
            ScrollArea::vertical()
                .id_salt("intel_radar_options_scroll")
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Configure tactical chatlog tracking, monitored channels, threat alert radius, and feed filters.")
                            .color(theme::BONE_MUTED)
                            .small(),
                    );
                    ui.add_space(6.0);

                    // Section 1: LOG DIRECTORY & MONITORED CHANNELS
                    theme::card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::tab_kicker(ui, "LOG DIRECTORY & MONITORED CHANNELS");
                        ui.add_space(4.0);

                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut config.eve_logs_dir)
                                    .desired_width((ui.available_width() - 120.0).max(200.0))
                                    .hint_text("EVE Online Logs Directory"),
                            );
                            let picking = state.folder_picker_rx.is_some();
                            let btn_label = if picking {
                                "Picking..."
                            } else {
                                "📁 Browse Folder"
                            };
                            if ui
                                .add_enabled(!picking, theme::slate_button(btn_label))
                                .clicked()
                            {
                                let (tx, rx) = bounded(1);
                                let repaint_ctx = ctx.clone();
                                state.folder_picker_rx = Some(rx);
                                thread::spawn(move || {
                                    let picked = rfd::FileDialog::new()
                                        .pick_folder()
                                        .map(|dir| dir.to_string_lossy().into_owned());
                                    let _ = tx.send(picked);
                                    repaint_ctx.request_repaint();
                                });
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Channel Filter:").strong().small());
                            egui::ComboBox::from_id_salt("radar_ch_filter_mode")
                                .selected_text(config.channel_filter_mode.label())
                                .width((ui.available_width() - 10.0).max(220.0))
                                .show_ui(ui, |ui| {
                                    for mode in ChannelFilterMode::ALL {
                                        ui.selectable_value(
                                            &mut config.channel_filter_mode,
                                            mode,
                                            mode.label(),
                                        );
                                    }
                                });
                        });

                        ui.add(
                            egui::TextEdit::singleline(&mut config.custom_intel_channels)
                                .desired_width(f32::INFINITY)
                                .hint_text(
                                    "Custom channel keywords (e.g. imperium, delve, horde, standing)",
                                ),
                        );

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Multibox Clients:").strong().small());
                            ui.add(
                                egui::DragValue::new(&mut config.max_multibox_clients)
                                    .range(1..=32),
                            );
                            ui.label(
                                RichText::new("(Max concurrent EVE gamelog tails; defaults to 4)")
                                    .color(theme::BONE_MUTED)
                                    .small(),
                            );
                        });
                    });

                    ui.add_space(6.0);

                    // Section 2: PROXIMITY & NOTIFICATION ALERTS
                    theme::card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::tab_kicker(ui, "PROXIMITY & NOTIFICATION ALERTS");
                        ui.add_space(4.0);

                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Character Tracker:").strong().small());
                            egui::ComboBox::from_id_salt("radar_char_tracker")
                                .selected_text(&config.monitored_character)
                                .width(135.0)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut config.monitored_character,
                                        "Auto".to_string(),
                                        "Auto (All)",
                                    );
                                    for ch in &intel.discovered_characters {
                                        ui.selectable_value(
                                            &mut config.monitored_character,
                                            ch.clone(),
                                            ch,
                                        );
                                    }
                                });
                            ui.label(RichText::new("Pilot System:").strong().small());
                            let r_sys = ui.add(
                                egui::TextEdit::singleline(&mut intel.pilot_system)
                                    .desired_width(115.0)
                                    .hint_text("e.g. Jita"),
                            );
                            if r_sys.changed() {
                                config.current_system = intel.pilot_system.clone();
                                intel.pilot_location_known = !intel.pilot_system.trim().is_empty();
                                intel.recompute_hops();
                            }
                        });

                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Alert Range (jumps):").strong().small());
                            if ui
                                .add(egui::DragValue::new(&mut intel.alert_max_hops).range(0..=20))
                                .changed()
                            {
                                config.alert_max_hops = intel.alert_max_hops;
                            }
                            ui.label(RichText::new("Min Alert Level:").strong().small());
                            egui::ComboBox::from_id_salt("radar_min_alert_lvl")
                                .selected_text(&config.alert_min_level)
                                .width(100.0)
                                .show_ui(ui, |ui| {
                                    for lvl in ["LOW", "ELEVATED", "HIGH", "CRITICAL"] {
                                        ui.selectable_value(
                                            &mut config.alert_min_level,
                                            lvl.to_string(),
                                            lvl,
                                        );
                                    }
                                });
                            ui.label(RichText::new("Debounce (s):").strong().small());
                            ui.add(
                                egui::DragValue::new(&mut config.alert_debounce_sec).range(0..=120),
                            );
                        });

                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Intel TTL (min):").strong().small());
                            if ui
                                .add(
                                    egui::DragValue::new(&mut config.intel_ttl_minutes)
                                        .range(1..=120),
                                )
                                .changed()
                            {
                                intel.ttl_minutes = config.intel_ttl_minutes;
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut config.alert_sound_enabled, "Audio alert chimes");
                            ui.checkbox(
                                &mut config.desktop_alerts_enabled,
                                "Desktop threat alerts",
                            );
                            ui.checkbox(&mut config.feed_in_range_only, "Show in-range only");
                            ui.checkbox(
                                &mut config.feed_hide_system_clears,
                                "Hide System Clear (CLR)",
                            );
                        });
                    });

                    ui.add_space(6.0);

                    // Section 3: Manual Intel Test Input
                    theme::card_frame().show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Manual Intel Line:").strong().small());
                            let m = ui.add(
                                egui::TextEdit::singleline(&mut state.manual_input)
                                    .desired_width((ui.available_width() - 75.0).max(160.0))
                                    .hint_text("Paste intel line and press Enter..."),
                            );
                            if (ui.add(theme::slate_button("Ingest")).clicked()
                                || (m.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                                && !state.manual_input.trim().is_empty()
                                && let Some(rep) = parse_intel_line(
                                    &state.manual_input,
                                    "Manual",
                                    &intel.pilot_system,
                                )
                            {
                                intel.ingest_report(rep);
                                state.manual_input.clear();
                            }
                        });
                    });

                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_sized(egui::vec2(120.0, 30.0), theme::crimson_button("Done"))
                            .clicked()
                        {
                            let _ = config.save();
                            close_done = true;
                        }
                    });
                });
        });
    if !open || close_done {
        state.show_radar_options = false;
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut IntelTabState,
    intel: &mut IntelService,
    config: &mut AppConfig,
    bus: &EventBus,
) {
    // Poll async folder picker result if active
    if let Some(ref rx) = state.folder_picker_rx {
        match rx.try_recv() {
            Ok(Some(dir)) => {
                config.eve_logs_dir = dir;
                state.folder_picker_rx = None;
            }
            Ok(None) | Err(TryRecvError::Disconnected) => {
                state.folder_picker_rx = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    // Row 1: Title + Watching Logs pill (left) | Feed Filter + Radar Options (right)
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Live Intel")
                .family(theme::orbitron_family().clone())
                .color(theme::CARTEL_VERMILION)
                .size(13.5)
                .strong(),
        );
        ui.label(
            RichText::new("Radar")
                .family(theme::orbitron_family().clone())
                .color(theme::BONE_WHITE)
                .size(13.5)
                .strong(),
        );
        ui.add_space(6.0);
        let pill_txt = if intel.monitoring_active {
            "● WATCHING LOGS"
        } else {
            "○ LOG WATCHER STANDBY"
        };
        let pill_fg = if intel.monitoring_active {
            theme::STATUS_ONLINE
        } else {
            theme::BONE_MUTED
        };
        let pill_bg = if intel.monitoring_active {
            theme::STATUS_ONLINE_BG
        } else {
            theme::VOID_PANEL
        };
        let pill_btn = egui::Button::new(RichText::new(pill_txt).color(pill_fg).strong().small())
            .fill(pill_bg)
            .stroke(Stroke::new(1.0_f32, pill_fg))
            .corner_radius(egui::CornerRadius::same(4));
        if ui.add(pill_btn).clicked() {
            intel.monitoring_active = !intel.monitoring_active;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(theme::slate_button("⚙ Radar Options")).clicked() {
                state.show_radar_options = !state.show_radar_options;
            }
            egui::ComboBox::from_id_salt("intel_feed_filter")
                .selected_text(state.feed_filter.label())
                .width(155.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut state.feed_filter,
                        IntelFeedFilter::AllActivity,
                        "All Activity",
                    );
                    ui.selectable_value(
                        &mut state.feed_filter,
                        IntelFeedFilter::LowAndUp,
                        "LOW & Above",
                    );
                    ui.selectable_value(
                        &mut state.feed_filter,
                        IntelFeedFilter::ElevatedAndUp,
                        "ELEVATED & Above",
                    );
                    ui.selectable_value(
                        &mut state.feed_filter,
                        IntelFeedFilter::HighAndCritical,
                        "HIGH & CRITICAL",
                    );
                    ui.selectable_value(
                        &mut state.feed_filter,
                        IntelFeedFilter::CriticalOnly,
                        "CRITICAL Only",
                    );
                });
            ui.label(
                RichText::new("Feed Filter:")
                    .color(theme::BONE_IVORY)
                    .small(),
            );
        });
    });

    // Subheader telemetry (cached)
    refresh_subheader_cache(state, intel, config);
    ui.label(
        RichText::new(&state.cached_subheader_line1)
            .color(theme::BONE_MUTED)
            .small(),
    );
    ui.label(
        RichText::new(&state.cached_subheader_line2)
            .color(theme::CARTEL_VERMILION)
            .small(),
    );

    // Popout modal: Live Intel Radar options
    if state.show_radar_options {
        show_radar_options_modal(ui.ctx(), state, intel, config);
    }

    // Center: Virtualized blackened-metal feed well with uniform-height alert cards
    refresh_feed_cache(state, intel, config);
    let feed_height = (ui.available_height() - 42.0).max(200.0);
    theme::well_frame().show(ui, |ui| {
        ui.set_min_size(egui::vec2(ui.available_width(), feed_height));
        if intel.reports.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("No intel reports yet. Click 'WATCHING LOGS' to tail EVE Chatlogs, or click 'Test Threat Ping' below.")
                    .color(theme::BONE_MUTED)
                    .italics(),
            );
        } else if state.cached_cards.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("No reports match current filters")
                    .color(theme::BONE_MUTED)
                    .italics(),
            );
        } else {
            let num_rows = state.cached_cards.len();
            ScrollArea::vertical()
                .id_salt("intel_radar_cards")
                .max_height(feed_height)
                .show_rows(ui, INTEL_ROW_STRIDE, num_rows, |ui, row_range| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for card in &state.cached_cards[row_range] {
                        let slot_w = ui.available_width();
                        ui.allocate_ui_with_layout(
                            egui::vec2(slot_w, INTEL_ROW_STRIDE),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                egui::Frame::NONE
                                    .fill(card.bg_col)
                                    .stroke(Stroke::new(1.0_f32, card.border_col))
                                    .inner_margin(egui::Margin::symmetric(12, 6))
                                    .corner_radius(egui::CornerRadius::same(4))
                                    .show(ui, |ui| {
                                        ui.set_min_size(egui::vec2(
                                            (slot_w - 24.0).max(40.0),
                                            INTEL_CARD_HEIGHT - 12.0,
                                        ));
                                        ui.set_max_height(INTEL_CARD_HEIGHT - 12.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&card.time_badge)
                                                    .monospace()
                                                    .color(theme::BONE_IVORY),
                                            );
                                            if ui
                                                .link(
                                                    RichText::new(&card.system_upper)
                                                        .monospace()
                                                        .color(theme::BONE_WHITE)
                                                        .strong(),
                                                )
                                                .clicked()
                                            {
                                                bus.publish(AppEvent::FocusSystemOnMap {
                                                    system_name: card.system_name.clone(),
                                                });
                                            }
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&card.meta_suffix)
                                                        .monospace()
                                                        .color(card.badge_col)
                                                        .strong(),
                                                )
                                                .truncate(),
                                            );
                                        });

                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&card.hostiles_line)
                                                    .monospace()
                                                    .color(card.body_col)
                                                    .small(),
                                            )
                                            .truncate(),
                                        );

                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&card.message_line)
                                                    .monospace()
                                                    .color(theme::BONE_IVORY)
                                                    .small(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&card.raw_message);
                                    });
                            },
                        );
                    }
                });
        }
    });

    // Bottom full-width 2-button bar: Clear Feed (left) + Test Threat Ping (right)
    ui.add_space(4.0);
    ui.columns(2, |cols| {
        if cols[0]
            .add_sized(
                egui::vec2(cols[0].available_width(), 28.0),
                theme::slate_button("Clear Feed"),
            )
            .clicked()
        {
            intel.clear();
        }
        if cols[1]
            .add_sized(
                egui::vec2(cols[1].available_width(), 28.0),
                theme::crimson_button("Test Threat Ping"),
            )
            .clicked()
        {
            let sample = format!(
                "[ 2026.11.30 12:55:50 ] ReconScout > {} +4 Sabre Dramiel bubble",
                if intel.pilot_system.is_empty() {
                    "Jita"
                } else {
                    &intel.pilot_system
                }
            );
            if let Some(rep) = parse_intel_line(&sample, "alliance.intel", &intel.pilot_system) {
                intel.ingest_report(rep);
            }
        }
    });
}
