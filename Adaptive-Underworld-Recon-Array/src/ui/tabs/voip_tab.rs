//! Tab 10: Built-In Mumble VOIP Client (48 kHz Pure-Rust Opus).
//!
//! Renders the ephemeral Mumble session header, cycle-safe channel/pilot tree,
//! transmit/audio controls, and channel text feed.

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
use crate::core::fast_hash::{FxHashMap, FxHashSet};
use crate::core::links::{DISCORD_WEB_URL, TeamspeakScheme, build_teamspeak_url};
use crate::subsystems::voip_mumble::{
    MumbleChannel, MumbleTextMsg, MumbleUser, VoipConnectionState, VoipService,
};
use crate::ui::theme;
use egui::text::{LayoutJob, TextFormat};
use egui::{CursorIcon, FontId, ProgressBar, RichText, ScrollArea, Sense, Stroke};
use std::time::{Duration, Instant};

const MAX_VOIP_TEXT_MESSAGES: usize = 300;
const CONFIG_DEBOUNCE_DELAY: Duration = Duration::from_millis(500);

/// A single flattened row in the Mumble channel and pilot hierarchy tree.
#[derive(Debug, Clone)]
pub enum ChannelTreeRow {
    /// A Mumble channel entry with its tree nesting depth and occupant count.
    Channel {
        id: u32,
        depth: usize,
        name: String,
        user_count: usize,
    },
    /// A connected pilot entry nested beneath their current channel.
    User {
        depth: usize,
        session: u32,
        name: String,
        status: &'static str,
        is_speaking: bool,
    },
}

/// Pre-formatted chat message row with extracted clickable URLs.
struct CachedChatRow {
    job: LayoutJob,
    urls: Vec<String>,
    full_body: String,
}

/// Persistent UI state and render caches for the Mumble VOIP tab.
pub struct VoipTabState {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub tokens_input: String,
    pub auto_channel: String,
    pub allow_self_signed: bool,
    pub chat_input: String,
    pub show_teamspeak_dialog: bool,
    pub teamspeak_scheme: TeamspeakScheme,
    pub teamspeak_host: String,
    pub teamspeak_port: u16,
    pub teamspeak_channel: String,
    devices_requested: bool,
    config_dirty_since: Option<Instant>,
    cached_tree_rev: Option<u64>,
    cached_tree: Vec<ChannelTreeRow>,
    cached_chat_rev: Option<u64>,
    cached_chat_nonce: u64,
    cached_chat_len: usize,
    chat_cache_nonce: u64,
    cached_chat_rows: Vec<CachedChatRow>,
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
            show_teamspeak_dialog: false,
            teamspeak_scheme: TeamspeakScheme::Ts3,
            teamspeak_host: String::new(),
            teamspeak_port: 9987,
            teamspeak_channel: String::new(),
            devices_requested: false,
            config_dirty_since: None,
            cached_tree_rev: None,
            cached_tree: Vec::new(),
            cached_chat_rev: None,
            cached_chat_nonce: u64::MAX,
            cached_chat_len: usize::MAX,
            chat_cache_nonce: 0,
            cached_chat_rows: Vec::new(),
        }
    }
}

/// Sorts Mumble channels deterministically by case-insensitive name, then channel ID.
fn sort_channels(channels: &mut [&MumbleChannel]) {
    channels.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// Groups connected Mumble users by channel ID, sorted by name then session ID.
fn group_users_by_channel(voip: &VoipService) -> FxHashMap<u32, Vec<&MumbleUser>> {
    let mut users_by_ch: FxHashMap<u32, Vec<&MumbleUser>> = FxHashMap::default();
    for u in voip.users.values() {
        users_by_ch.entry(u.channel_id).or_default().push(u);
    }
    for list in users_by_ch.values_mut() {
        list.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.session.cmp(&b.session))
        });
    }
    users_by_ch
}

/// Partitions channels into root channels and sorted child lists keyed by parent ID.
fn group_channel_hierarchy(
    voip: &VoipService,
) -> (Vec<&MumbleChannel>, FxHashMap<u32, Vec<&MumbleChannel>>) {
    let mut children_by_parent: FxHashMap<u32, Vec<&MumbleChannel>> = FxHashMap::default();
    let mut roots: Vec<&MumbleChannel> = Vec::new();
    for ch in voip.channels.values() {
        match ch.parent_id {
            Some(pid) if pid != ch.id && voip.channels.contains_key(&pid) => {
                children_by_parent.entry(pid).or_default().push(ch);
            }
            _ => roots.push(ch),
        }
    }
    sort_channels(&mut roots);
    for list in children_by_parent.values_mut() {
        sort_channels(list);
    }
    (roots, children_by_parent)
}

/// Returns a mute/deaf status suffix for a Mumble user row.
fn user_status_badge(user: &MumbleUser) -> &'static str {
    if user.self_deaf || user.deaf {
        " [DEAF]"
    } else if user.self_mute || user.mute {
        " [MUTE]"
    } else {
        ""
    }
}

/// Iterative, cycle-safe DFS builder that flattens channels and users into display rows.
struct ChannelTreeBuilder<'a> {
    voip: &'a VoipService,
    users_by_ch: FxHashMap<u32, Vec<&'a MumbleUser>>,
    children_by_parent: FxHashMap<u32, Vec<&'a MumbleChannel>>,
    visited: FxHashSet<u32>,
    stack: Vec<(u32, usize)>,
    rows: Vec<ChannelTreeRow>,
}

impl<'a> ChannelTreeBuilder<'a> {
    /// Performs an iterative pre-order traversal starting at `start_id`.
    fn push_subtree(&mut self, start_id: u32) {
        self.stack.push((start_id, 0));
        while let Some((cid, depth)) = self.stack.pop() {
            if !self.visited.insert(cid) {
                continue;
            }
            let Some(ch) = self.voip.channels.get(&cid) else {
                continue;
            };
            let users = self.users_by_ch.get(&cid);
            let user_count = users.map(Vec::len).unwrap_or(0);
            self.rows.push(ChannelTreeRow::Channel {
                id: ch.id,
                depth,
                name: ch.name.clone(),
                user_count,
            });
            if let Some(ulist) = users {
                for u in ulist {
                    self.rows.push(ChannelTreeRow::User {
                        depth,
                        session: u.session,
                        name: u.name.clone(),
                        status: user_status_badge(u),
                        is_speaking: u.is_speaking,
                    });
                }
            }
            if let Some(children) = self.children_by_parent.get(&cid) {
                for child in children.iter().rev() {
                    if !self.visited.contains(&child.id) {
                        self.stack.push((child.id, depth + 1));
                    }
                }
            }
        }
    }
}

/// Build a cycle-safe, deterministically sorted pre-order flat display list of channels & users.
/// Uses an explicit iterative DFS stack and `visited: FxHashSet<u32>` so arbitrary channel parent
/// cycles (self-loops, 2-node cycles, N-node cycles) never stack overflow.
pub fn build_channel_tree_rows(voip: &VoipService) -> Vec<ChannelTreeRow> {
    let users_by_ch = group_users_by_channel(voip);
    let (roots, children_by_parent) = group_channel_hierarchy(voip);
    let mut builder = ChannelTreeBuilder {
        voip,
        users_by_ch,
        children_by_parent,
        visited: FxHashSet::with_capacity_and_hasher(voip.channels.len(), Default::default()),
        stack: Vec::with_capacity(32),
        rows: Vec::with_capacity(voip.channels.len() + voip.users.len()),
    };

    for r in roots {
        if !builder.visited.contains(&r.id) {
            builder.push_subtree(r.id);
        }
    }

    // Also traverse any disconnected pure-cycle components deterministically (B04)
    if builder.visited.len() < voip.channels.len() {
        let mut remaining: Vec<&MumbleChannel> = voip
            .channels
            .values()
            .filter(|c| !builder.visited.contains(&c.id))
            .collect();
        sort_channels(&mut remaining);
        for ch in remaining {
            if !builder.visited.contains(&ch.id) {
                builder.push_subtree(ch.id);
            }
        }
    }

    builder.rows
}

/// Formats a Mumble text message into a cached `LayoutJob` with highlighted URLs.
fn build_chat_row(msg: &MumbleTextMsg) -> CachedChatRow {
    let font_id = FontId::proportional(13.0);
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;

    job.append(
        &format!("[{}] ", msg.timestamp),
        0.0,
        TextFormat::simple(font_id.clone(), theme::BONE_MUTED),
    );
    let name_color = if msg.is_self {
        theme::HUD_AMBER
    } else {
        theme::HUD_CYAN
    };
    job.append(
        &format!("{}: ", msg.sender),
        0.0,
        TextFormat::simple(font_id.clone(), name_color),
    );

    let mut urls = Vec::new();
    let body = msg.body.as_str();
    let mut cursor = 0usize;
    let body_fmt = TextFormat::simple(font_id.clone(), theme::BONE_WHITE);
    let url_fmt = TextFormat {
        font_id,
        color: theme::HUD_CYAN,
        underline: Stroke::new(1.0_f32, theme::HUD_CYAN),
        ..Default::default()
    };

    while cursor < body.len() {
        let rest = &body[cursor..];
        let next_https = rest.find("https://");
        let next_http = rest.find("http://");
        let rel_start = match (next_https, next_http) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let Some(rel) = rel_start else {
            job.append(rest, 0.0, body_fmt.clone());
            break;
        };
        if rel > 0 {
            job.append(&rest[..rel], 0.0, body_fmt.clone());
        }
        let url_start = cursor + rel;
        let after = &body[url_start..];
        let url_len = after
            .find(|c: char| c.is_whitespace())
            .unwrap_or(after.len());
        let url = &after[..url_len];
        urls.push(url.to_string());
        job.append(url, 0.0, url_fmt.clone());
        cursor = url_start + url_len;
    }

    CachedChatRow {
        job,
        urls,
        full_body: msg.body.clone(),
    }
}

impl VoipTabState {
    /// Rebuilds the cached channel tree whenever the VOIP service revision advances.
    fn ensure_tree_cached(&mut self, voip: &VoipService) {
        let rev = voip.revision();
        if self.cached_tree_rev == Some(rev) {
            return;
        }
        self.cached_tree_rev = Some(rev);
        self.cached_tree = build_channel_tree_rows(voip);
    }

    /// Rebuilds the cached chat `LayoutJob` rows when messages or local nonces change.
    fn ensure_chat_cached(&mut self, voip: &VoipService) {
        let rev = voip.revision();
        let len = voip.text_messages.len();
        if self.cached_chat_rev == Some(rev)
            && self.cached_chat_nonce == self.chat_cache_nonce
            && self.cached_chat_len == len
        {
            return;
        }
        self.cached_chat_rev = Some(rev);
        self.cached_chat_nonce = self.chat_cache_nonce;
        self.cached_chat_len = len;
        self.cached_chat_rows.clear();
        self.cached_chat_rows.reserve(len);
        for m in &voip.text_messages {
            self.cached_chat_rows.push(build_chat_row(m));
        }
    }

    /// Persists debounced audio/TX configuration changes once the debounce window elapses.
    fn flush_dirty_config(&mut self, config: &AppConfig) {
        if let Some(since) = self.config_dirty_since
            && since.elapsed() >= CONFIG_DEBOUNCE_DELAY
        {
            self.config_dirty_since = None;
            let _ = config.save();
        }
    }
}

/// Clamps an audio level reading to `[0.0, 1.0]`, replacing non-finite values with `0.0`.
#[inline]
fn safe_meter_level(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Renders the right-aligned VOIP connection status pill.
fn show_connection_status_pill(ui: &mut egui::Ui, state: &VoipConnectionState) {
    let (txt, fg, bg) = match state {
        VoipConnectionState::Disconnected => {
            ("Offline".to_string(), theme::BONE_MUTED, theme::VOID_PANEL)
        }
        VoipConnectionState::Connecting => (
            "Connecting...".to_string(),
            theme::HUD_AMBER,
            theme::VOID_PANEL,
        ),
        VoipConnectionState::Authenticating => (
            "Authenticating...".to_string(),
            theme::HUD_CYAN,
            theme::VOID_PANEL,
        ),
        VoipConnectionState::Connected => (
            "Connected (Opus/TLS)".to_string(),
            theme::STATUS_ONLINE,
            theme::STATUS_ONLINE_BG,
        ),
        VoipConnectionState::Error(e) => (
            format!("Error: {}", e),
            theme::CARTEL_ALERT,
            theme::CARTEL_CRIMSON_DIM,
        ),
    };
    theme::status_pill(ui, &txt, fg, bg, fg);
    theme::presence_dot(ui, fg, fg != theme::BONE_MUTED);
}

/// Renders the Mumble host, port, pilot username, password, and ACL token inputs.
fn show_session_credentials_row(ui: &mut egui::Ui, state: &mut VoipTabState) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Host:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.host)
                .desired_width(170.0)
                .hint_text(theme::placeholder("mumble.alliance.net")),
        );
        ui.label(RichText::new("Port:").small());
        ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));
        ui.label(RichText::new("Pilot:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.username)
                .desired_width(140.0)
                .hint_text(theme::placeholder("PilotName")),
        );
        ui.label(RichText::new("Password:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.password)
                .password(true)
                .desired_width(120.0),
        );
        ui.label(RichText::new("Tokens:").small());
        ui.add(
            egui::TextEdit::singleline(&mut state.tokens_input)
                .password(true)
                .desired_width(164.0)
                .hint_text(theme::placeholder("ACL tokens (comma)")),
        );
    });
}

/// Renders the auto-join channel input, TLS self-signed toggle, and Connect/Disconnect buttons.
fn show_session_actions_row(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Channel:").small());
        let ch_w = (ui.available_width() - 330.0).max(160.0);
        ui.add(
            egui::TextEdit::singleline(&mut state.auto_channel)
                .desired_width(ch_w)
                .hint_text(theme::placeholder("Fleet 1 / Alpha (auto-join, blank for root)")),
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
}

/// Renders the shortcut row for opening an external VOIP client (TeamSpeak) or Discord in the default web browser.
fn show_external_client_shortcut_row(ui: &mut egui::Ui, state: &mut VoipTabState) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Prefer another client?")
                .small()
                .color(theme::BONE_MUTED),
        );
        if ui
            .add(theme::slate_button("Open in TeamSpeak..."))
            .on_hover_text(
                "Build a TeamSpeak join link and open it with your installed TeamSpeak client.",
            )
            .clicked()
        {
            state.show_teamspeak_dialog = true;
        }
        if ui
            .add(theme::slate_button("Open Discord"))
            .on_hover_text("Open Discord in your default web browser.")
            .clicked()
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(DISCORD_WEB_URL));
        }
    });
}

/// Renders the top Mumble session header card with connection status and credentials.
fn show_session_header(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            theme::tab_kicker(ui, "VOIP");
            ui.label(
                RichText::new("48 kHz Pure-Rust Opus • Ephemeral Session: Credentials live in memory only, wiped on disconnect.")
                    .color(theme::BONE_MUTED)
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                show_connection_status_pill(ui, &voip.state);
            });
        });

        show_session_credentials_row(ui, state);
        show_session_actions_row(ui, state, voip);
        show_external_client_shortcut_row(ui, state);

        if let Some(ref audio_err) = voip.last_audio_error {
            ui.label(
                RichText::new(format!("⚠ Audio Device Warning: {}", audio_err))
                    .color(theme::HUD_AMBER)
                    .small(),
            );
        }
    });
}

/// Renders a single row (channel or pilot) inside the scrollable channel tree.
fn show_channel_tree_row(
    ui: &mut egui::Ui,
    row: &ChannelTreeRow,
    voip: &VoipService,
    join_target: &mut Option<u32>,
) {
    match row {
        ChannelTreeRow::Channel {
            id,
            depth,
            name,
            user_count,
        } => {
            let is_cur = *id == voip.current_channel_id;
            let indent = "  ".repeat((*depth).min(8));
            let label = if *user_count > 0 {
                format!("{}{} ({})", indent, name, user_count)
            } else {
                format!("{}{}", indent, name)
            };
            ui.horizontal(|ui| {
                let resp = ui.selectable_label(is_cur, label);
                if resp.double_clicked() {
                    *join_target = Some(*id);
                }
                if !is_cur
                    && voip.state == VoipConnectionState::Connected
                    && ui.small_button("Join").clicked()
                {
                    *join_target = Some(*id);
                }
            });
        }
        ChannelTreeRow::User {
            depth,
            session,
            name,
            status,
            is_speaking,
        } => {
            let indent = "  ".repeat((*depth).min(8));
            let (icon, color) = if *is_speaking {
                ("[TX]", theme::STATUS_ONLINE)
            } else if Some(*session) == voip.self_session {
                ("[You]", theme::HUD_CYAN)
            } else {
                ("-", theme::BONE_IVORY)
            };
            ui.add(
                egui::Label::new(
                    RichText::new(format!("{}    {} {}{}", indent, icon, name, status))
                        .color(color)
                        .small(),
                )
                .truncate(),
            );
        }
    }
}

/// Renders the scrollable channel and pilot hierarchy well and dispatches channel joins.
fn show_channel_tree_well(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    state.ensure_tree_cached(voip);

    let tree_h = (ui.available_height() - 160.0).max(120.0);
    let mut join_target = None;
    theme::well_frame().show(ui, |ui| {
        ui.set_min_size(egui::vec2(ui.available_width(), tree_h));
        ui.label(
            RichText::new("Channel / Pilot")
                .color(theme::HUD_AMBER)
                .strong()
                .small(),
        );
        ui.separator();
        let body_h = (tree_h - 28.0).max(80.0);
        let row_h = 20.0;
        ScrollArea::vertical()
            .id_salt("voip_channels")
            .max_height(body_h)
            .show_rows(ui, row_h, state.cached_tree.len(), |ui, range| {
                for idx in range {
                    if let Some(row) = state.cached_tree.get(idx) {
                        show_channel_tree_row(ui, row, voip, &mut join_target);
                    }
                }
            });
    });
    if let Some(ch_id) = join_target {
        voip.join_channel(ch_id);
    }
}

/// Renders the mode-specific PTT hotkey selector or VAD threshold slider.
fn show_tx_mode_secondary_control(
    ui: &mut egui::Ui,
    state: &mut VoipTabState,
    voip: &mut VoipService,
    config: &mut AppConfig,
) {
    if config.voip_tx_mode == VoipTxMode::Ptt {
        ui.label(RichText::new("PTT Key:").color(theme::BONE_MUTED).small());
        egui::ComboBox::from_id_salt("voip_ptt_key_cb")
            .selected_text(&config.voip_ptt_key)
            .width(115.0)
            .show_ui(ui, |ui| {
                for &k in PTT_KEY_OPTIONS {
                    if ui
                        .selectable_value(&mut config.voip_ptt_key, k.to_string(), k)
                        .changed()
                    {
                        state.config_dirty_since = None;
                        let _ = config.save();
                    }
                }
            });
    } else if config.voip_tx_mode == VoipTxMode::Vad {
        ui.label(RichText::new("VAD:").color(theme::BONE_MUTED).small());
        let vad_resp = ui
            .add(egui::Slider::new(&mut config.voip_vad_threshold, 0.005..=0.25).fixed_decimals(3));
        if vad_resp.changed() {
            voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);
            state.config_dirty_since = Some(Instant::now());
        }
        if vad_resp.drag_stopped() || vad_resp.lost_focus() {
            state.config_dirty_since = None;
            let _ = config.save();
        }
    }
}

/// Renders the transmit mode combo box (PTT / VAD / Open Mic) and secondary parameter control.
fn show_tx_mode_row(
    ui: &mut egui::Ui,
    state: &mut VoipTabState,
    voip: &mut VoipService,
    config: &mut AppConfig,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("TX Mode:").color(theme::BONE_MUTED).small());
        let prev_mode = config.voip_tx_mode;
        egui::ComboBox::from_id_salt("voip_tx_mode_cb")
            .selected_text(config.voip_tx_mode.label())
            .width(120.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut config.voip_tx_mode,
                    VoipTxMode::Ptt,
                    VoipTxMode::Ptt.label(),
                );
                ui.selectable_value(
                    &mut config.voip_tx_mode,
                    VoipTxMode::Vad,
                    VoipTxMode::Vad.label(),
                );
                ui.selectable_value(
                    &mut config.voip_tx_mode,
                    VoipTxMode::OpenMic,
                    VoipTxMode::OpenMic.label(),
                );
            });
        if config.voip_tx_mode != prev_mode {
            voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);
            state.config_dirty_since = None;
            let _ = config.save();
        }
        show_tx_mode_secondary_control(ui, state, voip, config);
    });
}

/// Returns the transmit button label matching the active transmit mode and live state.
fn ptt_button_label(voip: &VoipService, mode: VoipTxMode) -> &'static str {
    match mode {
        VoipTxMode::Ptt => {
            if voip.ptt_active {
                "TRANSMITTING (HOLD)"
            } else {
                "Hold to Talk"
            }
        }
        VoipTxMode::Vad => {
            if voip.is_transmitting {
                "VOICE ACTIVE (TX)"
            } else {
                "Voice Activation Ready"
            }
        }
        VoipTxMode::OpenMic => {
            if voip.self_mute || voip.self_deaf {
                "Open Mic (Muted)"
            } else {
                "OPEN MIC LIVE"
            }
        }
    }
}

/// Renders the hold-to-talk / status button alongside self-mute and self-deafen toggles.
fn show_ptt_and_mute_row(ui: &mut egui::Ui, voip: &mut VoipService, config: &AppConfig) {
    ui.horizontal(|ui| {
        let ptt_w = (ui.available_width() - 140.0).max(120.0);
        let ptt_lbl = ptt_button_label(voip, config.voip_tx_mode);
        let ptt_btn = ui.add_sized(
            egui::vec2(ptt_w, theme::CONTROL_HEIGHT),
            theme::crimson_button(ptt_lbl),
        );
        if config.voip_tx_mode == VoipTxMode::Ptt {
            let global_held = voip.state == VoipConnectionState::Connected
                && is_global_ptt_key_pressed(&config.voip_ptt_key);
            let want_ptt = ptt_btn.is_pointer_button_down_on() || global_held;
            if want_ptt != voip.ptt_active {
                voip.set_ptt_active(want_ptt);
            }
        } else if voip.ptt_active {
            voip.set_ptt_active(false);
        }

        if ui
            .selectable_label(
                voip.self_mute,
                if voip.self_mute { "Muted" } else { "Mute" },
            )
            .clicked()
        {
            voip.set_mute_deaf(!voip.self_mute, voip.self_deaf);
        }
        if ui
            .selectable_label(
                voip.self_deaf,
                if voip.self_deaf { "Deaf" } else { "Deafen" },
            )
            .clicked()
        {
            voip.set_mute_deaf(voip.self_mute, !voip.self_deaf);
        }
    });
}

/// Renders the input and output gain sliders with debounced config persistence.
fn show_volume_sliders_row(
    ui: &mut egui::Ui,
    state: &mut VoipTabState,
    voip: &mut VoipService,
    config: &mut AppConfig,
) {
    // Input / Output gain sliders (save ONLY on drag_stopped / lost_focus / debounced flush — B18)
    ui.horizontal(|ui| {
        let mut in_vol = voip.input_volume_pct;
        let mut out_vol = voip.output_volume_pct;
        ui.label(RichText::new("In:").small());
        let in_resp = ui.add(
            egui::Slider::new(&mut in_vol, 0..=100)
                .suffix("%")
                .show_value(true),
        );
        ui.label(RichText::new("Out:").small());
        let out_resp = ui.add(
            egui::Slider::new(&mut out_vol, 0..=100)
                .suffix("%")
                .show_value(true),
        );
        if in_resp.changed() || out_resp.changed() {
            voip.set_volumes(in_vol, out_vol);
            config.voip_input_gain_pct = in_vol;
            config.voip_output_gain_pct = out_vol;
            state.config_dirty_since = Some(Instant::now());
        }
        if in_resp.drag_stopped()
            || in_resp.lost_focus()
            || out_resp.drag_stopped()
            || out_resp.lost_focus()
        {
            state.config_dirty_since = None;
            let _ = config.save();
        }
    });
}

/// Renders the live microphone and inbound speaker level progress bars.
fn show_audio_meters_row(ui: &mut egui::Ui, voip: &VoipService) {
    ui.horizontal(|ui| {
        let half_w = ((ui.available_width() - 78.0) * 0.5).max(60.0);
        ui.label(RichText::new("Mic:").small());
        ui.add(
            ProgressBar::new(safe_meter_level(voip.mic_level))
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
            ProgressBar::new(safe_meter_level(voip.inbound_level))
                .desired_width(half_w)
                .desired_height(6.0)
                .fill(theme::HUD_AMBER),
        );
    });
}

/// Renders the input/output audio device combo boxes and refresh button.
fn show_audio_device_selectors_row(ui: &mut egui::Ui, voip: &mut VoipService) {
    ui.horizontal(|ui| {
        let dev_w = ((ui.available_width() - 42.0) * 0.5).max(100.0);
        let mut dev_changed = false;
        let mut picked_in: Option<String> = None;
        let mut picked_out: Option<String> = None;
        egui::ComboBox::from_id_salt("voip_in_dev")
            .selected_text(&voip.selected_input)
            .width(dev_w)
            .show_ui(ui, |ui| {
                for dev in &voip.input_devices {
                    if ui
                        .selectable_label(voip.selected_input == *dev, dev)
                        .clicked()
                    {
                        picked_in = Some(dev.clone());
                    }
                }
            });
        egui::ComboBox::from_id_salt("voip_out_dev")
            .selected_text(&voip.selected_output)
            .width(dev_w)
            .show_ui(ui, |ui| {
                for dev in &voip.output_devices {
                    if ui
                        .selectable_label(voip.selected_output == *dev, dev)
                        .clicked()
                    {
                        picked_out = Some(dev.clone());
                    }
                }
            });
        if let Some(dev) = picked_in {
            voip.selected_input = dev;
            dev_changed = true;
        }
        if let Some(dev) = picked_out {
            voip.selected_output = dev;
            dev_changed = true;
        }
        if dev_changed && voip.state == VoipConnectionState::Connected {
            voip.restart_audio_streams();
        }
        if ui.add(theme::slate_button("↻")).clicked() {
            voip.request_refresh_audio_devices();
        }
    });
}

/// Renders the left-hand card containing the channel tree and all audio/transmit controls.
fn show_channels_and_controls(
    ui: &mut egui::Ui,
    state: &mut VoipTabState,
    voip: &mut VoipService,
    config: &mut AppConfig,
) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_height(ui.available_height());
        ui.label(
            RichText::new("Channels & Pilots (double-click to join)")
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );

        show_channel_tree_well(ui, state, voip);
        show_tx_mode_row(ui, state, voip, config);
        show_ptt_and_mute_row(ui, voip, config);
        show_volume_sliders_row(ui, state, voip, config);
        show_audio_meters_row(ui, voip);
        show_audio_device_selectors_row(ui, voip);
    });
}

/// Renders the channel text header with Clear View and Demo Msg controls.
fn show_chat_header_row(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Channel Text")
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(theme::slate_button("Clear View")).clicked() {
                voip.text_messages.clear();
                state.chat_cache_nonce = state.chat_cache_nonce.wrapping_add(1);
            }
            if ui.add(theme::slate_button("Demo Msg")).clicked() {
                voip.text_messages.push_front(MumbleTextMsg {
                    timestamp: chrono::Utc::now().format("%H:%M:%S").to_string(),
                    sender: "FleetCommander".to_string(),
                    body: "Check comms — align to staging gate, hold cloak on jump.".to_string(),
                    is_self: false,
                });
                while voip.text_messages.len() > MAX_VOIP_TEXT_MESSAGES {
                    voip.text_messages.pop_back();
                }
                state.chat_cache_nonce = state.chat_cache_nonce.wrapping_add(1);
            }
        });
    });
}

/// Renders a single cached chat message row, opening its first URL on click if present.
fn show_chat_message_row(ui: &mut egui::Ui, row: &CachedChatRow) {
    if let Some(primary_url) = row.urls.first() {
        let resp = ui
            .add(
                egui::Label::new(row.job.clone())
                    .truncate()
                    .sense(Sense::click()),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(&row.full_body);
        if resp.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(primary_url));
        }
    } else {
        ui.add(egui::Label::new(row.job.clone()).truncate())
            .on_hover_text(&row.full_body);
    }
}

/// Renders the scrollable channel text and recent VOIP diagnostic log well.
fn show_chat_messages_well(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &VoipService) {
    state.ensure_chat_cached(voip);

    let chat_h = (ui.available_height() - 36.0).max(160.0);
    theme::well_frame().show(ui, |ui| {
        ui.set_min_size(egui::vec2(ui.available_width(), chat_h));
        if voip.text_messages.is_empty() && voip.logs.is_empty() {
            ui.label(
                RichText::new("VOIP ready (48 kHz Pure-Rust Opus). Enter alliance Mumble host and pilot name to connect.")
                    .color(theme::BONE_MUTED)
                    .italics()
                    .small(),
            );
        }
        let row_h = 20.0;
        let msg_count = state.cached_chat_rows.len();
        let log_count = voip.logs.len().min(6);
        let total_rows = msg_count + log_count;
        ScrollArea::vertical()
            .id_salt("voip_chat_well")
            .max_height(chat_h)
            .show_rows(ui, row_h, total_rows, |ui, range| {
                for row_idx in range {
                    if row_idx < msg_count {
                        if let Some(row) = state.cached_chat_rows.get(row_idx) {
                            show_chat_message_row(ui, row);
                        }
                    } else if let Some(l) = voip.logs.get(row_idx - msg_count) {
                        ui.add(
                            egui::Label::new(
                                RichText::new(l)
                                    .monospace()
                                    .color(theme::BONE_MUTED)
                                    .small(),
                            )
                            .truncate(),
                        );
                    }
                }
            });
    });
}

/// Renders the channel text compose input and Send button.
fn show_chat_compose_row(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 70.0).max(120.0);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut state.chat_input)
                .desired_width(w)
                .hint_text(theme::placeholder(
                    "Message active channel... (Enter to send)",
                )),
        );
        if (ui.add(theme::crimson_button("Send")).clicked()
            || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))))
            && !state.chat_input.trim().is_empty()
        {
            voip.send_channel_text(&state.chat_input);
            state.chat_input.clear();
            state.chat_cache_nonce = state.chat_cache_nonce.wrapping_add(1);
        }
    });
}

/// Renders the right-hand channel text card.
fn show_channel_chat(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_height(ui.available_height());
        show_chat_header_row(ui, state, voip);
        show_chat_messages_well(ui, state, voip);
        show_chat_compose_row(ui, state, voip);
    });
}

/// Renders the TeamSpeak join-link dialog.
fn show_teamspeak_dialog(ctx: &egui::Context, state: &mut VoipTabState) {
    if !state.show_teamspeak_dialog {
        return;
    }
    let mut open = true;
    egui::Window::new("Open in TeamSpeak")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_max_width(380.0);
            show_teamspeak_form(ui, state);
            show_teamspeak_actions(ui, ctx, state);
        });
    state.show_teamspeak_dialog = open && state.show_teamspeak_dialog;
}

/// Renders the TeamSpeak client, host, port, and channel inputs.
fn show_teamspeak_form(ui: &mut egui::Ui, state: &mut VoipTabState) {
    ui.label(
        RichText::new(
            "Build a join link and hand it to the TeamSpeak client installed on this system.",
        )
        .small()
        .color(theme::BONE_MUTED),
    );
    ui.add_space(6.0);
    egui::Grid::new("teamspeak_link_grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Client:");
            egui::ComboBox::from_id_salt("teamspeak_scheme")
                .selected_text(state.teamspeak_scheme.label())
                .width(230.0)
                .show_ui(ui, |ui| {
                    for scheme in TeamspeakScheme::ALL {
                        ui.selectable_value(&mut state.teamspeak_scheme, scheme, scheme.label());
                    }
                });
            ui.end_row();

            ui.label("Host:");
            ui.add(
                egui::TextEdit::singleline(&mut state.teamspeak_host)
                    .desired_width(260.0)
                    .hint_text(theme::placeholder("ts.example.com")),
            );
            ui.end_row();

            ui.label("Port:");
            ui.add(egui::DragValue::new(&mut state.teamspeak_port).range(1..=65535));
            ui.end_row();

            ui.label("Channel:");
            ui.add(
                egui::TextEdit::singleline(&mut state.teamspeak_channel)
                    .desired_width(260.0)
                    .hint_text(theme::placeholder("Optional name or numeric ID")),
            );
            ui.end_row();
        });
}

/// Renders the live link preview, action buttons, and credential note.
fn show_teamspeak_actions(ui: &mut egui::Ui, ctx: &egui::Context, state: &mut VoipTabState) {
    ui.add_space(6.0);
    let link = build_teamspeak_url(
        state.teamspeak_scheme,
        &state.teamspeak_host,
        state.teamspeak_port,
        &state.teamspeak_channel,
    );
    match &link {
        Ok(url) => {
            ui.label(
                RichText::new(url)
                    .monospace()
                    .small()
                    .color(theme::BONE_MUTED),
            );
        }
        Err(err) => {
            ui.label(RichText::new(*err).small().color(theme::CARTEL_ALERT));
        }
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(link.is_ok(), theme::crimson_button("Open TeamSpeak"))
            .clicked()
            && let Ok(url) = &link
        {
            ctx.open_url(egui::OpenUrl::new_tab(url));
            state.show_teamspeak_dialog = false;
        }
        if ui
            .add_enabled(link.is_ok(), theme::slate_button("Copy Link"))
            .clicked()
            && let Ok(url) = &link
        {
            ctx.copy_text(url.clone());
        }
        if ui.add(theme::slate_button("Cancel")).clicked() {
            state.show_teamspeak_dialog = false;
        }
    });
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "A.U.R.A. does not connect to TeamSpeak or store server credentials. Enter any server or channel password in the TeamSpeak client.",
        )
        .small()
        .color(theme::BONE_MUTED),
    );
}

/// Renders Tab 10: the built-in Mumble VOIP client interface.
pub fn show(
    ui: &mut egui::Ui,
    state: &mut VoipTabState,
    voip: &mut VoipService,
    config: &mut AppConfig,
) {
    if !state.devices_requested {
        state.devices_requested = true;
        voip.request_refresh_audio_devices();
    }
    state.flush_dirty_config(config);

    show_session_header(ui, state, voip);

    ui.columns(2, |cols| {
        show_channels_and_controls(&mut cols[0], state, voip, config);
        show_channel_chat(&mut cols[1], state, voip);
    });

    show_teamspeak_dialog(ui.ctx(), state);
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    #[test]
    fn token_hint_fits_credentials_row() {
        let ctx = egui::Context::default();
        theme::apply_angel_cartel_theme(&ctx);
        let mut state = VoipTabState::default();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1360., 840.),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .show(ctx, |ui| show_session_credentials_row(ui, &mut state));
            },
        );
        assert!(output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()=="ACL tokens (comma)" && shape.clip_rect.contains_rect(t.visual_bounding_rect()))));
    }
}
