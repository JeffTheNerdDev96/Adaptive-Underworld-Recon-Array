// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 9: Alliance XMPP / Jabber Tactical Messaging & Broadcast Pings (Zero AI)
// OPSEC: Credentials are held strictly in volatile memory and never saved.

use crate::subsystems::xmpp_chat::{PingUrgency, XmppConnectionState, XmppService};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};

pub struct XmppTabState {
    pub jid: String,
    pub password: String,
    pub host_override: String,
    pub port: u16,
    pub room_input: String,
    pub active_target: String,
    pub is_muc_target: bool,
    pub compose_msg: String,
}

impl Default for XmppTabState {
    fn default() -> Self {
        Self {
            jid: String::new(),
            password: String::new(),
            host_override: String::new(),
            port: 5222,
            room_input: String::new(),
            active_target: String::new(),
            is_muc_target: true,
            compose_msg: String::new(),
        }
    }
}

fn urgency_color(u: PingUrgency) -> Color32 {
    match u {
        PingUrgency::Cta => theme::CARTEL_ALERT,
        PingUrgency::StratOp => Color32::from_rgb(0xEA, 0x58, 0x0C),
        PingUrgency::Formup => theme::HUD_AMBER,
        PingUrgency::Intel => theme::HUD_CYAN,
        PingUrgency::Normal => theme::BONE_IVORY,
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut XmppTabState, xmpp: &mut XmppService) {
    ui.horizontal(|ui| {
        theme::section_heading(ui, "ALLIANCE XMPP / BROADCAST PINGS");
        ui.separator();
        let (st_txt, st_col) = match &xmpp.state {
            XmppConnectionState::Disconnected => ("DISCONNECTED".to_string(), theme::BONE_MUTED),
            XmppConnectionState::Connecting => ("CONNECTING (TLS)...".to_string(), theme::HUD_AMBER),
            XmppConnectionState::Connected => ("CONNECTED (TLS)".to_string(), theme::STATUS_ONLINE),
            XmppConnectionState::Error(e) => (format!("ERROR: {}", e), theme::CARTEL_ALERT),
        };
        ui.label(RichText::new(st_txt).color(st_col).strong());
    });

    ui.label(
        RichText::new("OPSEC: Credentials are ephemeral (volatile RAM only), wiped on disconnect, and never saved to disk.")
            .color(theme::BONE_MUTED)
            .small(),
    );

    ui.add_space(4.0);

    // Ephemeral Connection Bar
    ui.horizontal_wrapped(|ui| {
        ui.label("JID:");
        ui.add(egui::TextEdit::singleline(&mut state.jid).desired_width(180.0).hint_text("pilot@alliance.org"));
        ui.label("Pass:");
        ui.add(egui::TextEdit::singleline(&mut state.password).password(true).desired_width(120.0));
        ui.label("Host (opt):");
        ui.add(egui::TextEdit::singleline(&mut state.host_override).desired_width(120.0));
        ui.label("Port:");
        ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));

        if xmpp.state == XmppConnectionState::Connected || xmpp.state == XmppConnectionState::Connecting {
            if ui.button("Disconnect").clicked() {
                xmpp.disconnect();
                state.password.clear();
            }
        } else if ui.button("Connect (STARTTLS)").clicked() && !state.jid.trim().is_empty() {
            let pw = std::mem::take(&mut state.password);
            xmpp.connect(
                state.jid.clone(),
                pw,
                state.host_override.clone(),
                state.port,
                Vec::new(),
            );
        }
    });

    ui.separator();

    ui.horizontal(|ui| {
        ui.label("Join MUC Room:");
        ui.add(egui::TextEdit::singleline(&mut state.room_input).desired_width(220.0).hint_text("fleet@conference.alliance.org"));
        if ui.button("Join").clicked() && !state.room_input.trim().is_empty() {
            let nick = state.jid.split('@').next().unwrap_or("Pilot");
            xmpp.join_room(state.room_input.trim(), nick);
            state.active_target = state.room_input.trim().to_string();
            state.is_muc_target = true;
            state.room_input.clear();
        }
    });

    ui.add_space(4.0);

    ScrollArea::vertical()
        .id_salt("xmpp_feed")
        .max_height(ui.available_height() - 60.0)
        .show(ui, |ui| {
            for msg in &xmpp.messages {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(&msg.timestamp).color(theme::BONE_MUTED).small());
                    ui.label(
                        RichText::new(format!("[{}]", msg.urgency.as_str()))
                            .color(urgency_color(msg.urgency))
                            .strong()
                            .small(),
                    );
                    ui.label(RichText::new(format!("{} / {}:", msg.room_or_peer, msg.sender)).color(theme::HUD_CYAN));
                    ui.label(RichText::new(&msg.body).color(theme::BONE_WHITE));
                });
                ui.separator();
            }
            if !xmpp.logs.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new("Connection Log:").color(theme::BONE_MUTED).small());
                for l in xmpp.logs.iter().take(6) {
                    ui.label(RichText::new(l).monospace().color(theme::BONE_MUTED).small());
                }
            }
        });

    ui.separator();
    ui.horizontal(|ui| {
        ui.label("To:");
        ui.add(egui::TextEdit::singleline(&mut state.active_target).desired_width(160.0));
        ui.checkbox(&mut state.is_muc_target, "MUC");
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.compose_msg)
                .desired_width(ui.available_width() - 80.0)
                .hint_text("Message..."),
        );
        if (ui.button("Send").clicked()
            || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
            && !state.compose_msg.trim().is_empty()
            && !state.active_target.trim().is_empty()
        {
            xmpp.send_message(&state.active_target, &state.compose_msg, state.is_muc_target);
            state.compose_msg.clear();
        }
    });
}
