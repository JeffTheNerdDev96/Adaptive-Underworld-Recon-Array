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
use crate::subsystems::intel::{IntelService, ThreatLevel, parse_intel_line};
use crate::subsystems::map::eve_map;
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea, Stroke};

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

pub struct IntelTabState {
    pub feed_filter: IntelFeedFilter,
    pub show_radar_options: bool,
    pub manual_input: String,
}

impl Default for IntelTabState {
    fn default() -> Self {
        Self {
            feed_filter: IntelFeedFilter::AllActivity,
            show_radar_options: false,
            manual_input: String::new(),
        }
    }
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

pub fn show(
    ui: &mut egui::Ui,
    state: &mut IntelTabState,
    intel: &mut IntelService,
    config: &mut AppConfig,
    bus: &EventBus,
) {
    // Row 1: Title + Watching Logs pill (left) | Feed Filter + Radar Options (right)
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Live Intel")
                .color(theme::CARTEL_VERMILION)
                .size(14.0)
                .strong(),
        );
        ui.label(
            RichText::new("Radar")
                .color(theme::BONE_WHITE)
                .size(14.0)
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

    // Subheader telemetry: active filter mode, tracked character, alert range
    let active_mode = config.channel_filter_mode.label();
    let tailed_summary = if intel.active_tailed_channels.is_empty() {
        String::new()
    } else {
        format!("  ·  Tailing: {}", intel.active_tailed_channels.join(", "))
    };
    ui.label(
        RichText::new(format!(
            "Channel Filter: {}  ·  Tracker: {}  ·  Multibox Limit: {}{}",
            active_mode, config.monitored_character, config.max_multibox_clients, tailed_summary
        ))
        .color(theme::BONE_MUTED)
        .small(),
    );
    let region_label = eve_map()
        .lookup_system(&intel.pilot_system)
        .map(|(_, s)| format!("{} · {}", s.name, s.region))
        .unwrap_or_else(|| intel.pilot_system.clone());
    let mut flags = Vec::new();
    if config.feed_in_range_only {
        flags.push("In-Range Only");
    }
    if config.feed_hide_system_clears {
        flags.push("Hiding CLR");
    }
    if config.desktop_alerts_enabled {
        flags.push("Desktop Alerts ON");
    }
    ui.label(
        RichText::new(format!(
            "Current system: {} — alerting within {} jumps.{}",
            region_label,
            intel.alert_max_hops,
            if flags.is_empty() {
                String::new()
            } else {
                format!("  [{}]", flags.join(" · "))
            }
        ))
        .color(theme::CARTEL_VERMILION)
        .small(),
    );

    // Popout modal: Live Intel Radar options
    if state.show_radar_options {
        let mut open = true;
        let mut close_done = false;
        egui::Window::new("A.U.R.A. — Live Intel Radar Options")
            .open(&mut open)
            .resizable(true)
            .default_width(560.0)
            .show(ui.ctx(), |ui| {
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
                        if ui.add(theme::slate_button("📁 Browse Folder")).clicked()
                            && let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                config.eve_logs_dir = dir.to_string_lossy().into_owned();
                            }
                    });

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Channel Filter:").strong().small());
                        egui::ComboBox::from_id_salt("radar_ch_filter_mode")
                            .selected_text(config.channel_filter_mode.label())
                            .width((ui.available_width() - 10.0).max(220.0))
                            .show_ui(ui, |ui| {
                                for mode in ChannelFilterMode::ALL {
                                    ui.selectable_value(&mut config.channel_filter_mode, mode, mode.label());
                                }
                            });
                    });

                    ui.add(
                        egui::TextEdit::singleline(&mut config.custom_intel_channels)
                            .desired_width(f32::INFINITY)
                            .hint_text("Custom channel keywords (e.g. imperium, delve, horde, standing)"),
                    );

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Multibox Clients:").strong().small());
                        ui.add(egui::DragValue::new(&mut config.max_multibox_clients).range(1..=32));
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
                                ui.selectable_value(&mut config.monitored_character, "Auto".to_string(), "Auto (All)");
                                for ch in &intel.discovered_characters {
                                    ui.selectable_value(&mut config.monitored_character, ch.clone(), ch);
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
                        if ui.add(egui::DragValue::new(&mut intel.alert_max_hops).range(0..=20)).changed() {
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
                        if ui.add(egui::DragValue::new(&mut config.intel_ttl_minutes).range(1..=120)).changed() {
                            intel.ttl_minutes = config.intel_ttl_minutes;
                        }
                    });

                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut config.alert_sound_enabled, "Audio alert chimes");
                        ui.checkbox(&mut config.desktop_alerts_enabled, "Desktop threat alerts");
                        ui.checkbox(&mut config.feed_in_range_only, "Show in-range only");
                        ui.checkbox(&mut config.feed_hide_system_clears, "Hide System Clear (CLR)");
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
                            || (m.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                            && !state.manual_input.trim().is_empty()
                            && let Some(rep) = parse_intel_line(&state.manual_input, "Manual", &intel.pilot_system) {
                                intel.ingest_report(rep);
                                state.manual_input.clear();
                            }
                    });
                });

                ui.add_space(6.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_sized(egui::vec2(120.0, 30.0), theme::crimson_button("Done")).clicked() {
                        let _ = config.save();
                        close_done = true;
                    }
                });
            });
        if !open || close_done {
            state.show_radar_options = false;
        }
    }

    // Center: Large blackened-metal feed well with full-width alert cards
    let feed_height = (ui.available_height() - 42.0).max(200.0);
    theme::well_frame().show(ui, |ui| {
        ui.set_min_size(egui::vec2(ui.available_width(), feed_height));
        ScrollArea::vertical()
            .id_salt("intel_radar_cards")
            .max_height(feed_height)
            .show(ui, |ui| {
                if intel.reports.is_empty() {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("No intel reports yet. Click 'WATCHING LOGS' to tail EVE Chatlogs, or click 'Test Threat Ping' below.")
                            .color(theme::BONE_MUTED)
                            .italics(),
                    );
                }
                for rep in &intel.reports {
                    if !state.feed_filter.matches(rep.threat_level) {
                        continue;
                    }
                    if config.feed_hide_system_clears && rep.is_clear {
                        continue;
                    }
                    if config.feed_in_range_only
                        && intel.pilot_location_known
                        && rep.hops_from_pilot.is_some_and(|h| h > intel.alert_max_hops)
                    {
                        continue;
                    }

                    let out_of_range = intel.pilot_location_known
                        && rep.hops_from_pilot.is_some_and(|h| h > intel.alert_max_hops);
                    let (mut border_col, bg_col, mut badge_col) = threat_colors(rep.threat_level);
                    if out_of_range {
                        let dim = Color32::from_rgb(0x64, 0x74, 0x8B);
                        border_col = dim;
                        badge_col = dim;
                    }
                    let hop_str = rep
                        .hops_from_pilot
                        .map(|h| if h == 0 { "LOCAL".to_string() } else { format!("{}j", h) })
                        .unwrap_or_else(|| "?".to_string());
                    let time_short = rep
                        .timestamp_str
                        .split_whitespace()
                        .last()
                        .unwrap_or(&rep.timestamp_str);

                    egui::Frame::NONE
                        .fill(bg_col)
                        .stroke(Stroke::new(1.0_f32, border_col))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .corner_radius(egui::CornerRadius::same(4))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!("[{}]", time_short))
                                        .monospace()
                                        .color(theme::BONE_IVORY),
                                );
                                if ui
                                    .link(
                                        RichText::new(rep.system_name.to_uppercase())
                                            .monospace()
                                            .color(theme::BONE_WHITE)
                                            .strong(),
                                    )
                                    .clicked()
                                {
                                    bus.publish(AppEvent::FocusSystemOnMap {
                                        system_name: rep.system_name.clone(),
                                    });
                                }
                                ui.label(
                                    RichText::new(format!(
                                        " · range {} · {} · [{}]",
                                        hop_str,
                                        rep.threat_level.as_str(),
                                        rep.channel
                                    ))
                                    .monospace()
                                    .color(badge_col)
                                    .strong(),
                                );
                            });

                            let flag_pills: Vec<String> = rep
                                .status_flags
                                .iter()
                                .map(|f| format!("[{}]", f))
                                .collect();
                            if !rep.ship_classes.is_empty() {
                                ui.label(
                                    RichText::new(format!(
                                        "  • {} Hostile(s)  [{}] {}",
                                        rep.pilot_count,
                                        rep.ship_classes.join(", "),
                                        flag_pills.join(" ")
                                    ))
                                    .monospace()
                                    .color(if out_of_range { badge_col } else { theme::BONE_WHITE })
                                    .small(),
                                );
                            } else {
                                ui.label(
                                    RichText::new(format!(
                                        "  • {} Hostile(s) {}",
                                        rep.pilot_count,
                                        flag_pills.join(" ")
                                    ))
                                    .monospace()
                                    .color(if out_of_range { badge_col } else { theme::BONE_WHITE })
                                    .small(),
                                );
                            }

                            ui.label(
                                RichText::new(format!("  {} > \"{}\"", rep.reporter, rep.raw_message))
                                    .monospace()
                                    .color(theme::BONE_IVORY)
                                    .small(),
                            );
                        });
                    ui.add_space(6.0);
                }
            });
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
