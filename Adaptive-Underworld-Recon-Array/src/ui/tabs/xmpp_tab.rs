// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 9: Alliance XMPP & Broadcast Pings

use crate::core::events::{AppEvent, EventBus};
use crate::subsystems::xmpp_chat::{
    parse_broadcast_ping, PingUrgency, XmppConnectionState, XmppMessage, XmppService,
};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};

pub struct XmppTabState {
    pub jid: String,
    pub password: String,
    pub host_override: String,
    pub port: u16,
    pub direct_tls: bool,
    pub allow_self_signed: bool,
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
            allow_self_signed: false,
            filter_channels: String::new(),
            room_input: String::new(),
            active_target: "All Streams".to_string(),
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
        PingUrgency::StandDown => theme::STATUS_ONLINE,
        PingUrgency::Normal => theme::BONE_IVORY,
    }
}

fn presence_dot(p: &str) -> (&'static str, Color32) {
    match p.to_ascii_lowercase().as_str() {
        "available" | "chat" => ("●", theme::STATUS_ONLINE),
        "away" | "xa" => ("●", theme::HUD_AMBER),
        "dnd" => ("●", theme::CARTEL_ALERT),
        _ => ("○", theme::BONE_MUTED),
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut XmppTabState, xmpp: &mut XmppService, bus: &EventBus) {
    // Top ephemeral session card (credentials held in memory only)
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
            ui.add(egui::TextEdit::singleline(&mut state.host_override).desired_width(200.0).hint_text("Optional host"));
            ui.label(RichText::new("Port:").small());
            ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));
            if ui.checkbox(&mut state.direct_tls, "Direct TLS").changed() {
                if state.direct_tls && state.port == 5222 {
                    state.port = 5223;
                } else if !state.direct_tls && state.port == 5223 {
                    state.port = 5222;
                }
            }
            ui.checkbox(&mut state.allow_self_signed, "Allow Self-Signed TLS");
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
                        state.allow_self_signed,
                        Vec::new(),
                    );
                }
            });
        });
    });

    // Main 2-column split: Left Channels Sidebar (30%) + Right Stream (70%)
    let left_w = (ui.available_width() * 0.30).clamp(220.0, 320.0);
    let filter_q = state.filter_channels.trim().to_ascii_lowercase();
    let nick_default = state.jid.split('@').next().unwrap_or("Pilot").to_string();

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

                let list_h = (ui.available_height() - 88.0).max(140.0);
                let mut leave_room_target: Option<String> = None;
                let mut join_room_target: Option<String> = None;

                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), list_h));
                    ScrollArea::vertical().id_salt("xmpp_rooms_tree").max_height(list_h).show(ui, |ui| {
                        if ui
                            .selectable_label(state.active_target == "All Streams", "📡 All Streams")
                            .clicked()
                        {
                            state.active_target = "All Streams".to_string();
                            state.is_muc_target = true;
                        }
                        ui.separator();

                        egui::CollapsingHeader::new(
                            RichText::new("Alliance Channels & Bookmarks").color(theme::CARTEL_VERMILION).small(),
                        )
                        .default_open(true)
                        .show(ui, |ui| {
                            for room in &xmpp.joined_rooms {
                                if !filter_q.is_empty() && !room.to_ascii_lowercase().contains(&filter_q) {
                                    continue;
                                }
                                ui.horizontal(|ui| {
                                    if ui.selectable_label(state.active_target == *room, room).clicked() {
                                        state.active_target = room.clone();
                                        state.is_muc_target = true;
                                    }
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.small_button("×").on_hover_text("Leave room").clicked() {
                                            leave_room_target = Some(room.clone());
                                        }
                                    });
                                });
                            }
                            for bm in xmpp.bookmarked_rooms.values() {
                                if xmpp.joined_rooms.iter().any(|r| r.eq_ignore_ascii_case(&bm.jid)) {
                                    continue;
                                }
                                if !filter_q.is_empty()
                                    && !bm.jid.to_ascii_lowercase().contains(&filter_q)
                                    && !bm.name.to_ascii_lowercase().contains(&filter_q)
                                {
                                    continue;
                                }
                                if ui
                                    .selectable_label(false, format!("★ {} (join)", bm.name))
                                    .clicked()
                                {
                                    join_room_target = Some(bm.jid.clone());
                                }
                            }
                        });

                        egui::CollapsingHeader::new(
                            RichText::new(format!("Server Room Directory ({})", xmpp.directory_rooms.len()))
                                .color(theme::HUD_AMBER)
                                .small(),
                        )
                        .default_open(false)
                        .show(ui, |ui| {
                            for dir in xmpp.directory_rooms.values() {
                                if !filter_q.is_empty()
                                    && !dir.jid.to_ascii_lowercase().contains(&filter_q)
                                    && !dir.name.to_ascii_lowercase().contains(&filter_q)
                                {
                                    continue;
                                }
                                if ui
                                    .selectable_label(state.active_target == dir.jid, format!("# {}", dir.name))
                                    .on_hover_text(&dir.jid)
                                    .clicked()
                                {
                                    join_room_target = Some(dir.jid.clone());
                                }
                            }
                        });

                        egui::CollapsingHeader::new(
                            RichText::new(format!("Direct Chats & Contacts ({})", xmpp.roster.len()))
                                .color(theme::HUD_CYAN)
                                .small(),
                        )
                        .default_open(true)
                        .show(ui, |ui| {
                            for contact in xmpp.roster.values() {
                                if !filter_q.is_empty()
                                    && !contact.jid.to_ascii_lowercase().contains(&filter_q)
                                    && !contact.name.to_ascii_lowercase().contains(&filter_q)
                                {
                                    continue;
                                }
                                let (dot, col) = presence_dot(&contact.presence);
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(dot).color(col).small());
                                    if ui
                                        .selectable_label(state.active_target == contact.jid, &contact.name)
                                        .on_hover_text(&contact.jid)
                                        .clicked()
                                    {
                                        state.active_target = contact.jid.clone();
                                        state.is_muc_target = false;
                                    }
                                });
                            }
                        });
                    });
                });

                if let Some(r) = leave_room_target {
                    xmpp.leave_room(&r, &nick_default);
                    if state.active_target == r {
                        state.active_target = "All Streams".to_string();
                    }
                }
                if let Some(r) = join_room_target {
                    xmpp.join_room(&r, &nick_default);
                    state.active_target = r;
                    state.is_muc_target = true;
                }

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.room_input)
                            .desired_width((ui.available_width() - 56.0).max(100.0))
                            .hint_text("room@conference.domain"),
                    );
                    if ui.add(theme::slate_button("Join")).clicked() && !state.room_input.trim().is_empty() {
                        let room = state.room_input.trim().to_string();
                        xmpp.join_room(&room, &nick_default);
                        state.active_target = room;
                        state.is_muc_target = true;
                        state.room_input.clear();
                    }
                });

                ui.horizontal(|ui| {
                    let half = ((ui.available_width() - 6.0) * 0.5).max(80.0);
                    if ui
                        .add_sized(egui::vec2(half, 24.0), theme::slate_button("Simulate Ping"))
                        .clicked()
                    {
                        let body = "*** ALLIANCE BROADCAST ***\nSTRATOP: Hostile Fortizar Timer in 1DQ1-A\nFC Name: FC_Director\nStaging: 1DQ1-A\nDoctrine: Cynabal / Muninn\nComms: Fleet 1 (Mumble)\nPAP: https://auth.alliance.net/pap/12345".to_string();
                        let broadcast = parse_broadcast_ping(&body);
                        xmpp.messages.push_front(XmppMessage {
                            timestamp: chrono::Utc::now().format("%H:%M:%S").to_string(),
                            room_or_peer: "broadcasts@conference.alliance.org".to_string(),
                            sender: "FC_Director".to_string(),
                            body,
                            urgency: PingUrgency::StratOp,
                            is_muc: true,
                            is_self: false,
                            broadcast,
                        });
                    }
                    if ui
                        .add_sized(egui::vec2(half, 24.0), theme::slate_button("↻ Directory"))
                        .clicked()
                    {
                        xmpp.refresh_directory();
                    }
                });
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
                        let show_all = state.active_target == "All Streams"
                            || state.active_target == "Alliance Broadcasts";
                        let filtered: Vec<&XmppMessage> = xmpp
                            .messages
                            .iter()
                            .filter(|m| show_all || m.room_or_peer.eq_ignore_ascii_case(&state.active_target))
                            .collect();

                        if filtered.is_empty() && xmpp.logs.is_empty() {
                            ui.label(
                                RichText::new("XMPP client ready. Enter alliance JID and password to establish TLS connection.")
                                    .color(theme::BONE_MUTED)
                                    .italics()
                                    .small(),
                            );
                        }
                        for msg in filtered {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(format!("[{}]", msg.timestamp)).color(theme::BONE_MUTED).small());
                                ui.label(
                                    RichText::new(format!("[{}]", msg.urgency.as_str()))
                                        .color(urgency_color(msg.urgency))
                                        .strong()
                                        .small(),
                                );
                                let sender_col = if msg.is_self { theme::HUD_AMBER } else { theme::HUD_CYAN };
                                ui.label(RichText::new(format!("{}:", msg.sender)).color(sender_col).small());
                                ui.label(RichText::new(&msg.body).color(theme::BONE_WHITE).small());
                            });
                            if let Some(ref b) = msg.broadcast {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("   ▸").color(theme::HUD_AMBER).small());
                                    if !b.fc_name.is_empty() {
                                        ui.label(RichText::new(format!("FC: {}", b.fc_name)).color(theme::HUD_AMBER).small());
                                    }
                                    if !b.staging_system.is_empty() {
                                        if ui
                                            .small_button(format!("📍 Staging: {}", b.staging_system))
                                            .on_hover_text("Focus system on Stargate Map")
                                            .clicked()
                                        {
                                            bus.publish(AppEvent::FocusSystemOnMap {
                                                system_name: b.staging_system.clone(),
                                            });
                                        }
                                    }
                                    if !b.doctrine.is_empty() {
                                        ui.label(RichText::new(format!("Doctrine: {}", b.doctrine)).color(theme::BONE_IVORY).small());
                                    }
                                    if !b.mumble_channel.is_empty() {
                                        if ui
                                            .small_button(format!("🎙 Comms: {}", b.mumble_channel))
                                            .on_hover_text("Join Mumble channel")
                                            .clicked()
                                        {
                                            bus.publish(AppEvent::JoinMumbleChannel {
                                                channel_path: b.mumble_channel.clone(),
                                            });
                                        }
                                    }
                                });
                            }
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
                        let target = if state.active_target == "All Streams" {
                            xmpp.joined_rooms.first().cloned().unwrap_or_default()
                        } else {
                            state.active_target.clone()
                        };
                        if !target.is_empty() {
                            xmpp.send_message(&target, &state.compose_msg, state.is_muc_target);
                            state.compose_msg.clear();
                        }
                    }
                });
            });
        });
}
