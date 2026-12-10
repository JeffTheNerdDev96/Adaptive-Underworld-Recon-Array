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
    PingUrgency, XmppConnectionState, XmppMessage, XmppService, classify_and_parse_ping,
};
use crate::ui::theme;
use egui::{Color32, RichText, ScrollArea};
use std::collections::{BTreeMap, HashMap};

const MAX_UNREAD_MAP_ENTRIES: usize = 512;

struct CachedRosterMember {
    jid: String,
    jid_lower: String,
    name: String,
    presence: String,
}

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
    pub last_seen_total: u64,
    pub visual_clear_total: u64,
    was_connected: bool,
    cached_sidebar_rev: Option<u64>,
    cached_filter: String,
    cached_joined_rooms: Vec<String>,
    cached_bookmarks: Vec<(String, String)>,
    cached_directory: Vec<(String, String)>,
    cached_roster_groups: Vec<(String, Vec<CachedRosterMember>)>,
    cached_dm_peers: Vec<(String, String)>,
    cached_msg_rev: Option<u64>,
    cached_msg_target: String,
    cached_msg_clear: u64,
    cached_msg_indices: Vec<usize>,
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
            last_seen_total: 0,
            visual_clear_total: 0,
            was_connected: false,
            cached_sidebar_rev: None,
            cached_filter: String::new(),
            cached_joined_rooms: Vec::new(),
            cached_bookmarks: Vec::new(),
            cached_directory: Vec::new(),
            cached_roster_groups: Vec::new(),
            cached_dm_peers: Vec::new(),
            cached_msg_rev: None,
            cached_msg_target: String::new(),
            cached_msg_clear: 0,
            cached_msg_indices: Vec::new(),
        }
    }
}

impl XmppTabState {
    fn update_unread_counts(&mut self, xmpp: &XmppService) {
        let is_live = !matches!(
            xmpp.state,
            XmppConnectionState::Disconnected | XmppConnectionState::Error(_)
        );
        if is_live {
            self.was_connected = true;
        } else if self.was_connected && xmpp.state == XmppConnectionState::Disconnected {
            self.was_connected = false;
            self.unread_counts.retain(|k, _| {
                xmpp.joined_rooms.iter().any(|r| r.eq_ignore_ascii_case(k))
                    || xmpp.roster.keys().any(|j| j.eq_ignore_ascii_case(k))
            });
        }

        let total = xmpp.total_messages_received;
        if total < self.last_seen_total {
            self.last_seen_total = total;
            self.visual_clear_total = self.visual_clear_total.min(total);
        }
        let viewing_all =
            self.active_target == "All Streams" || self.active_target == "Alliance Broadcasts";
        if total > self.last_seen_total {
            let new_count = (total.saturating_sub(self.last_seen_total))
                .min(xmpp.messages.len() as u64) as usize;
            for msg in xmpp.messages.iter().take(new_count) {
                if !msg.is_self
                    && !viewing_all
                    && !msg.room_or_peer.eq_ignore_ascii_case(&self.active_target)
                {
                    let key = msg.room_or_peer.to_ascii_lowercase();
                    if let Some(cnt) = self.unread_counts.get_mut(&key) {
                        *cnt = cnt.saturating_add(1);
                    } else if self.unread_counts.len() < MAX_UNREAD_MAP_ENTRIES {
                        self.unread_counts.insert(key, 1);
                    }
                }
            }
            self.last_seen_total = total;
        }
    }

    fn ensure_sidebar_cached(&mut self, xmpp: &XmppService) {
        let rev = xmpp.revision();
        if self.cached_sidebar_rev == Some(rev) && self.cached_filter == self.filter_channels {
            return;
        }
        self.cached_sidebar_rev = Some(rev);
        self.cached_filter.clone_from(&self.filter_channels);
        let filter_q = self.filter_channels.trim().to_ascii_lowercase();

        self.cached_joined_rooms.clear();
        for room in &xmpp.joined_rooms {
            if filter_q.is_empty() || room.to_ascii_lowercase().contains(&filter_q) {
                self.cached_joined_rooms.push(room.clone());
            }
        }
        self.cached_joined_rooms
            .sort_by_key(|a| a.to_ascii_lowercase());

        self.cached_bookmarks.clear();
        for bm in xmpp.bookmarked_rooms.values() {
            if xmpp
                .joined_rooms
                .iter()
                .any(|r| r.eq_ignore_ascii_case(&bm.jid))
            {
                continue;
            }
            if !filter_q.is_empty()
                && !bm.jid.to_ascii_lowercase().contains(&filter_q)
                && !bm.name.to_ascii_lowercase().contains(&filter_q)
            {
                continue;
            }
            self.cached_bookmarks
                .push((bm.jid.clone(), bm.name.clone()));
        }
        self.cached_bookmarks.sort_by(|a, b| {
            a.1.to_ascii_lowercase()
                .cmp(&b.1.to_ascii_lowercase())
                .then_with(|| a.0.cmp(&b.0))
        });

        self.cached_directory.clear();
        for dir in xmpp.directory_rooms.values() {
            if !filter_q.is_empty()
                && !dir.jid.to_ascii_lowercase().contains(&filter_q)
                && !dir.name.to_ascii_lowercase().contains(&filter_q)
            {
                continue;
            }
            self.cached_directory
                .push((dir.jid.clone(), dir.name.clone()));
        }
        self.cached_directory.sort_by(|a, b| {
            a.1.to_ascii_lowercase()
                .cmp(&b.1.to_ascii_lowercase())
                .then_with(|| a.0.cmp(&b.0))
        });

        let mut by_group: BTreeMap<String, Vec<CachedRosterMember>> = BTreeMap::new();
        self.cached_dm_peers.clear();
        for contact in xmpp.roster.values() {
            if contact.is_direct_chat {
                self.cached_dm_peers
                    .push((contact.jid.to_ascii_lowercase(), contact.name.clone()));
            }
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
            by_group.entry(grp).or_default().push(CachedRosterMember {
                jid: contact.jid.clone(),
                jid_lower: contact.jid.to_ascii_lowercase(),
                name: contact.name.clone(),
                presence: contact.presence.clone(),
            });
        }
        self.cached_roster_groups.clear();
        for (grp, mut members) in by_group {
            members.sort_by(|a, b| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
                    .then_with(|| a.jid.cmp(&b.jid))
            });
            self.cached_roster_groups.push((grp, members));
        }
    }

    fn ensure_messages_cached(&mut self, xmpp: &XmppService) {
        let rev = xmpp.revision();
        if self.cached_msg_rev == Some(rev)
            && self.cached_msg_target == self.active_target
            && self.cached_msg_clear == self.visual_clear_total
        {
            return;
        }
        self.cached_msg_rev = Some(rev);
        self.cached_msg_target.clone_from(&self.active_target);
        self.cached_msg_clear = self.visual_clear_total;
        self.cached_msg_indices.clear();

        let show_all =
            self.active_target == "All Streams" || self.active_target == "Alliance Broadcasts";
        let visible_count = (xmpp
            .total_messages_received
            .saturating_sub(self.visual_clear_total))
        .min(xmpp.messages.len() as u64) as usize;

        for (idx, m) in xmpp.messages.iter().take(visible_count).enumerate() {
            if show_all || m.room_or_peer.eq_ignore_ascii_case(&self.active_target) {
                self.cached_msg_indices.push(idx);
            }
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

fn flatten_single_line(s: &str) -> String {
    if !s.contains(['\n', '\r']) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    for (i, line) in s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
    {
        if i > 0 {
            out.push_str(" · ");
        }
        out.push_str(line);
    }
    out
}

fn show_session_header(ui: &mut egui::Ui, state: &mut XmppTabState, xmpp: &mut XmppService) {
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
            ui.add(
                egui::TextEdit::singleline(&mut state.jid)
                    .desired_width(240.0)
                    .hint_text("pilot@example.com"),
            );
            ui.label(RichText::new("Password:").small());
            ui.add(
                egui::TextEdit::singleline(&mut state.password)
                    .password(true)
                    .desired_width(220.0),
            );
        });

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Host:").small());
            ui.add(
                egui::TextEdit::singleline(&mut state.host_override)
                    .desired_width(200.0)
                    .hint_text("Optional host"),
            );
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
                        state.unread_counts.clear();
                        state.was_connected = false;
                    }
                } else if ui.add(theme::crimson_button("Connect")).clicked()
                    && !state.jid.trim().is_empty()
                {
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
}

fn show_sidebar(ui: &mut egui::Ui, state: &mut XmppTabState, xmpp: &mut XmppService, left_w: f32) {
    let nick_default = state.jid.split('@').next().unwrap_or("Pilot").to_string();

    egui::SidePanel::left("xmpp_left_sidebar")
        .resizable(true)
        .default_width(left_w)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: 0,
            right: 8,
            top: 0,
            bottom: 0,
        }))
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ui.add(
                    egui::TextEdit::singleline(&mut state.filter_channels)
                        .desired_width(f32::INFINITY)
                        .hint_text("Filter channels or pilots..."),
                );

                state.ensure_sidebar_cached(xmpp);

                let list_h = (ui.available_height() - 88.0).max(140.0);
                let mut leave_room_target: Option<String> = None;
                let mut join_room_target: Option<String> = None;
                let mut select_dm: Option<(String, String)> = None;

                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), list_h));
                    ScrollArea::vertical()
                        .id_salt("xmpp_rooms_tree")
                        .max_height(list_h)
                        .show(ui, |ui| {
                            if ui
                                .selectable_label(
                                    state.active_target == "All Streams",
                                    "📡 All Streams",
                                )
                                .clicked()
                            {
                                state.active_target = "All Streams".to_string();
                                state.is_muc_target = true;
                                state.unread_counts.clear();
                            }
                            ui.separator();

                            egui::CollapsingHeader::new(
                                RichText::new("Alliance Channels & Bookmarks")
                                    .color(theme::CARTEL_VERMILION)
                                    .small(),
                            )
                            .default_open(true)
                            .show(ui, |ui| {
                                for room in &state.cached_joined_rooms {
                                    let room_lower = room.to_ascii_lowercase();
                                    let unread = state
                                        .unread_counts
                                        .get(&room_lower)
                                        .copied()
                                        .unwrap_or(0);
                                    let lbl = if unread > 0 {
                                        format!("{} ({})", room, unread)
                                    } else {
                                        room.clone()
                                    };
                                    ui.horizontal(|ui| {
                                        if ui
                                            .selectable_label(state.active_target == *room, lbl)
                                            .clicked()
                                        {
                                            state.active_target = room.clone();
                                            state.is_muc_target = true;
                                            state.unread_counts.remove(&room_lower);
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button("×")
                                                    .on_hover_text("Leave room")
                                                    .clicked()
                                                {
                                                    leave_room_target = Some(room.clone());
                                                }
                                            },
                                        );
                                    });
                                }
                                for (bm_jid, bm_name) in &state.cached_bookmarks {
                                    if ui
                                        .selectable_label(false, format!("★ {} (join)", bm_name))
                                        .clicked()
                                    {
                                        join_room_target = Some(bm_jid.clone());
                                    }
                                }
                            });

                            egui::CollapsingHeader::new(
                                RichText::new(format!(
                                    "Server Room Directory ({})",
                                    xmpp.directory_rooms.len()
                                ))
                                .color(theme::HUD_AMBER)
                                .small(),
                            )
                            .default_open(false)
                            .show(ui, |ui| {
                                ScrollArea::vertical()
                                    .id_salt("xmpp_dir_scroll")
                                    .max_height(180.0)
                                    .show_rows(
                                        ui,
                                        20.0,
                                        state.cached_directory.len(),
                                        |ui, range| {
                                            for idx in range {
                                                let Some((dir_jid, dir_name)) =
                                                    state.cached_directory.get(idx)
                                                else {
                                                    continue;
                                                };
                                                if ui
                                                    .selectable_label(
                                                        state.active_target == *dir_jid,
                                                        format!("# {}", dir_name),
                                                    )
                                                    .on_hover_text(dir_jid)
                                                    .clicked()
                                                {
                                                    join_room_target = Some(dir_jid.clone());
                                                }
                                            }
                                        },
                                    );
                            });

                            egui::CollapsingHeader::new(
                                RichText::new(format!(
                                    "Direct Chats & Contacts ({})",
                                    xmpp.roster.len()
                                ))
                                .color(theme::HUD_CYAN)
                                .small(),
                            )
                            .default_open(true)
                            .show(ui, |ui| {
                                for (grp, members) in &state.cached_roster_groups {
                                    egui::CollapsingHeader::new(
                                        RichText::new(format!("📁 {} ({})", grp, members.len()))
                                            .color(theme::BONE_IVORY)
                                            .small(),
                                    )
                                    .default_open(true)
                                    .show(ui, |ui| {
                                        for contact in members {
                                            let (dot, col) = presence_dot(&contact.presence);
                                            let unread = state
                                                .unread_counts
                                                .get(&contact.jid_lower)
                                                .copied()
                                                .unwrap_or(0);
                                            let lbl = if unread > 0 {
                                                format!("{} ({})", contact.name, unread)
                                            } else {
                                                contact.name.clone()
                                            };
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(dot).color(col).small(),
                                                );
                                                if ui
                                                    .selectable_label(
                                                        state.active_target == contact.jid,
                                                        lbl,
                                                    )
                                                    .on_hover_text(&contact.jid)
                                                    .clicked()
                                                {
                                                    select_dm = Some((
                                                        contact.jid.clone(),
                                                        contact.jid_lower.clone(),
                                                    ));
                                                }
                                            });
                                        }
                                    });
                                }
                            });
                        });
                });

                if let Some((jid, jid_lower)) = select_dm {
                    state.active_target = jid;
                    state.is_muc_target = false;
                    state.unread_counts.remove(&jid_lower);
                }
                if let Some(r) = leave_room_target {
                    xmpp.leave_room(&r, &nick_default);
                    state.unread_counts.remove(&r.to_ascii_lowercase());
                    if state.active_target.eq_ignore_ascii_case(&r) {
                        state.active_target = "All Streams".to_string();
                        state.is_muc_target = true;
                    }
                }
                if let Some(r) = join_room_target {
                    xmpp.join_room(&r, &nick_default);
                    state.unread_counts.remove(&r.to_ascii_lowercase());
                    state.active_target = r;
                    state.is_muc_target = true;
                }

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut state.room_input)
                            .desired_width((ui.available_width() - 56.0).max(100.0))
                            .hint_text("room@conference.domain"),
                    );
                    if ui.add(theme::slate_button("Join")).clicked()
                        && !state.room_input.trim().is_empty()
                    {
                        let raw_room = state.room_input.trim();
                        let room = if raw_room.contains('@') {
                            raw_room.to_string()
                        } else if let Some((_, dom)) = state.jid.split_once('@') {
                            format!("{}@conference.{}", raw_room, dom.trim())
                        } else {
                            raw_room.to_string()
                        };
                        xmpp.join_room(&room, &nick_default);
                        state.unread_counts.remove(&room.to_ascii_lowercase());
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
                        let (_, broadcast) = classify_and_parse_ping(&body);
                        xmpp.push_message(XmppMessage {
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
}

fn show_message_row(ui: &mut egui::Ui, msg: &XmppMessage, bus: &EventBus, row_h: f32) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), row_h),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("[{}]", msg.timestamp))
                        .color(theme::BONE_MUTED)
                        .small(),
                );
                ui.label(
                    RichText::new(format!("[{}]", msg.urgency.as_str()))
                        .color(urgency_color(msg.urgency))
                        .strong()
                        .small(),
                );
                let sender_col = if msg.is_self {
                    theme::HUD_AMBER
                } else {
                    theme::HUD_CYAN
                };
                ui.label(
                    RichText::new(format!("{}:", msg.sender))
                        .color(sender_col)
                        .small(),
                );
                let flat_body = flatten_single_line(&msg.body);
                let lbl = ui.add(
                    egui::Label::new(RichText::new(flat_body).color(theme::BONE_WHITE).small())
                        .truncate(),
                );
                if msg.body.contains('\n') {
                    lbl.on_hover_text(&msg.body);
                }
            });
            if let Some(ref b) = msg.broadcast {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("   ▸").color(theme::HUD_AMBER).small());
                    if !b.fc_name.is_empty() {
                        ui.label(
                            RichText::new(format!("FC: {}", b.fc_name))
                                .color(theme::HUD_AMBER)
                                .small(),
                        );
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
                        ui.label(
                            RichText::new(format!("Doctrine: {}", b.doctrine))
                                .color(theme::BONE_IVORY)
                                .small(),
                        );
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
                            ui.label(
                                RichText::new(format!("PAP: {}", b.pap_link))
                                    .color(theme::BONE_MUTED)
                                    .small(),
                            );
                        }
                    }
                });
            }
        },
    );
}

fn show_stream_panel(
    ui: &mut egui::Ui,
    state: &mut XmppTabState,
    xmpp: &mut XmppService,
    bus: &EventBus,
) {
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
                            // Non-destructive visual clear using monotonic counter (works past 500 cap)
                            state.visual_clear_total = xmpp.total_messages_received;
                        }
                    });
                });

                state.ensure_messages_cached(xmpp);

                // Non-leaking unread DM notice when viewing a MUC room
                if state.is_muc_target
                    && state.active_target != "All Streams"
                    && state.active_target != "Alliance Broadcasts"
                {
                    let mut open_dm: Option<(String, String)> = None;
                    for (jid_low, name) in &state.cached_dm_peers {
                        let cnt = state.unread_counts.get(jid_low).copied().unwrap_or(0);
                        if cnt > 0 {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("✉ {} unread DM(s) from {}", cnt, name))
                                        .color(theme::HUD_CYAN)
                                        .small(),
                                );
                                if ui.small_button("Open Direct Chat").clicked() {
                                    open_dm = Some((jid_low.clone(), name.clone()));
                                }
                            });
                            break;
                        }
                    }
                    if let Some((jid_low, _)) = open_dm {
                        if let Some(c) = xmpp
                            .roster
                            .values()
                            .find(|c| c.jid.eq_ignore_ascii_case(&jid_low))
                        {
                            state.active_target = c.jid.clone();
                        } else {
                            state.active_target = jid_low.clone();
                        }
                        state.is_muc_target = false;
                        state.unread_counts.remove(&jid_low);
                        state.ensure_messages_cached(xmpp);
                    }
                }

                let feed_h = (ui.available_height() - 36.0).max(160.0);
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), feed_h));
                    if state.cached_msg_indices.is_empty() && xmpp.logs.is_empty() {
                        ui.label(
                            RichText::new("XMPP client ready. Enter alliance JID and password to establish TLS connection.")
                                .color(theme::BONE_MUTED)
                                .italics()
                                .small(),
                        );
                    }
                    let row_h = 44.0;
                    let msg_count = state.cached_msg_indices.len();
                    let log_count = xmpp.logs.len().min(6);
                    let total_rows = msg_count + log_count;
                    ScrollArea::vertical()
                        .id_salt("xmpp_stream_well")
                        .max_height(feed_h)
                        .show_rows(ui, row_h, total_rows, |ui, range| {
                            for row_idx in range {
                                if row_idx < msg_count {
                                    let Some(&msg_idx) = state.cached_msg_indices.get(row_idx)
                                    else {
                                        continue;
                                    };
                                    let Some(msg) = xmpp.messages.get(msg_idx) else {
                                        continue;
                                    };
                                    show_message_row(ui, msg, bus, row_h);
                                } else {
                                    let log_idx = row_idx - msg_count;
                                    if let Some(l) = xmpp.logs.get(log_idx) {
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(ui.available_width(), row_h),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(l)
                                                            .monospace()
                                                            .color(theme::BONE_MUTED)
                                                            .small(),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    }
                                }
                            }
                        });
                });

                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 72.0).max(120.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut state.compose_msg)
                            .desired_width(w)
                            .hint_text(
                                "Compose message to active channel or pilot... (Enter to send)",
                            ),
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

pub fn show(ui: &mut egui::Ui, state: &mut XmppTabState, xmpp: &mut XmppService, bus: &EventBus) {
    state.update_unread_counts(xmpp);
    show_session_header(ui, state, xmpp);

    let left_w = (ui.available_width() * 0.30).clamp(220.0, 320.0);
    show_sidebar(ui, state, xmpp, left_w);
    show_stream_panel(ui, state, xmpp, bus);
}
