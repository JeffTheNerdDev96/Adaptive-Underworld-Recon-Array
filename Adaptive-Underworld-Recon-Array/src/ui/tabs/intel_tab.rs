// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 1: Live Intel Radar & Radar Options Modal

//! Live Intel Radar tab: virtualized real-time threat feed, severity/range filtering,
//! map focus links, and the Radar Options configuration modal.

use crate::core::config::{AppConfig, ChannelFilterMode};
use crate::core::events::{AppEvent, EventBus};
use crate::core::fast_hash::FxHasher;
use crate::subsystems::intel::{IntelReport, IntelService, ThreatLevel, parse_intel_line};
use crate::subsystems::map::eve_map;
use crate::ui::theme;
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Color32, RichText, ScrollArea, Stroke};
use std::fmt::Write as _;
use std::hash::Hasher;
use std::thread;

/// Severity threshold filter applied to the Live Intel Radar feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntelFeedFilter {
    /// Show all incoming intel reports including `CLEAR`.
    AllActivity,
    /// Show `LOW`, `ELEVATED`, `HIGH`, and `CRITICAL` reports.
    LowAndUp,
    /// Show `ELEVATED`, `HIGH`, and `CRITICAL` reports.
    ElevatedAndUp,
    /// Show `HIGH` and `CRITICAL` reports.
    HighAndCritical,
    /// Show only `CRITICAL` reports.
    CriticalOnly,
}

impl IntelFeedFilter {
    /// Return the human-readable dropdown label for this filter.
    fn label(&self) -> &'static str {
        match self {
            IntelFeedFilter::AllActivity => "All Activity",
            IntelFeedFilter::LowAndUp => "LOW & Above",
            IntelFeedFilter::ElevatedAndUp => "ELEVATED & Above",
            IntelFeedFilter::HighAndCritical => "HIGH & CRITICAL",
            IntelFeedFilter::CriticalOnly => "CRITICAL Only",
        }
    }

    /// Return whether a report with severity `t` passes this filter.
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

/// Cache invalidation key for the two-line radar telemetry subheader.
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

/// Cache invalidation key for the filtered virtualized intel feed cards.
#[derive(PartialEq, Eq)]
struct FeedCacheKey {
    intel_revision: u64,
    feed_filter: IntelFeedFilter,
    feed_in_range_only: bool,
    feed_hide_system_clears: bool,
    pilot_location_known: bool,
    alert_max_hops: usize,
}

/// Pre-formatted render data for a single alert card in the virtualized intel feed.
struct CachedIntelCard {
    time_badge: String,
    system_name: String,
    level: String,
    range: String,
    count: String,
    channel: String,

    hostiles_line: String,
    message_line: String,
    raw_message: String,
    border_col: Color32,
    bg_col: Color32,
    badge_col: Color32,
    body_col: Color32,
}

/// Persistent UI state, render caches, and async folder picker handle for the Live Intel tab.
pub struct IntelTabState {
    selected: String,
    origin: String,
    graph: Option<crate::subsystems::map::LocalSubgraph>,
    hide_network: bool,
    pub feed_filter: IntelFeedFilter,
    pub show_radar_options: bool,
    pub manual_input: String,
    cached_pilot_system: String,
    cached_region_sec_label: String,
    cached_subheader_key: Option<SubheaderCacheKey>,
    cached_subheader_line1: String,
    cached_subheader_line2: String,
    cached_feed_key: Option<FeedCacheKey>,

    cached_cards: Vec<CachedIntelCard>,
    folder_picker_rx: Option<Receiver<Option<String>>>,
}

impl Default for IntelTabState {
    fn default() -> Self {
        Self {
            selected: String::new(),
            origin: String::new(),
            graph: None,
            hide_network: false,
            feed_filter: IntelFeedFilter::AllActivity,
            show_radar_options: false,
            manual_input: String::new(),
            cached_pilot_system: String::new(),
            cached_region_sec_label: String::new(),
            cached_subheader_key: None,
            cached_subheader_line1: String::new(),
            cached_subheader_line2: String::new(),
            cached_feed_key: None,

            cached_cards: Vec::new(),
            folder_picker_rx: None,
        }
    }
}

/// Compute a fast non-cryptographic hash over a slice of channel names for cache keying.
fn hash_str_slice(items: &[String]) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(items.len());
    for s in items {
        h.write_usize(s.len());
        h.write(s.as_bytes());
    }
    h.finish()
}

/// Return `(border, background, badge)` colors for a given [`ThreatLevel`].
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

/// Format both telemetry subheader strings into `state`'s cached buffers.
fn write_subheader_lines(state: &mut IntelTabState, intel: &IntelService, config: &AppConfig) {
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
}

/// Recompute the cached two-line telemetry subheader whenever radar configuration or state changes.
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

    write_subheader_lines(state, intel, config);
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

/// Return whether `rep` passes the active severity, clear-hiding, and jump-range filters.
fn should_include_report(
    state: &IntelTabState,
    intel: &IntelService,
    config: &AppConfig,
    rep: &IntelReport,
) -> bool {
    if !state.feed_filter.matches(rep.threat_level) {
        return false;
    }
    if config.feed_hide_system_clears && rep.is_clear {
        return false;
    }
    if config.feed_in_range_only
        && intel.pilot_location_known
        && rep
            .hops_from_pilot
            .is_some_and(|h| h > intel.alert_max_hops)
    {
        return false;
    }
    true
}

/// Pre-format an [`IntelReport`] into a [`CachedIntelCard`] with resolved colors and display lines.
fn build_cached_intel_card(rep: &IntelReport, intel: &IntelService) -> CachedIntelCard {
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
    let time_badge = time_short.to_owned();
    let range = match rep.hops_from_pilot {
        Some(0) => "LOCAL".to_owned(),
        Some(h) => format!("{h}j"),
        None => "?".to_owned(),
    };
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

    CachedIntelCard {
        time_badge,
        system_name: rep.system_name.clone(),
        level: rep.threat_level.as_str().to_owned(),
        range,
        count: rep.pilot_count.to_string(),
        channel: rep.channel.clone(),
        hostiles_line,
        message_line,
        raw_message: rep.raw_message.clone(),
        border_col,
        bg_col,
        badge_col,
        body_col,
    }
}

/// Rebuild the cached filtered card list whenever intel revision or feed filter settings change.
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

    state.cached_cards.clear();

    for rep in &intel.reports {
        if !should_include_report(state, intel, config, rep) {
            continue;
        }

        state.cached_cards.push(build_cached_intel_card(rep, intel));
    }

    state.cached_feed_key = Some(cur_key);
}

/// Render Section 1 of the Radar Options modal: EVE log directory, channel filter, and multibox cap.
fn draw_log_channels_section(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    state: &mut IntelTabState,
    config: &mut AppConfig,
) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::tab_kicker(ui, "LOG DIRECTORY & MONITORED CHANNELS");
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut config.eve_logs_dir)
                    .desired_width((ui.available_width() - 106.0).max(90.0))
                    .hint_text(theme::placeholder("EVE Online Logs Directory")),
            );
            let picking = state.folder_picker_rx.is_some();
            let btn_label = if picking { "Picking..." } else { "Browse…" };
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
                .width((ui.available_width() - 10.0).max(100.0))
                .show_ui(ui, |ui| {
                    for mode in ChannelFilterMode::ALL {
                        ui.selectable_value(&mut config.channel_filter_mode, mode, mode.label());
                    }
                });
        });

        ui.add(
            egui::TextEdit::singleline(&mut config.custom_intel_channels)
                .desired_width(f32::INFINITY)
                .hint_text(theme::placeholder(
                    "Custom channel keywords (e.g. imperium, delve, horde, standing)",
                )),
        );

        ui.horizontal(|ui| {
            ui.label(RichText::new("Multibox Clients:").strong().small());
            ui.add(egui::DragValue::new(&mut config.max_multibox_clients).range(1..=32));
            ui.label(
                RichText::new("Concurrent logs (default 4)")
                    .color(theme::BONE_MUTED)
                    .small(),
            );
        });
    });
}

/// Render Section 2 of the Radar Options modal: character tracker, alert range/level, TTL, and toggles.
fn draw_proximity_alerts_section(
    ui: &mut egui::Ui,
    intel: &mut IntelService,
    config: &mut AppConfig,
) {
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
                        ui.selectable_value(&mut config.monitored_character, ch.clone(), ch);
                    }
                });
            ui.label(RichText::new("Pilot System:").strong().small());
            let r_sys = ui.add(
                egui::TextEdit::singleline(&mut intel.pilot_system)
                    .desired_width(115.0)
                    .hint_text(theme::placeholder("e.g. Jita")),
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
                        ui.selectable_value(&mut config.alert_min_level, lvl.to_string(), lvl);
                    }
                });
            ui.label(RichText::new("Debounce (s):").strong().small());
            ui.add(egui::DragValue::new(&mut config.alert_debounce_sec).range(0..=120));
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Intel TTL (min):").strong().small());
            if ui
                .add(egui::DragValue::new(&mut config.intel_ttl_minutes).range(1..=120))
                .changed()
            {
                intel.ttl_minutes = config.intel_ttl_minutes;
            }
        });

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut config.alert_sound_enabled, "Audio alert chimes");
            ui.checkbox(&mut config.desktop_alerts_enabled, "Desktop threat alerts");
            ui.checkbox(&mut config.feed_in_range_only, "Show in-range only");
            ui.checkbox(
                &mut config.feed_hide_system_clears,
                "Hide System Clear (CLR)",
            );
        });
    });
}

/// Render Section 3 of the Radar Options modal: manual intel line test input and ingest button.
fn draw_manual_intel_section(
    ui: &mut egui::Ui,
    state: &mut IntelTabState,
    intel: &mut IntelService,
) {
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Manual Intel Line:").strong().small());
            let m = ui.add(
                egui::TextEdit::singleline(&mut state.manual_input)
                    .desired_width((ui.available_width() - 88.0).max(70.0))
                    .hint_text(theme::placeholder("Paste intel line and press Enter...")),
            );
            if (ui.add(theme::slate_button("Ingest")).clicked()
                || (m.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                && !state.manual_input.trim().is_empty()
                && let Some(rep) =
                    parse_intel_line(&state.manual_input, "Manual", &intel.pilot_system)
            {
                intel.ingest_report(rep);
                state.manual_input.clear();
            }
        });
    });
}

/// Render the popout "Live Intel Radar Options" configuration modal window.
fn show_radar_options_modal(
    ctx: &egui::Context,
    state: &mut IntelTabState,
    intel: &mut IntelService,
    config: &mut AppConfig,
) {
    let mut open = true;
    let mut close_done = false;
    let bounds = ctx.screen_rect().size();
    let limit = egui::vec2(
        (bounds.x - 48.).clamp(300., 540.),
        (bounds.y - 92.).clamp(180., 465.),
    );
    theme::dialog(ctx, "Radar Options")
        .open(&mut open)
        .resizable(true)
        .default_size(limit.min(egui::vec2(480., 420.)))
        .min_size(egui::vec2(300., 170.))
        .max_size(limit)
        .default_pos(ctx.screen_rect().center() - limit.min(egui::vec2(480., 420.)) * 0.5)
        .show(ctx, |ui| {
            ScrollArea::vertical()
                .id_salt("intel_radar_options_scroll")
                .max_width(ui.available_width())
                .auto_shrink([false, false])
                .max_height((ui.available_height() - 32.).max(80.))
                .show(ui, |ui| {
                    draw_log_channels_section(ui, ctx, state, config);
                    ui.add_space(6.0);
                    draw_proximity_alerts_section(ui, intel, config);
                    ui.add_space(6.0);
                    draw_manual_intel_section(ui, state, intel);
                });
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_sized(
                        egui::vec2(84.0, theme::CONTROL_HEIGHT),
                        theme::crimson_button("Done"),
                    )
                    .clicked()
                {
                    let _ = config.save();
                    close_done = true;
                }
            });
        });
    if !open || close_done {
        state.show_radar_options = false;
    }
}

/// Poll the background EVE logs folder picker dialog and update `config.eve_logs_dir` if chosen.
fn poll_folder_picker(state: &mut IntelTabState, config: &mut AppConfig) {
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
}

/// Keep the status badge visible independently of the watcher control.
fn draw_intel_header_bar(ui: &mut egui::Ui, state: &mut IntelTabState, intel: &mut IntelService) {
    let compact = ui.available_width() < 680.;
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
        theme::log_watcher_controls(ui, &mut intel.monitoring_active);
        if !compact {
            draw_feed_controls(ui, state);
        }
    });
    if compact {
        ui.horizontal(|ui| draw_feed_controls(ui, state));
    }
}

fn draw_feed_controls(ui: &mut egui::Ui, state: &mut IntelTabState) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.add(theme::slate_button("⚙ Radar Options")).clicked() {
            state.show_radar_options = !state.show_radar_options;
        }
        egui::ComboBox::from_id_salt("intel_feed_filter")
            .selected_text(state.feed_filter.label())
            .width(155.0)
            .show_ui(ui, |ui| {
                for filter in [
                    IntelFeedFilter::AllActivity,
                    IntelFeedFilter::LowAndUp,
                    IntelFeedFilter::ElevatedAndUp,
                    IntelFeedFilter::HighAndCritical,
                    IntelFeedFilter::CriticalOnly,
                ] {
                    ui.selectable_value(&mut state.feed_filter, filter, filter.label());
                }
            });
        if ui.available_width() > 82. {
            ui.label(
                RichText::new("Feed Filter:")
                    .color(theme::BONE_IVORY)
                    .small(),
            );
        }
    });
}

/// Render the cached two-line telemetry subheader below the header bar.
fn draw_intel_subheader(
    ui: &mut egui::Ui,
    state: &mut IntelTabState,
    intel: &IntelService,
    config: &AppConfig,
) {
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
}

/// Fixed column boundaries keep every virtualized row aligned with the header.
fn columns(width: f32) -> [f32; 8] {
    let channel = if width >= 710.0 { 106.0 } else { 0.0 };
    [0., 65., 139., 235., 283., 324., width - channel, width]
}

fn paint_cell(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
    x: f32,
    end: f32,
    text: &str,
    color: Color32,
) {
    let max_w = end - x - 5.;
    if max_w <= 1. {
        return;
    }
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.5), color);
    let pos = egui::pos2(x + 3., rect.center().y - galley.size().y * 0.5);
    if galley.size().x <= max_w {
        painter.galley(pos, galley, color);
    } else {
        let clip = egui::Rect::from_min_max(
            egui::pos2(x, rect.top()),
            egui::pos2(end - 2., rect.bottom()),
        );
        painter
            .with_clip_rect(clip.intersect(ui.clip_rect()))
            .galley(pos, galley, color);
    }
}

fn row(ui: &mut egui::Ui, card: Option<&CachedIntelCard>, selected: &mut String, bus: &EventBus) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 25.), egui::Sense::click());
    let painter = ui.painter();
    let mut fg = theme::BONE_IVORY;
    let mut accent = fg;
    let mut fill = theme::VOID_PANEL;
    let fields = if let Some(c) = card {
        fg = c.body_col;
        accent = c.badge_col;
        fill = if response.hovered() {
            theme::VOID_ELEVATED
        } else if *selected == c.system_name {
            egui::Color32::from_rgb(46, 43, 31)
        } else {
            theme::VOID_GRAY
        };
        [
            &*c.time_badge,
            &*c.level,
            &*c.system_name,
            &*c.range,
            &*c.count,
            &*c.raw_message,
            &*c.channel,
        ]
    } else {
        [
            "Time", "Threat", "System", "Range", "Count", "Report", "Channel",
        ]
    };
    painter.rect_filled(rect, 0., fill);
    let edges = columns(rect.width());
    if let Some(c) = card {
        painter.rect_filled(
            egui::Rect::from_min_max(
                rect.min + egui::vec2(edges[1], 0.),
                rect.left_bottom() + egui::vec2(edges[2], 0.),
            ),
            0.,
            c.bg_col,
        );
    }
    for (i, s) in fields.iter().enumerate() {
        let color = if card.is_none() {
            theme::COPPER
        } else if i == 1 {
            accent
        } else if i == 2 {
            theme::BONE_WHITE
        } else if i == 0 || i == 6 {
            theme::BONE_MUTED
        } else {
            fg
        };
        paint_cell(
            ui,
            painter,
            rect,
            rect.left() + edges[i],
            rect.left() + edges[i + 1],
            s,
            color,
        );
    }
    if let Some(c) = card {
        painter.vline(
            rect.left(),
            rect.y_range(),
            Stroke::new(2.0_f32, c.border_col),
        );
        if response.clicked() {
            selected.clone_from(&c.system_name);
            if let Some(pos) = response.interact_pointer_pos() {
                let x = pos.x - rect.left();
                if (edges[2]..edges[3]).contains(&x) {
                    bus.publish(AppEvent::FocusSystemOnMap {
                        system_name: c.system_name.clone(),
                    });
                }
            }
        }
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_ui(|ui| {
                ui.label(format!("{} · {} · {}", c.system_name, c.level, c.channel));
                ui.label(&c.hostiles_line);
                ui.label(&c.message_line);
                ui.small("Select row to inspect · Click system to open Map");
            });
    }
}

fn feed(
    ui: &mut egui::Ui,
    can_show_network: bool,
    state: &mut IntelTabState,
    intel: &IntelService,
    bus: &EventBus,
) {
    ui.horizontal(|ui| {
        ui.monospace(format!(
            "// INTEL FEED   /   {} REPORTS",
            state.cached_cards.len()
        ));
        if can_show_network
            && ui
                .small_button(if state.hide_network {
                    "Show network"
                } else {
                    "Hide network"
                })
                .clicked()
        {
            state.hide_network = !state.hide_network;
        }
    });
    ui.spacing_mut().item_spacing.y = 1.;
    row(ui, None, &mut state.selected, bus);
    if state.cached_cards.is_empty() {
        let (title, hint) = if !intel.reports.is_empty() {
            (
                "No matching reports",
                "Adjust the radar filters to see more reports.",
            )
        } else if intel.monitoring_active {
            (
                "Listening for intel",
                "Watching logs. New reports will appear here.",
            )
        } else {
            (
                "Radar standby",
                "Start watching logs or use Test Threat Ping to preview a report.",
            )
        };
        let area = ui.available_rect_before_wrap();
        crate::ui::instruments::sky(ui, area, false);
        let p = ui.painter_at(area);
        let anchor = area.min + egui::vec2(20., (area.height() * 0.16).clamp(6., 54.));
        if area.height() > 104. {
            p.text(
                anchor,
                egui::Align2::LEFT_TOP,
                "DOMINATIONS   /   CURSE",
                egui::FontId::monospace(12.),
                theme::COPPER,
            );
            p.text(
                anchor + egui::vec2(0., 21.),
                egui::Align2::LEFT_TOP,
                title,
                egui::FontId::new(22., theme::orbitron_family().clone()),
                theme::BONE_WHITE,
            );
        }
        p.text(
            anchor + egui::vec2(0., if area.height() > 104. { 56. } else { 0. }),
            egui::Align2::LEFT_TOP,
            hint,
            egui::FontId::proportional(13.),
            theme::BONE_IVORY,
        );

        return;
    }
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show_rows(ui, 25., state.cached_cards.len(), |ui, rows| {
            for card in &state.cached_cards[rows] {
                row(ui, Some(card), &mut state.selected, bus);
            }
        });
}

fn draw_network_dial(p: &egui::Painter, center: egui::Pos2, radius: f32) {
    if radius > 48. {
        for tick in 0..120 {
            let dir = egui::Vec2::angled(std::f32::consts::TAU * tick as f32 / 120.);
            let major = tick % 10 == 0;
            let outer = center + dir * (radius * 1.06);
            p.line_segment(
                [outer, outer - dir * if major { 9. } else { 3. }],
                Stroke::new(
                    1_f32,
                    if major {
                        theme::COPPER
                    } else {
                        theme::GRAPHITE_LIGHT
                    },
                ),
            );
        }
    }
    for f in [0.27, 0.55, 1., 1.06] {
        p.circle_stroke(
            center,
            radius * f,
            Stroke::new(1.0_f32, theme::BURNT_IRON_BORDER),
        );
    }
}

fn show_network_selection_footer(ui: &mut egui::Ui, state: &IntelTabState, bus: &EventBus) {
    ui.small("DOMINATIONS  //  CURSE RELAY  ·  1 jump");
    if !state.selected.is_empty() {
        ui.horizontal(|ui| {
            ui.strong(&state.selected);
            if ui.small_button("Open Map").clicked() {
                bus.publish(AppEvent::FocusSystemOnMap {
                    system_name: state.selected.clone(),
                });
            }
        });
        if let Some(c) = state
            .cached_cards
            .iter()
            .find(|c| c.system_name.eq_ignore_ascii_case(&state.selected))
        {
            ui.colored_label(
                c.badge_col,
                format!("{} · {} · {}", c.level, c.time_badge, c.channel),
            );
            ui.add(egui::Label::new(&c.message_line).truncate())
                .on_hover_text(&c.message_line);
        } else {
            ui.small("No matching intel");
        }
    }
}

fn network(ui: &mut egui::Ui, state: &mut IntelTabState, intel: &IntelService, bus: &EventBus) {
    ui.monospace("// CARTEL   /   LOCAL NETWORK");
    let origin = if intel.pilot_location_known {
        intel.pilot_system.as_str()
    } else {
        ""
    };
    if state.origin != origin {
        state.origin = origin.to_owned();
        state.selected.clone_from(&state.origin);
        state.graph = eve_map().build_local_subgraph(origin, 1);
    }
    let size = egui::vec2(
        ui.available_width(),
        (ui.available_height() - 100.).max(80.),
    );
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter_at(rect);
    crate::ui::instruments::sky(ui, rect, true);
    let center = rect.center();
    let radius = (rect.width() * 0.5 - 48.)
        .min(rect.height() * 0.5 - 24.)
        .max(12.);
    draw_network_dial(&p, center, radius);
    if let Some(graph) = &state.graph {
        let count = graph.nodes.len().saturating_sub(1).max(1);
        let mut index = 0;
        for node in &graph.nodes {
            let pos = if node.system_id == graph.center_id {
                center
            } else {
                let angle = std::f32::consts::TAU * index as f32 / count as f32;
                index += 1;
                let pos = center + egui::Vec2::angled(angle) * radius;
                p.line_segment([center, pos], Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT));
                pos
            };
            let hit = ui.interact(
                egui::Rect::from_center_size(pos, egui::vec2(26., 26.)),
                ui.id().with(node.system_id),
                egui::Sense::click(),
            );
            if hit.clicked() {
                state.selected.clone_from(&node.name);
            }
            let color = state
                .cached_cards
                .iter()
                .find(|c| c.system_name.eq_ignore_ascii_case(&node.name))
                .map_or(theme::BONE_MUTED, |c| c.badge_col);
            p.circle_filled(pos, 11., color.gamma_multiply(0.18));
            p.circle_filled(pos, 4., color);
            let focused = hit.hovered() || state.selected.eq_ignore_ascii_case(&node.name);
            if focused {
                p.circle_stroke(pos, 12., Stroke::new(1.0_f32, theme::BONE_WHITE));
            }
            if focused || count <= 9 || pos == center {
                p.text(
                    pos - egui::vec2(0., 12.),
                    egui::Align2::CENTER_BOTTOM,
                    &node.name,
                    egui::FontId::proportional(12.),
                    theme::BONE_WHITE,
                );
            }
            hit.on_hover_text(&node.name);
        }
    } else {
        p.text(
            center,
            egui::Align2::CENTER_CENTER,
            "No local gate data",
            egui::FontId::proportional(13.),
            theme::BONE_IVORY,
        );
    }
    show_network_selection_footer(ui, state, bus);
}

fn draw_intel_feed_well(
    ui: &mut egui::Ui,
    state: &mut IntelTabState,
    intel: &IntelService,
    config: &AppConfig,
    bus: &EventBus,
) {
    refresh_feed_cache(state, intel, config);
    let size = egui::vec2(
        ui.available_width(),
        (ui.available_height() - 44.).max(190.),
    );
    let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut left = area;
    let mut right = area;
    if !state.hide_network && (size.x >= 835. || size.y >= 450.) {
        if size.x >= 835. {
            right.min.x = area.right() - (size.x * 0.32).min(470.);
            left.max.x = right.left() - 6.;
        } else {
            right.min.y = area.bottom() - 230.;
            left.max.y = right.top() - 6.;
        }
        {
            let mut chart = ui.new_child(egui::UiBuilder::new().max_rect(right));
            chart.set_clip_rect(right.intersect(ui.clip_rect()));
            theme::well_frame().show(&mut chart, |ui| {
                ui.set_min_size(ui.available_size());
                network(ui, state, intel, bus);
            });
        }
    }
    let mut table = ui.new_child(egui::UiBuilder::new().max_rect(left));
    table.set_clip_rect(left.intersect(ui.clip_rect()));
    theme::well_frame().show(&mut table, |ui| {
        ui.set_min_size(ui.available_size());
        feed(ui, size.x >= 835. || size.y >= 450., state, intel, bus);
    });
}
/// Render the bottom full-width two-button bar ("Clear Feed" and "Test Threat Ping").
fn draw_intel_bottom_bar(ui: &mut egui::Ui, intel: &mut IntelService) {
    ui.add_space(4.0);
    ui.columns(2, |cols| {
        if cols[0]
            .add_sized(
                egui::vec2(cols[0].available_width(), theme::CONTROL_HEIGHT),
                theme::slate_button("Clear Feed"),
            )
            .clicked()
        {
            intel.clear();
        }
        if cols[1]
            .add_sized(
                egui::vec2(cols[1].available_width(), theme::CONTROL_HEIGHT),
                theme::slate_button("Test Threat Ping"),
            )
            .clicked()
        {
            let sample = format!(
                "[ {} ] ReconScout > {} +4 Sabre Dramiel bubble",
                chrono::Utc::now().format("%Y.%m.%d %H:%M:%S"),
                if intel.pilot_system.is_empty() {
                    "Jita"
                } else {
                    &intel.pilot_system
                }
            );
            if let Some(rep) = parse_intel_line(&sample, "Manual", &intel.pilot_system) {
                intel.ingest_report(rep);
            }
        }
    });
}

/// Render the Live Intel Radar tab (header bar, telemetry subheader, feed well, options modal, and bottom bar).
pub fn show(
    ui: &mut egui::Ui,
    state: &mut IntelTabState,
    intel: &mut IntelService,
    config: &mut AppConfig,
    bus: &EventBus,
) {
    poll_folder_picker(state, config);
    draw_intel_header_bar(ui, state, intel);
    draw_intel_subheader(ui, state, intel, config);
    if state.show_radar_options {
        show_radar_options_modal(ui.ctx(), state, intel, config);
    }
    draw_intel_feed_well(ui, state, intel, config, bus);
    draw_intel_bottom_bar(ui, intel);
}

#[cfg(test)]
mod relay_tests {
    #[test]
    fn options_fit_after_window_shrinks() {
        let ctx = egui::Context::default();
        theme::apply_angel_cartel_theme(&ctx);
        let mut state = IntelTabState::default();
        let mut intel = IntelService::default();
        let mut config = AppConfig::default();
        for size in [egui::vec2(1360., 840.), egui::vec2(760., 500.)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            for _ in 0..12 {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ctx| {
                        show_radar_options_modal(ctx, &mut state, &mut intel, &mut config);
                    },
                );
            }
            let rect = ctx
                .memory(|m| m.area_rect(egui::Id::new("Radar Options")))
                .expect("Radar Options area rect should be recorded");
            assert!(
                screen.contains_rect(rect),
                "Options {rect:?} outside {screen:?}"
            );
            assert!(
                rect.width() <= 575. && rect.height() < size.y,
                "Oversize dialog {rect:?}"
            );
        }
    }

    use super::*;
    #[test]
    fn radar_renders_without_starting_logs() {
        let ctx = egui::Context::default();
        theme::apply_angel_cartel_theme(&ctx);
        let mut state = IntelTabState::default();
        let mut intel = IntelService::default();
        let mut config = AppConfig::default();
        let bus = EventBus::new();
        for (width, height) in [(1360., 840.), (669., 689.), (600., 400.)] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, height),
                )),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    show(ui, &mut state, &mut intel, &mut config, &bus);
                });
            });
            for label in ["STANDBY", "Start watching logs", "All Activity"] {
                assert!(output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(text) if text.galley.text().eq_ignore_ascii_case(label) && shape.clip_rect.expand(2.).contains_rect(text.visual_bounding_rect()))),"Missing {label} at {width}");
            }
            assert!(!intel.monitoring_active);
            assert!(state.graph.as_ref().is_some_and(
                |g| g.nodes.len() > 1 && g.nodes.iter().all(|n| n.hops_from_center <= 1)
            ));
            if intel.reports.is_empty() {
                let rep = parse_intel_line(
                    "[ 2026.11.30 12:55:50 ] ReconScout > Jita +4 Sabre Dramiel bubble",
                    "Manual",
                    "Jita",
                )
                .expect("sample intel line should parse");
                intel.ingest_report(rep);
            } else {
                assert_eq!(state.cached_cards.len(), 1);
            }
        }
        intel.clear();
        refresh_feed_cache(&mut state, &intel, &config);
        assert!(state.cached_cards.is_empty());
    }
}
