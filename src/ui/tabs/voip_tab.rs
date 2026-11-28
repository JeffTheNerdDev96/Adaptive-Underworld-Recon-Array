// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 10: Built-In Mumble VOIP Client (Zero AI)
// OPSEC: Credentials are ephemeral (volatile RAM only), wiped on disconnect.

use crate::subsystems::voip_mumble::{VoipConnectionState, VoipService};
use crate::ui::theme;
use egui::{ProgressBar, RichText, ScrollArea};

pub struct VoipTabState {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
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
            allow_self_signed: false,
            chat_input: String::new(),
        }
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    ui.horizontal(|ui| {
        theme::section_heading(ui, "MUMBLE VOIP COMMS");
        ui.separator();
        let (txt, col) = match &voip.state {
            VoipConnectionState::Disconnected => ("DISCONNECTED".to_string(), theme::BONE_MUTED),
            VoipConnectionState::Connecting => ("CONNECTING...".to_string(), theme::HUD_AMBER),
            VoipConnectionState::Connected => ("CONNECTED (TLS)".to_string(), theme::STATUS_ONLINE),
            VoipConnectionState::Error(e) => (format!("ERROR: {}", e), theme::CARTEL_ALERT),
        };
        ui.label(RichText::new(txt).color(col).strong());
    });

    ui.label(
        RichText::new("OPSEC: Mumble credentials are volatile RAM only and wiped on disconnect. Self-signed servers require explicit opt-in.")
            .color(theme::BONE_MUTED)
            .small(),
    );

    ui.horizontal_wrapped(|ui| {
        ui.label("Server:");
        ui.add(egui::TextEdit::singleline(&mut state.host).desired_width(150.0).hint_text("mumble.alliance.org"));
        ui.label("Port:");
        ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));
        ui.label("User:");
        ui.add(egui::TextEdit::singleline(&mut state.username).desired_width(120.0));
        ui.label("Pass:");
        ui.add(egui::TextEdit::singleline(&mut state.password).password(true).desired_width(100.0));
        ui.checkbox(&mut state.allow_self_signed, "Allow Self-Signed Cert");

        if voip.state == VoipConnectionState::Connected || voip.state == VoipConnectionState::Connecting {
            if ui.button("Disconnect").clicked() {
                voip.disconnect();
                state.password.clear();
            }
        } else if ui.button("Connect").clicked() && !state.host.trim().is_empty() && !state.username.trim().is_empty() {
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

    ui.separator();

    // Audio Controls & Live Mic Level Meter
    ui.horizontal_wrapped(|ui| {
        let ptt_btn = ui.button(if voip.ptt_active { "🎙 TRANSMITTING (HOLD)" } else { "🎙 Hold-to-Talk (PTT)" });
        voip.ptt_active = ptt_btn.is_pointer_button_down_on();

        if ui
            .selectable_label(voip.self_mute, if voip.self_mute { "🔇 Muted" } else { "🔊 Mic Live" })
            .clicked()
        {
            voip.set_mute_deaf(!voip.self_mute, voip.self_deaf);
        }
        if ui
            .selectable_label(voip.self_deaf, if voip.self_deaf { "🔕 Deafened" } else { "🎧 Audio On" })
            .clicked()
        {
            voip.set_mute_deaf(voip.self_mute, !voip.self_deaf);
        }

        ui.separator();
        ui.label("Mic Level:");
        ui.add(
            ProgressBar::new(voip.mic_level)
                .desired_width(120.0)
                .fill(theme::STATUS_ONLINE),
        );

        if ui.button("Refresh Devices").clicked() {
            voip.refresh_audio_devices();
        }
    });

    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt("voip_in_dev")
            .selected_text(format!("Input: {}", voip.selected_input))
            .show_ui(ui, |ui| {
                for dev in voip.input_devices.clone() {
                    if ui.selectable_label(voip.selected_input == dev, &dev).clicked() {
                        voip.selected_input = dev;
                    }
                }
            });
        egui::ComboBox::from_id_salt("voip_out_dev")
            .selected_text(format!("Output: {}", voip.selected_output))
            .show_ui(ui, |ui| {
                for dev in voip.output_devices.clone() {
                    if ui.selectable_label(voip.selected_output == dev, &dev).clicked() {
                        voip.selected_output = dev;
                    }
                }
            });
    });

    ui.separator();

    ui.columns(2, |cols| {
        cols[0].label(RichText::new("CHANNELS & PILOTS (Double-click to join)").color(theme::HUD_AMBER).strong());
        let mut join_target = None;
        ScrollArea::vertical()
            .id_salt("voip_channels")
            .max_height(cols[0].available_height() - 10.0)
            .show(&mut cols[0], |ui| {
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
                        ui.label(format!("    • {}{}", u.name, status));
                    }
                }
            });
        if let Some(ch_id) = join_target {
            voip.join_channel(ch_id);
        }

        cols[1].label(RichText::new("CHANNEL TEXT CHAT & LOGS").color(theme::HUD_AMBER).strong());
        ScrollArea::vertical()
            .id_salt("voip_chat")
            .max_height(cols[1].available_height() - 48.0)
            .show(&mut cols[1], |ui| {
                for m in &voip.text_messages {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(&m.timestamp).color(theme::BONE_MUTED).small());
                        ui.label(RichText::new(format!("{}:", m.sender)).color(theme::HUD_CYAN));
                        ui.label(&m.body);
                    });
                }
                for l in voip.logs.iter().take(6) {
                    ui.label(RichText::new(l).monospace().color(theme::BONE_MUTED).small());
                }
            });

        cols[1].horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.chat_input)
                    .desired_width(ui.available_width() - 64.0)
                    .hint_text("Send channel text..."),
            );
            if (ui.button("Send").clicked()
                || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                && !state.chat_input.trim().is_empty()
            {
                voip.send_channel_text(&state.chat_input);
                state.chat_input.clear();
            }
        });
    });
}
