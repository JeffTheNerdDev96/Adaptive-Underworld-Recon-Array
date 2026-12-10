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
use crate::subsystems::voip_mumble::{
    MumbleChannel, MumbleTextMsg, MumbleUser, VoipConnectionState, VoipService,
};
use crate::ui::theme;
use egui::text::{LayoutJob, TextFormat};
use egui::{CursorIcon, FontId, ProgressBar, RichText, ScrollArea, Sense, Stroke};
use std::time::{Duration, Instant};

const MAX_VOIP_TEXT_MESSAGES: usize = 300;
const CONFIG_DEBOUNCE_DELAY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
pub enum ChannelTreeRow {
    Channel {
        id: u32,
        depth: usize,
        name: String,
        user_count: usize,
    },
    User {
        depth: usize,
        session: u32,
        name: String,
        status: &'static str,
        is_speaking: bool,
    },
}

struct CachedChatRow {
    job: LayoutJob,
    urls: Vec<String>,
    full_body: String,
}

pub struct VoipTabState {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub tokens_input: String,
    pub auto_channel: String,
    pub allow_self_signed: bool,
    pub chat_input: String,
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

/// Build a cycle-safe, deterministically sorted pre-order flat display list of channels & users.
/// Uses an explicit iterative DFS stack and `visited: FxHashSet<u32>` so arbitrary channel parent
/// cycles (self-loops, 2-node cycles, N-node cycles) never stack overflow.
pub fn build_channel_tree_rows(voip: &VoipService) -> Vec<ChannelTreeRow> {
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
    roots.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    for list in children_by_parent.values_mut() {
        list.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
    }

    let mut rows = Vec::with_capacity(voip.channels.len() + voip.users.len());
    let mut visited: FxHashSet<u32> =
        FxHashSet::with_capacity_and_hasher(voip.channels.len(), Default::default());
    let mut stack: Vec<(u32, usize)> = Vec::with_capacity(32);

    let push_subtree = |start_id: u32,
                        stack: &mut Vec<(u32, usize)>,
                        visited: &mut FxHashSet<u32>,
                        rows: &mut Vec<ChannelTreeRow>| {
        stack.push((start_id, 0));
        while let Some((cid, depth)) = stack.pop() {
            if !visited.insert(cid) {
                continue;
            }
            let Some(ch) = voip.channels.get(&cid) else {
                continue;
            };
            let users = users_by_ch.get(&cid);
            let user_count = users.map(Vec::len).unwrap_or(0);
            rows.push(ChannelTreeRow::Channel {
                id: ch.id,
                depth,
                name: ch.name.clone(),
                user_count,
            });
            if let Some(ulist) = users {
                for u in ulist {
                    let status = if u.self_deaf || u.deaf {
                        " [DEAF]"
                    } else if u.self_mute || u.mute {
                        " [MUTE]"
                    } else {
                        ""
                    };
                    rows.push(ChannelTreeRow::User {
                        depth,
                        session: u.session,
                        name: u.name.clone(),
                        status,
                        is_speaking: u.is_speaking,
                    });
                }
            }
            if let Some(children) = children_by_parent.get(&cid) {
                for child in children.iter().rev() {
                    if !visited.contains(&child.id) {
                        stack.push((child.id, depth + 1));
                    }
                }
            }
        }
    };

    for r in roots {
        if !visited.contains(&r.id) {
            push_subtree(r.id, &mut stack, &mut visited, &mut rows);
        }
    }

    // Also traverse any disconnected pure-cycle components deterministically (B04)
    if visited.len() < voip.channels.len() {
        let mut remaining: Vec<&MumbleChannel> = voip
            .channels
            .values()
            .filter(|c| !visited.contains(&c.id))
            .collect();
        remaining.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        for ch in remaining {
            if !visited.contains(&ch.id) {
                push_subtree(ch.id, &mut stack, &mut visited, &mut rows);
            }
        }
    }

    rows
}

fn build_chat_row(msg: &MumbleTextMsg) -> CachedChatRow {
    let font_id = FontId::proportional(12.0);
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
    fn ensure_tree_cached(&mut self, voip: &VoipService) {
        let rev = voip.revision();
        if self.cached_tree_rev == Some(rev) {
            return;
        }
        self.cached_tree_rev = Some(rev);
        self.cached_tree = build_channel_tree_rows(voip);
    }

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

    fn flush_dirty_config(&mut self, config: &AppConfig) {
        if let Some(since) = self.config_dirty_since
            && since.elapsed() >= CONFIG_DEBOUNCE_DELAY
        {
            self.config_dirty_since = None;
            let _ = config.save();
        }
    }
}

#[inline]
fn safe_meter_level(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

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
            ui.add(
                egui::TextEdit::singleline(&mut state.host)
                    .desired_width(170.0)
                    .hint_text("mumble.alliance.net"),
            );
            ui.label(RichText::new("Port:").small());
            ui.add(egui::DragValue::new(&mut state.port).range(1..=65535));
            ui.label(RichText::new("Pilot:").small());
            ui.add(
                egui::TextEdit::singleline(&mut state.username)
                    .desired_width(140.0)
                    .hint_text("PilotName"),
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
}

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
                        let Some(row) = state.cached_tree.get(idx) else {
                            continue;
                        };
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
                                    format!("{}📁 {} ({})", indent, name, user_count)
                                } else {
                                    format!("{}📁 {}", indent, name)
                                };
                                ui.horizontal(|ui| {
                                    let resp = ui.selectable_label(is_cur, label);
                                    if resp.double_clicked() {
                                        join_target = Some(*id);
                                    }
                                    if !is_cur
                                        && voip.state == VoipConnectionState::Connected
                                        && ui.small_button("Join").clicked()
                                    {
                                        join_target = Some(*id);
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
                                    ("🔊", theme::STATUS_ONLINE)
                                } else if Some(*session) == voip.self_session {
                                    ("★", theme::HUD_CYAN)
                                } else {
                                    ("•", theme::BONE_IVORY)
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!(
                                            "{}    {} {}{}",
                                            indent, icon, name, status
                                        ))
                                        .color(color)
                                        .small(),
                                    )
                                    .truncate(),
                                );
                            }
                        }
                    }
                });
        });
        if let Some(ch_id) = join_target {
            voip.join_channel(ch_id);
        }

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
                let vad_resp = ui.add(
                    egui::Slider::new(&mut config.voip_vad_threshold, 0.005..=0.25)
                        .fixed_decimals(3),
                );
                if vad_resp.changed() {
                    voip.set_tx_mode(config.voip_tx_mode, config.voip_vad_threshold);
                    state.config_dirty_since = Some(Instant::now());
                }
                if vad_resp.drag_stopped() || vad_resp.lost_focus() {
                    state.config_dirty_since = None;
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
                    if voip.self_mute { "🔇 Muted" } else { "Mute" },
                )
                .clicked()
            {
                voip.set_mute_deaf(!voip.self_mute, voip.self_deaf);
            }
            if ui
                .selectable_label(
                    voip.self_deaf,
                    if voip.self_deaf {
                        "🔕 Deaf"
                    } else {
                        "Deafen"
                    },
                )
                .clicked()
            {
                voip.set_mute_deaf(voip.self_mute, !voip.self_deaf);
            }
        });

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
    });
}

fn show_channel_chat(ui: &mut egui::Ui, state: &mut VoipTabState, voip: &mut VoipService) {
    theme::card_frame().show(ui, |ui| {
        ui.set_min_height(ui.available_height());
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
                        body: "Check comms — align to staging gate, hold cloak on jump."
                            .to_string(),
                        is_self: false,
                    });
                    while voip.text_messages.len() > MAX_VOIP_TEXT_MESSAGES {
                        voip.text_messages.pop_back();
                    }
                    state.chat_cache_nonce = state.chat_cache_nonce.wrapping_add(1);
                }
            });
        });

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
                            let Some(row) = state.cached_chat_rows.get(row_idx) else {
                                continue;
                            };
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
                        } else {
                            let log_idx = row_idx - msg_count;
                            if let Some(l) = voip.logs.get(log_idx) {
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
                state.chat_cache_nonce = state.chat_cache_nonce.wrapping_add(1);
            }
        });
    });
}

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
}
