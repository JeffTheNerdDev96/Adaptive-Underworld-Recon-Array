// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 9: Alliance XMPP / Broadcast Pings (v1.0-beta layout, zero AI buttons)

use crate::subsystems::xmpp_chat::{PingUrgency, XmppConnectionState, XmppMessage, XmppService};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};

pub struct XmppTabState {
    pub jid: String,
    pub password: String,
    pub host_override: String,
    pub port: u16,
    pub direct_tls: bool,
    pub filter_channels: String,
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
            direct_tls: false,
            filter_channels: String::new(),
            room_input: String::new(),
            active_target: "Alliance Broadcasts".to_string(),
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
    // Top Ephemeral Session Card matching v1.0-beta
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            theme::tab_kicker(ui, "XMPP");
            ui.label(
                RichText::new("Ephemeral Session: Credentials exist in volatile memory only and are never saved to disk.")
                    .color(theme::BONE_MUTED)
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (txt, fg, bg) = match &xmpp.state {
                    XmppConnectionState::Disconnected => ("● Offline".to_string(), theme::BONE_MUTED, theme::VOID_PANEL),
                    XmppConnectionState::Connecting => ("● Connecting...".to_string(), theme::HUD_AMBER, theme::VOID_PANEL),
                    XmppConnectionState::Connected => ("● Connected (TLS)".to_string(), theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG),
                    XmppConnectionState::Error(e) => (format!("● Error: {}", e), theme::CARTEL_ALERT, theme::CARTEL_CRIMSON_DIM),
                };
                theme::status_pill(ui, &txt, fg, bg, fg);
            });
        });

        ui.horizontal(|ui| {
            ui.label(RichText::new("Pilot JID:").small());
            ui.add(egui::TextEdit::singleline(&mut state.jid).desired_width(240.0).hint_text("pilot@example.com"));
            ui.label(RichText::new("Password:").small());
            ui.add(egui::TextEdit::singleline(&mut state.password).password(true).desired_width(220.0));
        });

        ui.horizontal(|ui| {
            ui.label(RichText::new("Host:").small());
            ui.add(egui::TextEdit::singleline(&mut state.host_override).desired_width(240.0).hint_text("Optional host"));
            ui.label(RichText::new("Port:").small());
            ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));
            if ui.checkbox(&mut state.direct_tls, "Direct TLS").changed() {
                if state.direct_tls && state.port == 5222 {
                    state.port = 5223;
                } else if !state.direct_tls && state.port == 5223 {
                    state.port = 5222;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if xmpp.state == XmppConnectionState::Connected || xmpp.state == XmppConnectionState::Connecting {
                    if ui.add(theme::slate_button("Disconnect")).clicked() {
                        xmpp.disconnect();
                        state.password.clear();
                    }
                } else if ui.add(theme::crimson_button("Connect")).clicked() && !state.jid.trim().is_empty() {
                    let pw = std::mem::take(&mut state.password);
                    xmpp.connect(
                        state.jid.clone(),
                        pw,
                        state.host_override.clone(),
                        state.port,
                        state.direct_tls,
                        Vec::new(),
                    );
                }
            });
        });
    });

    // Main 2-column split: Left Channels Sidebar (30%) + Right Stream (70%)
    let left_w = (ui.available_width() * 0.30).clamp(220.0, 320.0);
    egui::SidePanel::left("xmpp_left_sidebar")
        .resizable(true)
        .default_width(left_w)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 0, right: 8, top: 0, bottom: 0 }))
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ui.add(
                    egui::TextEdit::singleline(&mut state.filter_channels)
                        .desired_width(f32::INFINITY)
                        .hint_text("Filter channels or pilots..."),
                );

                let list_h = (ui.available_height() - 62.0).max(140.0);
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), list_h));
                    ScrollArea::vertical().id_salt("xmpp_rooms_tree").max_height(list_h).show(ui, |ui| {
                        ui.collapsing(RichText::new("Alliance Channels & Bookmarks").color(theme::CARTEL_VERMILION).small(), |ui| {
                            for room in &xmpp.joined_rooms {
                                if ui.selectable_label(state.active_target == *room, room).clicked() {
                                    state.active_target = room.clone();
                                    state.is_muc_target = true;
                                }
                            }
                        });
                        ui.collapsing(RichText::new("Direct Chats & Contacts").color(theme::HUD_CYAN).small(), |ui| {
                            for peer in &xmpp.roster {
                                if ui.selectable_label(state.active_target == *peer, peer).clicked() {
                                    state.active_target = peer.clone();
                                    state.is_muc_target = false;
                                }
                            }
                        });
                    });
                });

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.room_input)
                            .desired_width((ui.available_width() - 56.0).max(100.0))
                            .hint_text("room@conference.domain"),
                    );
                    if ui.add(theme::slate_button("Join")).clicked() && !state.room_input.trim().is_empty() {
                        let nick = state.jid.split('@').next().unwrap_or("Pilot");
                        xmpp.join_room(state.room_input.trim(), nick);
                        state.active_target = state.room_input.trim().to_string();
                        state.is_muc_target = true;
                        state.room_input.clear();
                    }
                });

                if ui
                    .add_sized(egui::vec2(ui.available_width(), 24.0), theme::slate_button("Simulate Ping"))
                    .clicked()
                {
                    xmpp.messages.push_front(XmppMessage {
                        timestamp: chrono::Utc::now().format("%H:%M:%S").to_string(),
                        room_or_peer: "fleet@conference.alliance.org".to_string(),
                        sender: "FC_Director".to_string(),
                        body: "STRATOP FORMUP: Cynabal / Muninn fleet forming in staging — armor timer in 25m, x up!".to_string(),
                        urgency: PingUrgency::StratOp,
                        is_muc: true,
                    });
                }
            });
        });

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Stream: {}", state.active_target))
                            .color(theme::BONE_WHITE)
                            .strong()
                            .small(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(theme::slate_button("Clear View")).clicked() {
                            xmpp.messages.clear();
                        }
                    });
                });

                let feed_h = (ui.available_height() - 36.0).max(160.0);
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), feed_h));
                    ScrollArea::vertical().id_salt("xmpp_stream_well").max_height(feed_h).show(ui, |ui| {
                        if xmpp.messages.is_empty() && xmpp.logs.is_empty() {
                            ui.label(
                                RichText::new("XMPP client ready. Enter alliance JID and password to establish TLS connection.")
                                    .color(theme::BONE_MUTED)
                                    .italics()
                                    .small(),
                            );
                        }
                        for msg in &xmpp.messages {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(format!("[{}]", msg.timestamp)).color(theme::BONE_MUTED).small());
                                ui.label(
                                    RichText::new(format!("[{}]", msg.urgency.as_str()))
                                        .color(urgency_color(msg.urgency))
                                        .strong()
                                        .small(),
                                );
                                ui.label(RichText::new(format!("{}:", msg.sender)).color(theme::HUD_CYAN).small());
                                ui.label(RichText::new(&msg.body).color(theme::BONE_WHITE).small());
                            });
                            ui.separator();
                        }
                        for l in xmpp.logs.iter().take(6) {
                            ui.label(RichText::new(l).monospace().color(theme::BONE_MUTED).small());
                        }
                    });
                });

                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 72.0).max(120.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut state.compose_msg)
                            .desired_width(w)
                            .hint_text("Compose message to active channel or pilot... (Enter to send)"),
                    );
                    if (ui.add(theme::crimson_button("Send")).clicked()
                        || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
                        && !state.compose_msg.trim().is_empty()
                    {
                        xmpp.send_message(&state.active_target, &state.compose_msg, state.is_muc_target);
                        state.compose_msg.clear();
                    }
                });
            });
        });
}
