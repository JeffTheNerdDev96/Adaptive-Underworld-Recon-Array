// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 10: Built-In Mumble VOIP Client (48 kHz Pure-Rust Opus)

use crate::core::alerts::{PTT_KEY_OPTIONS, is_global_ptt_key_pressed};
use crate::core::config::{AppConfig, VoipTxMode};
use crate::subsystems::voip_mumble::{MumbleTextMsg, VoipConnectionState, VoipService};
use crate::ui::theme;
use egui::{ProgressBar, RichText, ScrollArea};

pub struct VoipTabState {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub tokens_input: String,
    pub auto_channel: String,
    pub allow_self_signed: bool,
    pub chat_input: String,
}

impl Default for VoipTabState {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 64738,
            username: String::new(),
            password: String::new(),
            tokens_input: String::new(),
            auto_channel: String::new(),
            allow_self_signed: false,
            chat_input: String::new(),
        }
    }
}

fn render_channel_subtree(
    ui: &mut egui::Ui,
    voip: &VoipService,
    channel_id: u32,
    depth: usize,
    join_target: &mut Option<u32>,
) {
    let Some(ch) = voip.channels.get(&channel_id) else {
        return;
    };
    let indent = "  ".repeat(depth.min(8));
    let is_cur = ch.id == voip.current_channel_id;
    let user_count = voip
        .users
        .values()
        .filter(|u| u.channel_id == ch.id)
        .count();
    let label = if user_count > 0 {
        format!("{}📁 {} ({})", indent, ch.name, user_count)
    } else {
        format!("{}📁 {}", indent, ch.name)
    };
    ui.horizontal(|ui| {
        let resp = ui.selectable_label(is_cur, label);
        if resp.double_clicked() {
            *join_target = Some(ch.id);
        }
        if !is_cur
            && voip.state == VoipConnectionState::Connected
            && ui.small_button("Join").clicked()
        {
            *join_target = Some(ch.id);
        }
    });

    for u in voip.users.values().filter(|u| u.channel_id == ch.id) {
        let status = if u.self_deaf || u.deaf {
            " [DEAF]"
        } else if u.self_mute || u.mute {
            " [MUTE]"
        } else {
            ""
        };
        let (icon, color) = if u.is_speaking {
            ("🔊", theme::STATUS_ONLINE)
        } else if Some(u.session) == voip.self_session {
            ("★", theme::HUD_CYAN)
        } else {
            ("•", theme::BONE_IVORY)
        };
        ui.label(
            RichText::new(format!("{}    {} {}{}", indent, icon, u.name, status))
                .color(color)
                .small(),
        );
    }

    let children: Vec<u32> = voip
        .channels
        .values()
        .filter(|c| c.parent_id == Some(channel_id) && c.id != channel_id)
        .map(|c| c.id)
        .collect();
    for child_id in children {
        render_channel_subtree(ui, voip, child_id, depth + 1, join_target);
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut VoipTabState,
    voip: &mut VoipService,
    config: &mut AppConfig,
) {
    voip.ensure_audio_devices_loaded();
    // Top ephemeral session card (credentials held in memory only)
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            theme::tab_kicker(ui, "VOIP");
            ui.label(
                RichText::new("48 kHz Pure-Rust Opus • Ephemeral Session: Credentials live in memory only, wiped on disconnect.")
                    .color(theme::BONE_MUTED)
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (txt, fg, bg) = match &voip.state {
                    VoipConnectionState::Disconnected => ("● Offline".to_string(), theme::BONE_MUTED, theme::VOID_PANEL),
                    VoipConnectionState::Connecting => ("● Connecting...".to_string(), theme::HUD_AMBER, theme::VOID_PANEL),
                    VoipConnectionState::Authenticating => ("● Authenticating...".to_string(), theme::HUD_CYAN, theme::VOID_PANEL),
                    VoipConnectionState::Connected => ("● Connected (Opus/TLS)".to_string(), theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG),
                    VoipConnectionState::Error(e) => (format!("● Error: {}", e), theme::CARTEL_ALERT, theme::CARTEL_CRIMSON_DIM),
                };
                theme::status_pill(ui, &txt, fg, bg, fg);
            });
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Host:").small());
            ui.add(egui::TextEdit::singleline(&mut state.host).desired_width(170.0).hint_text("mumble.alliance.net"));
            ui.label(RichText::new("Port:").small());
            ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));
            ui.label(RichText::new("Pilot:").small());
            ui.add(egui::TextEdit::singleline(&mut state.username).desired_width(140.0).hint_text("PilotName"));
            ui.label(RichText::new("Password:").small());
            ui.add(egui::TextEdit::singleline(&mut state.password).password(true).desired_width(120.0));
            ui.label(RichText::new("Tokens:").small());
            ui.add(
                egui::TextEdit::singleline(&mut state.tokens_input)
                    .password(true)
                    .desired_width(120.0)
                    .hint_text("ACL tokens (comma)"),
            );
        });

        ui.horizontal(|ui| {
            ui.label(RichText::new("Channel:").small());
            let ch_w = (ui.available_width() - 330.0).max(160.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.auto_channel)
                    .desired_width(ch_w)
                    .hint_text("Fleet 1 / Alpha (auto-join, blank for root)"),
            );
            ui.checkbox(&mut state.allow_self_signed, "Allow Self-Signed TLS")
                .on_hover_text("WARNING: Disables TLS certificate verification. Only enable for trusted alliance self-signed Mumble servers (MITM risk).");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Disconnect")).clicked() {
                    voip.disconnect();
                    state.password.clear();
                    state.tokens_input.clear();
                }
                if ui.add(theme::crimson_button("Connect")).clicked()
                    && !state.host.trim().is_empty()
                    && !state.username.trim().is_empty()
                {
                    let pw = std::mem::take(&mut state.password);
                    let raw_toks = std::mem::take(&mut state.tokens_input);
                    let tokens: Vec<String> = raw_toks
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    voip.connect_with_tokens(crate::subsystems::voip_mumble::VoipConnectParams {
                        host: state.host.clone(),
                        port: state.port,
                        username: state.username.clone(),
                        password: pw,
                        tokens,
                        auto_channel: state.auto_channel.clone(),
                        allow_self_signed: state.allow_self_signed,
                    });
                }
            });
        });

        if let Some(ref audio_err) = voip.last_audio_error {
            ui.label(
                RichText::new(format!("⚠ Audio Device Warning: {}", audio_err))
                    .color(theme::HUD_AMBER)
                    .small(),
            );
        }
    });

    // Main 2-column split: Channels & Voice Controls (left) + Channel Text (right)
    ui.columns(2, |cols| {
        // Left: Channels & Pilots + Voice Controls
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.set_min_height(ui.available_height());
            ui.label(
                RichText::new("Channels & Pilots (double-click to join)")
                    .color(theme::BONE_WHITE)
                    .strong()
                    .small(),
            );

            let tree_h = (ui.available_height() - 160.0).max(120.0);
            let mut join_target = None;
            theme::well_frame().show(ui, |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), tree_h));
                ScrollArea::vertical().id_salt("voip_channels").max_height(tree_h).show(ui, |ui| {
                    ui.label(RichText::new("Channel / Pilot").color(theme::HUD_AMBER).strong().small());
                    ui.separator();
                    let roots: Vec<u32> = voip
                        .channels
                        .values()
                        .filter(|c| match c.parent_id {
                            None => true,
                            Some(pid) => pid == c.id || !voip.channels.contains_key(&pid),
                        })
                        .map(|c| c.id)
                        .collect();
                    for root_id in roots {
                        render_channel_subtree(ui, voip, root_id, 0, &mut join_target);
                    }
                });
            });
            if let Some(ch_id) = join_target {
                voip.join_channel(ch_id);
            }

            // Voice controls strip (TX mode, PTT/VAD/OpenMic, mute/deafen, volumes, mic/speaker meters, device pickers)
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("TX Mode:").color(theme::BONE_MUTED).small());
                let prev_mode = config.voip_tx_mode;
                egui::ComboBox::from_id_salt("voip_tx_mode_cb")
                    .selected_text(config.voip_tx_mode.label())
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut config.voip_tx_mode, VoipTxMode::Ptt, VoipTxMode::Ptt.label());
                        ui.selectable_value(&mut config.voip_tx_mode, VoipTxMode::Vad, VoipTxMode::Vad.label());
                        ui.selectable_value(&mut config.voip_tx_mode, VoipTxMode::OpenMic, VoipTxMode::OpenMic.label());
                    });
                if config.voip_tx_mode != prev_mode {
                    voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);
                    let _ = config.save();
                }
                if config.voip_tx_mode == VoipTxMode::Ptt {
                    ui.label(RichText::new("PTT Key:").color(theme::BONE_MUTED).small());
                    egui::ComboBox::from_id_salt("voip_ptt_key_cb")
                        .selected_text(&config.voip_ptt_key)
                        .width(115.0)
                        .show_ui(ui, |ui| {
                            for &k in PTT_KEY_OPTIONS {
                                if ui.selectable_value(&mut config.voip_ptt_key, k.to_string(), k).changed() {
                                    let _ = config.save();
                                }
                            }
                        });
                } else if config.voip_tx_mode == VoipTxMode::Vad {
                    ui.label(RichText::new("VAD:").color(theme::BONE_MUTED).small());
                    if ui
                        .add(
                            egui::Slider::new(&mut config.voip_vad_threshold, 0.005..=0.25)
                                .fixed_decimals(3),
                        )
                        .changed()
                    {
                        voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);
                        let _ = config.save();
                    }
                }
            });
            ui.horizontal(|ui| {
                let ptt_w = (ui.available_width() - 140.0).max(120.0);
                let ptt_lbl = match config.voip_tx_mode {
                    VoipTxMode::Ptt => {
                        if voip.ptt_active {
                            "🎙 TRANSMITTING (HOLD)"
                        } else {
                            "🎙 Hold to Talk"
                        }
                    }
                    VoipTxMode::Vad => {
                        if voip.is_transmitting {
                            "🎙 VOICE ACTIVE (TX)"
                        } else {
                            "🎙 Voice Activation Ready"
                        }
                    }
                    VoipTxMode::OpenMic => {
                        if voip.self_mute || voip.self_deaf {
                            "🎙 Open Mic (Muted)"
                        } else {
                            "🎙 OPEN MIC LIVE"
                        }
                    }
                };
                let ptt_btn = ui.add_sized(egui::vec2(ptt_w, 28.0), theme::crimson_button(ptt_lbl));
                if config.voip_tx_mode == VoipTxMode::Ptt {
                    let global_held = is_global_ptt_key_pressed(&config.voip_ptt_key);
                    voip.set_ptt_active(ptt_btn.is_pointer_button_down_on() || global_held);
                } else {
                    voip.set_ptt_active(false);
                }

                if ui
                    .selectable_label(voip.self_mute, if voip.self_mute { "🔇 Muted" } else { "Mute" })
                    .clicked()
                {
                    voip.set_mute_deaf(!voip.self_mute, voip.self_deaf);
                }
                if ui
                    .selectable_label(voip.self_deaf, if voip.self_deaf { "🔕 Deaf" } else { "Deafen" })
                    .clicked()
                {
                    voip.set_mute_deaf(voip.self_mute, !voip.self_deaf);
                }
            });

            // Input / Output gain sliders (persisted to AppConfig)
            ui.horizontal(|ui| {
                let mut in_vol = voip.input_volume_pct;
                let mut out_vol = voip.output_volume_pct;
                ui.label(RichText::new("In:").small());
                let in_changed = ui
                    .add(egui::Slider::new(&mut in_vol, 0..=100).suffix("%").show_value(true))
                    .changed();
                ui.label(RichText::new("Out:").small());
                let out_changed = ui
                    .add(egui::Slider::new(&mut out_vol, 0..=100).suffix("%").show_value(true))
                    .changed();
                if in_changed || out_changed {
                    voip.set_volumes(in_vol, out_vol);
                    config.voip_input_gain_pct = in_vol;
                    config.voip_output_gain_pct = out_vol;
                    let _ = config.save();
                }
            });

            // Live outbound Mic & inbound Speaker meters
            ui.horizontal(|ui| {
                let half_w = ((ui.available_width() - 78.0) * 0.5).max(60.0);
                ui.label(RichText::new("Mic:").small());
                ui.add(
                    ProgressBar::new(voip.mic_level)
                        .desired_width(half_w)
                        .desired_height(6.0)
                        .fill(if voip.ptt_active || voip.is_transmitting {
                            theme::STATUS_ONLINE
                        } else {
                            theme::HUD_CYAN
                        }),
                );
                ui.label(RichText::new("Spk:").small());
                ui.add(
                    ProgressBar::new(voip.inbound_level)
                        .desired_width(half_w)
                        .desired_height(6.0)
                        .fill(theme::HUD_AMBER),
                );
            });

            ui.horizontal(|ui| {
                let dev_w = ((ui.available_width() - 42.0) * 0.5).max(100.0);
                let mut dev_changed = false;
                egui::ComboBox::from_id_salt("voip_in_dev")
                    .selected_text(&voip.selected_input)
                    .width(dev_w)
                    .show_ui(ui, |ui| {
                        for dev in voip.input_devices.clone() {
                            if ui.selectable_label(voip.selected_input == dev, &dev).clicked() {
                                voip.selected_input = dev;
                                dev_changed = true;
                            }
                        }
                    });
                egui::ComboBox::from_id_salt("voip_out_dev")
                    .selected_text(&voip.selected_output)
                    .width(dev_w)
                    .show_ui(ui, |ui| {
                        for dev in voip.output_devices.clone() {
                            if ui.selectable_label(voip.selected_output == dev, &dev).clicked() {
                                voip.selected_output = dev;
                                dev_changed = true;
                            }
                        }
                    });
                if dev_changed && voip.state == VoipConnectionState::Connected {
                    voip.restart_audio_streams();
                }
                if ui.add(theme::slate_button("↻")).clicked() {
                    voip.refresh_audio_devices();
                }
            });
        });

        // Right: Channel text chat
        theme::card_frame().show(&mut cols[1], |ui| {
            ui.set_min_height(ui.available_height());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Channel Text").color(theme::BONE_WHITE).strong().small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::slate_button("Clear View")).clicked() {
                        voip.text_messages.clear();
                    }
                    if ui.add(theme::slate_button("Demo Msg")).clicked() {
                        voip.text_messages.push_front(MumbleTextMsg {
                            timestamp: chrono::Utc::now().format("%H:%M:%S").to_string(),
                            sender: "FleetCommander".to_string(),
                            body: "Check comms — align to staging gate, hold cloak on jump.".to_string(),
                            is_self: false,
                        });
                    }
                });
            });

            let chat_h = (ui.available_height() - 36.0).max(160.0);
            theme::well_frame().show(ui, |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), chat_h));
                ScrollArea::vertical().id_salt("voip_chat_well").max_height(chat_h).show(ui, |ui| {
                    if voip.text_messages.is_empty() && voip.logs.is_empty() {
                        ui.label(
                            RichText::new("VOIP ready (48 kHz Pure-Rust Opus). Enter alliance Mumble host and pilot name to connect.")
                                .color(theme::BONE_MUTED)
                                .italics()
                                .small(),
                        );
                    }
                    for m in &voip.text_messages {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("[{}]", m.timestamp)).color(theme::BONE_MUTED).small());
                            let name_color = if m.is_self { theme::HUD_AMBER } else { theme::HUD_CYAN };
                            ui.label(RichText::new(format!("{}:", m.sender)).color(name_color).small());
                            for tok in m.body.split_whitespace() {
                                if tok.starts_with("https://") || tok.starts_with("http://") {
                                    ui.hyperlink_to(RichText::new(tok).small(), tok);
                                } else {
                                    ui.label(RichText::new(tok).small());
                                }
                            }
                        });
                    }
                    for l in voip.logs.iter().take(6) {
                        ui.label(RichText::new(l).monospace().color(theme::BONE_MUTED).small());
                    }
                });
            });

            ui.horizontal(|ui| {
                let w = (ui.available_width() - 70.0).max(120.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut state.chat_input)
                        .desired_width(w)
                        .hint_text("Message active channel... (Enter to send)"),
                );
                if (ui.add(theme::crimson_button("Send")).clicked()
                    || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                    && !state.chat_input.trim().is_empty()
                {
                    voip.send_channel_text(&state.chat_input);
                    state.chat_input.clear();
                }
            });
        });
    });
}
