// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 10: Built-In Mumble VOIP Client (v1.0-beta layout, zero AI buttons)

use crate::subsystems::voip_mumble::{MumbleTextMsg, VoipConnectionState, VoipService};
use crate::ui::theme;
use egui::{ProgressBar, RichText, ScrollArea};

pub struct VoipTabState {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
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
            auto_channel: String::new(),
            allow_self_signed: false,
            chat_input: String::new(),
        }
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    // Top Ephemeral Session Card matching v1.0-beta
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            theme::tab_kicker(ui, "VOIP");
            ui.label(
                RichText::new("Ephemeral Session: Credentials live in memory only, wiped on disconnect.")
                    .color(theme::BONE_MUTED)
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (txt, fg, bg) = match &voip.state {
                    VoipConnectionState::Disconnected => ("● Offline".to_string(), theme::BONE_MUTED, theme::VOID_PANEL),
                    VoipConnectionState::Connecting => ("● Connecting...".to_string(), theme::HUD_AMBER, theme::VOID_PANEL),
                    VoipConnectionState::Connected => ("● Connected (TLS)".to_string(), theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG),
                    VoipConnectionState::Error(e) => (format!("● Error: {}", e), theme::CARTEL_ALERT, theme::CARTEL_CRIMSON_DIM),
                };
                theme::status_pill(ui, &txt, fg, bg, fg);
            });
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Host:").small());
            ui.add(egui::TextEdit::singleline(&mut state.host).desired_width(180.0).hint_text("mumble.alliance.net"));
            ui.label(RichText::new("Port:").small());
            ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));
            ui.label(RichText::new("Pilot:").small());
            ui.add(egui::TextEdit::singleline(&mut state.username).desired_width(160.0).hint_text("PilotName"));
            ui.label(RichText::new("Password:").small());
            ui.add(egui::TextEdit::singleline(&mut state.password).password(true).desired_width(150.0));
        });

        ui.horizontal(|ui| {
            ui.label(RichText::new("Channel:").small());
            let ch_w = (ui.available_width() - 330.0).max(160.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.auto_channel)
                    .desired_width(ch_w)
                    .hint_text("Fleet 1 (auto-join, blank for root)"),
            );
            ui.checkbox(&mut state.allow_self_signed, "Allow Self-Signed TLS");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Disconnect")).clicked() {
                    voip.disconnect();
                    state.password.clear();
                }
                if ui.add(theme::crimson_button("Connect")).clicked()
                    && !state.host.trim().is_empty()
                    && !state.username.trim().is_empty()
                {
                    let pw = std::mem::take(&mut state.password);
                    voip.connect(
                        state.host.clone(),
                        state.port,
                        state.username.clone(),
                        pw,
                        state.allow_self_signed,
                    );
                }
            });
        });
    });

    // Main 2-column split: Channels & Voice Controls (left) + Channel Text (right)
    ui.columns(2, |cols| {
        // Left: Channels & Pilots + Voice Controls
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.set_min_height(ui.available_height());
            ui.label(RichText::new("Channels & Pilots (double-click to join)").color(theme::BONE_WHITE).strong().small());

            let tree_h = (ui.available_height() - 118.0).max(130.0);
            let mut join_target = None;
            theme::well_frame().show(ui, |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), tree_h));
                ScrollArea::vertical().id_salt("voip_channels").max_height(tree_h).show(ui, |ui| {
                    ui.label(RichText::new("Channel / Pilot").color(theme::HUD_AMBER).strong().small());
                    ui.separator();
                    for ch in voip.channels.values() {
                        let is_cur = ch.id == voip.current_channel_id;
                        let resp = ui.selectable_label(is_cur, format!("📁 {}", ch.name));
                        if resp.double_clicked() {
                            join_target = Some(ch.id);
                        }
                        for u in voip.users.values().filter(|u| u.channel_id == ch.id) {
                            let status = if u.self_deaf {
                                " [DEAF]"
                            } else if u.self_mute {
                                " [MUTE]"
                            } else {
                                ""
                            };
                            ui.label(RichText::new(format!("    • {}{}", u.name, status)).small());
                        }
                    }
                });
            });
            if let Some(ch_id) = join_target {
                voip.join_channel(ch_id);
            }

            // Voice Controls strip matching v1.0-beta
            ui.label(RichText::new("Voice Controls").color(theme::BONE_IVORY).small().strong());
            ui.horizontal(|ui| {
                let ptt_w = (ui.available_width() - 140.0).max(120.0);
                let ptt_lbl = if voip.ptt_active {
                    "🎙 TRANSMITTING (HOLD)"
                } else {
                    "🎙 Hold to Talk"
                };
                let ptt_btn = ui.add_sized(egui::vec2(ptt_w, 28.0), theme::crimson_button(ptt_lbl));
                voip.ptt_active = ptt_btn.is_pointer_button_down_on();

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

            ui.horizontal(|ui| {
                ui.label(RichText::new("Mic:").small());
                ui.add(
                    ProgressBar::new(voip.mic_level)
                        .desired_width(ui.available_width() - 10.0)
                        .desired_height(6.0)
                        .fill(theme::HUD_CYAN),
                );
            });

            ui.horizontal(|ui| {
                let dev_w = ((ui.available_width() - 42.0) * 0.5).max(100.0);
                egui::ComboBox::from_id_salt("voip_in_dev")
                    .selected_text(&voip.selected_input)
                    .width(dev_w)
                    .show_ui(ui, |ui| {
                        for dev in voip.input_devices.clone() {
                            if ui.selectable_label(voip.selected_input == dev, &dev).clicked() {
                                voip.selected_input = dev;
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
                            }
                        }
                    });
                if ui.add(theme::slate_button("↻")).clicked() {
                    voip.refresh_audio_devices();
                }
            });
        });

        // Right: Channel Text Chat (zero AI button)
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
                            RichText::new("VOIP ready. Enter alliance Mumble host and pilot name to connect.")
                                .color(theme::BONE_MUTED)
                                .italics()
                                .small(),
                        );
                    }
                    for m in &voip.text_messages {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(format!("[{}]", m.timestamp)).color(theme::BONE_MUTED).small());
                            ui.label(RichText::new(format!("{}:", m.sender)).color(theme::HUD_CYAN).small());
                            ui.label(RichText::new(&m.body).small());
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
