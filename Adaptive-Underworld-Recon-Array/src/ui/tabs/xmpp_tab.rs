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
    PingUrgency, XmppConnectionState, XmppMessage, XmppService, parse_broadcast_ping,
};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};
use std::collections::{BTreeMap, HashMap};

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
    pub unread_counts: HashMap<String, usize>,
    pub last_seen_msg_count: usize,
    pub visual_clear_watermark: usize,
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
            unread_counts: HashMap::new(),
            last_seen_msg_count: 0,
            visual_clear_watermark: 0,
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
    // Track per-room / per-DM unread counts whenever new messages arrive
    if xmpp.messages.len() > state.last_seen_msg_count {
        let delta = xmpp.messages.len() - state.last_seen_msg_count;
        for msg in xmpp.messages.iter().take(delta) {
            if !msg.is_self && !msg.room_or_peer.eq_ignore_ascii_case(&state.active_target) {
                *state
                    .unread_counts
                    .entry(msg.room_or_peer.to_ascii_lowercase())
                    .or_insert(0) += 1;
            }
        }
        state.last_seen_msg_count = xmpp.messages.len();
    } else if xmpp.messages.len() < state.last_seen_msg_count {
        state.last_seen_msg_count = xmpp.messages.len();
    }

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
                    XmppConnectionState::Authenticating => ("● Authenticating...".to_string(), theme::HUD_CYAN, theme::VOID_PANEL),
                    XmppConnectionState::Connected => ("● Connected (TLS)".to_string(), theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG),
                    XmppConnectionState::Error(e) => (format!("● Error: {}", e), theme::CARTEL_ALERT, theme::CARTEL_CRIMSON_DIM),
                };
                theme::status_pill(ui, &txt, fg, bg, fg);
            });
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Pilot JID:").small());
            ui.add(egui::TextEdit::singleline(&mut state.jid).desired_width(240.0).hint_text("pilot@example.com"));
            ui.label(RichText::new("Password:").small());
            ui.add(egui::TextEdit::singleline(&mut state.password).password(true).desired_width(220.0));
        });

        ui.horizontal_wrapped(|ui| {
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
            ui.checkbox(&mut state.allow_self_signed, "Allow Self-Signed TLS")
                .on_hover_text("WARNING: Disables TLS certificate authority verification for this session only. Use only on trusted alliance servers; vulnerable to MITM on untrusted networks.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if matches!(
                    xmpp.state,
                    XmppConnectionState::Connected
                        | XmppConnectionState::Connecting
                        | XmppConnectionState::Authenticating
                ) {
                    if ui.add(theme::slate_button("Disconnect")).clicked() {
                        xmpp.disconnect();
                        state.password.clear();
                    }
                } else if ui.add(theme::crimson_button("Connect")).clicked() && !state.jid.trim().is_empty() {
                    let pw = std::mem::take(&mut state.password);
                    xmpp.connect(crate::subsystems::xmpp_chat::XmppConnectParams {
                        jid: state.jid.clone(),
                        password: pw,
                        host_override: state.host_override.clone(),
                        port: state.port,
                        direct_tls: state.direct_tls,
                        allow_self_signed: state.allow_self_signed,
                        auto_rooms: Vec::new(),
                    });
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
                                let unread = *state.unread_counts.get(&room.to_ascii_lowercase()).unwrap_or(&0);
                                let lbl = if unread > 0 {
                                    format!("{} ({})", room, unread)
                                } else {
                                    room.clone()
                                };
                                ui.horizontal(|ui| {
                                    if ui.selectable_label(state.active_target == *room, lbl).clicked() {
                                        state.active_target = room.clone();
                                        state.is_muc_target = true;
                                        state.unread_counts.remove(&room.to_ascii_lowercase());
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
                            // Group roster contacts into collapsible folders by group name
                            let mut by_group: BTreeMap<String, Vec<&crate::subsystems::xmpp_chat::XmppRosterContact>> = BTreeMap::new();
                            for contact in xmpp.roster.values() {
                                if !filter_q.is_empty()
                                    && !contact.jid.to_ascii_lowercase().contains(&filter_q)
                                    && !contact.name.to_ascii_lowercase().contains(&filter_q)
                                {
                                    continue;
                                }
                                let grp = if contact.group.trim().is_empty() {
                                    "Contacts".to_string()
                                } else {
                                    contact.group.clone()
                                };
                                by_group.entry(grp).or_default().push(contact);
                            }
                            for (grp, members) in by_group {
                                egui::CollapsingHeader::new(
                                    RichText::new(format!("📁 {} ({})", grp, members.len()))
                                        .color(theme::BONE_IVORY)
                                        .small(),
                                )
                                .default_open(true)
                                .show(ui, |ui| {
                                    for contact in members {
                                        let (dot, col) = presence_dot(&contact.presence);
                                        let unread = *state.unread_counts.get(&contact.jid.to_ascii_lowercase()).unwrap_or(&0);
                                        let lbl = if unread > 0 {
                                            format!("{} ({})", contact.name, unread)
                                        } else {
                                            contact.name.clone()
                                        };
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(dot).color(col).small());
                                            if ui
                                                .selectable_label(state.active_target == contact.jid, lbl)
                                                .on_hover_text(&contact.jid)
                                                .clicked()
                                            {
                                                state.active_target = contact.jid.clone();
                                                state.is_muc_target = false;
                                                state.unread_counts.remove(&contact.jid.to_ascii_lowercase());
                                            }
                                        });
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
                        let raw_room = state.room_input.trim();
                        let room = if raw_room.contains('@') {
                            raw_room.to_string()
                        } else if let Some((_, dom)) = state.jid.split_once('@') {
                            format!("{}@conference.{}", raw_room, dom.trim())
                        } else {
                            raw_room.to_string()
                        };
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
                            // Non-destructive visual clear (preserves in-memory history)
                            state.visual_clear_watermark = xmpp.messages.len();
                        }
                    });
                });

                let feed_h = (ui.available_height() - 36.0).max(160.0);
                let mut open_dm_peer: Option<String> = None;
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), feed_h));
                    ScrollArea::vertical().id_salt("xmpp_stream_well").max_height(feed_h).show(ui, |ui| {
                        let show_all = state.active_target == "All Streams"
                            || state.active_target == "Alliance Broadcasts";
                        let visible_count = xmpp.messages.len().saturating_sub(state.visual_clear_watermark);
                        let filtered: Vec<&XmppMessage> = xmpp
                            .messages
                            .iter()
                            .take(visible_count)
                            .filter(|m| {
                                show_all
                                    || m.room_or_peer.eq_ignore_ascii_case(&state.active_target)
                                    || (!m.is_muc && !m.is_self)
                            })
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
                            // Cross-channel DM notification card when viewing another room
                            if !show_all
                                && !msg.is_muc
                                && !msg.is_self
                                && !msg.room_or_peer.eq_ignore_ascii_case(&state.active_target)
                            {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!("✉ DM from {}: {}", msg.sender, msg.body))
                                            .color(theme::HUD_CYAN)
                                            .small(),
                                    );
                                    if ui.small_button("Open Direct Chat").clicked() {
                                        open_dm_peer = Some(msg.room_or_peer.clone());
                                    }
                                });
                                ui.separator();
                                continue;
                            }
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
                                    if !b.staging_system.is_empty()
                                        && ui
                                            .small_button(format!("📍 Staging: {}", b.staging_system))
                                            .on_hover_text("Focus system on Stargate Map")
                                            .clicked()
                                        {
                                            bus.publish(AppEvent::FocusSystemOnMap {
                                                system_name: b.staging_system.clone(),
                                            });
                                        }
                                    if !b.doctrine.is_empty() {
                                        ui.label(RichText::new(format!("Doctrine: {}", b.doctrine)).color(theme::BONE_IVORY).small());
                                    }
                                    if !b.mumble_channel.is_empty()
                                        && ui
                                            .small_button(format!("🎙 Comms: {}", b.mumble_channel))
                                            .on_hover_text("Join Mumble channel")
                                            .clicked()
                                        {
                                            bus.publish(AppEvent::JoinMumbleChannel {
                                                channel_path: b.mumble_channel.clone(),
                                            });
                                        }
                                    if !b.pap_link.is_empty() {
                                        let low_pap = b.pap_link.to_ascii_lowercase();
                                        if low_pap.starts_with("https://") || low_pap.starts_with("http://") {
                                            ui.hyperlink_to(
                                                RichText::new("🔗 PAP Link").color(theme::HUD_CYAN).small(),
                                                &b.pap_link,
                                            );
                                        } else {
                                            ui.label(RichText::new(format!("PAP: {}", b.pap_link)).color(theme::BONE_MUTED).small());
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
                if let Some(peer) = open_dm_peer {
                    state.active_target = peer.clone();
                    state.is_muc_target = false;
                    state.unread_counts.remove(&peer.to_ascii_lowercase());
                }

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
