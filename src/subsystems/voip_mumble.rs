// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Built-in Mumble VOIP Client Subsystem:
// - TLS control channel (port 64738) with Mumble protobuf framing (Version,
//   Authenticate, Ping, ChannelState, UserState, TextMessage)
// - Channel tree with join, server-synced mute/deafen, hold-to-talk PTT state
// - Audio input/output device enumeration & live input level meter via `cpal`
// - OPSEC: Ephemeral in-memory credentials wiped on disconnect; explicit
//   per-session opt-in required for self-signed community Mumble servers.

use chrono::Utc;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{unbounded, Receiver, Sender};
use native_tls::TlsConnector;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct MumbleChannel {
    pub id: u32,
    pub parent_id: Option<u32>,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct MumbleUser {
    pub session: u32,
    pub name: String,
    pub channel_id: u32,
    pub self_mute: bool,
    pub self_deaf: bool,
}

#[derive(Debug, Clone)]
pub struct MumbleTextMsg {
    pub timestamp: String,
    pub sender: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoipConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

pub enum VoipCommand {
    JoinChannel(u32),
    SetMuteDeaf { mute: bool, deaf: bool },
    SendChannelText { channel_id: u32, body: String },
    Disconnect,
}

pub enum VoipEvent {
    StateChanged(VoipConnectionState),
    ChannelUpdated(MumbleChannel),
    UserUpdated(MumbleUser),
    UserRemoved(u32),
    SelfSession(u32),
    TextReceived(MumbleTextMsg),
    Log(String),
}

// ============================================================================
// Minimal Mumble Protobuf Wire Encoder/Decoder (no protoc dependency)
// ============================================================================

const MSG_VERSION: u16 = 0;
const MSG_PING: u16 = 3;
const MSG_AUTHENTICATE: u16 = 2;
const MSG_SERVER_SYNC: u16 = 5;
const MSG_CHANNEL_STATE: u16 = 7;
const MSG_USER_REMOVE: u16 = 8;
const MSG_USER_STATE: u16 = 9;
const MSG_TEXT_MESSAGE: u16 = 11;

fn pb_write_varint(out: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

fn pb_write_field_varint(out: &mut Vec<u8>, field: u32, val: u64) {
    pb_write_varint(out, ((field as u64) << 3) | 0);
    pb_write_varint(out, val);
}

fn pb_write_field_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    pb_write_varint(out, ((field as u64) << 3) | 2);
    pb_write_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn pb_read_varint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *pos < data.len() && shift < 64 {
        let b = data[*pos];
        *pos += 1;
        result |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn pb_parse_fields(data: &[u8]) -> Vec<(u32, u8, Vec<u8>, u64)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < data.len() {
        let Some(tag) = pb_read_varint(data, &mut pos) else {
            break;
        };
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x7) as u8;
        match wire {
            0 => {
                let Some(v) = pb_read_varint(data, &mut pos) else {
                    break;
                };
                out.push((field, wire, Vec::new(), v));
            }
            2 => {
                let Some(len) = pb_read_varint(data, &mut pos) else {
                    break;
                };
                let len = len as usize;
                if pos + len > data.len() {
                    break;
                }
                let bytes = data[pos..pos + len].to_vec();
                pos += len;
                out.push((field, wire, bytes, 0));
            }
            1 => {
                if pos + 8 > data.len() {
                    break;
                }
                pos += 8;
            }
            5 => {
                if pos + 4 > data.len() {
                    break;
                }
                pos += 4;
            }
            _ => break,
        }
    }
    out
}

fn send_mumble_packet<W: Write>(w: &mut W, msg_type: u16, payload: &[u8]) -> Result<(), String> {
    let mut header = [0u8; 6];
    header[0..2].copy_from_slice(&msg_type.to_be_bytes());
    header[2..6].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    w.write_all(&header).map_err(|e| e.to_string())?;
    if !payload.is_empty() {
        w.write_all(payload).map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())
}

// ============================================================================
// Audio Device Enumeration & Live Mic Level Monitor
// ============================================================================

pub fn list_audio_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|devs| {
            devs.filter_map(|d| d.name().ok())
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|devs| {
            devs.filter_map(|d| d.name().ok())
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    (inputs, outputs)
}

pub struct VoipService {
    pub state: VoipConnectionState,
    pub channels: BTreeMap<u32, MumbleChannel>,
    pub users: BTreeMap<u32, MumbleUser>,
    pub self_session: Option<u32>,
    pub current_channel_id: u32,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub ptt_active: bool,
    pub input_devices: Vec<String>,
    pub output_devices: Vec<String>,
    pub selected_input: String,
    pub selected_output: String,
    pub mic_level: f32,
    pub text_messages: VecDeque<MumbleTextMsg>,
    pub logs: VecDeque<String>,
    cmd_tx: Option<Sender<VoipCommand>>,
    ev_rx: Option<Receiver<VoipEvent>>,
    mic_peak_bits: Arc<AtomicU32>,
    _mic_stream: Option<cpal::Stream>,
}

impl Default for VoipService {
    fn default() -> Self {
        Self::new()
    }
}

impl VoipService {
    pub fn new() -> Self {
        let (inputs, outputs) = list_audio_devices();
        let selected_input = inputs.first().cloned().unwrap_or_else(|| "System Default".to_string());
        let selected_output = outputs.first().cloned().unwrap_or_else(|| "System Default".to_string());
        Self {
            state: VoipConnectionState::Disconnected,
            channels: BTreeMap::new(),
            users: BTreeMap::new(),
            self_session: None,
            current_channel_id: 0,
            self_mute: false,
            self_deaf: false,
            ptt_active: false,
            input_devices: inputs,
            output_devices: outputs,
            selected_input,
            selected_output,
            mic_level: 0.0,
            text_messages: VecDeque::with_capacity(300),
            logs: VecDeque::with_capacity(200),
            cmd_tx: None,
            ev_rx: None,
            mic_peak_bits: Arc::new(AtomicU32::new(0)),
            _mic_stream: None,
        }
    }

    pub fn refresh_audio_devices(&mut self) {
        let (inputs, outputs) = list_audio_devices();
        self.input_devices = inputs;
        self.output_devices = outputs;
    }

    pub fn start_mic_monitor(&mut self) {
        let host = cpal::default_host();
        let device = host
            .input_devices()
            .ok()
            .and_then(|mut devs| devs.find(|d| d.name().ok().as_deref() == Some(self.selected_input.as_str())))
            .or_else(|| host.default_input_device());

        let Some(dev) = device else {
            return;
        };
        let Ok(config) = dev.default_input_config() else {
            return;
        };
        let peak_atomic = self.mic_peak_bits.clone();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => dev.build_input_stream(
                &config.into(),
                move |data: &[f32], _| {
                    let peak = data.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
                    peak_atomic.store(peak.to_bits(), Ordering::Relaxed);
                },
                |_| {},
                None,
            ),
            cpal::SampleFormat::I16 => dev.build_input_stream(
                &config.into(),
                move |data: &[i16], _| {
                    let peak = data
                        .iter()
                        .fold(0.0f32, |acc, &s| acc.max((s as f32 / i16::MAX as f32).abs()));
                    peak_atomic.store(peak.to_bits(), Ordering::Relaxed);
                },
                |_| {},
                None,
            ),
            _ => return,
        };
        if let Ok(st) = stream {
            if st.play().is_ok() {
                self._mic_stream = Some(st);
            }
        }
    }

    pub fn connect(
        &mut self,
        host: String,
        port: u16,
        username: String,
        mut password: String,
        allow_self_signed: bool,
    ) {
        self.disconnect();
        let (cmd_tx, cmd_rx) = unbounded();
        let (ev_tx, ev_rx) = unbounded();
        self.cmd_tx = Some(cmd_tx);
        self.ev_rx = Some(ev_rx);
        self.state = VoipConnectionState::Connecting;
        self.start_mic_monitor();

        thread::spawn(move || {
            let res = run_mumble_session(
                &host,
                port,
                &username,
                &password,
                allow_self_signed,
                &cmd_rx,
                &ev_tx,
            );
            // Zeroize ephemeral password immediately on exit
            unsafe {
                for b in password.as_bytes_mut() {
                    std::ptr::write_volatile(b, 0);
                }
            }
            password.clear();

            match res {
                Ok(()) => {
                    let _ = ev_tx.send(VoipEvent::StateChanged(VoipConnectionState::Disconnected));
                }
                Err(e) => {
                    let _ = ev_tx.send(VoipEvent::Log(format!("Mumble error: {}", e)));
                    let _ = ev_tx.send(VoipEvent::StateChanged(VoipConnectionState::Error(e)));
                }
            }
        });
    }

    pub fn disconnect(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.send(VoipCommand::Disconnect);
        }
        self._mic_stream = None;
        self.mic_level = 0.0;
        self.state = VoipConnectionState::Disconnected;
        self.channels.clear();
        self.users.clear();
        self.self_session = None;
    }

    pub fn join_channel(&mut self, channel_id: u32) {
        self.current_channel_id = channel_id;
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(VoipCommand::JoinChannel(channel_id));
        }
    }

    pub fn set_mute_deaf(&mut self, mute: bool, deaf: bool) {
        self.self_mute = mute || deaf;
        self.self_deaf = deaf;
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(VoipCommand::SetMuteDeaf {
                mute: self.self_mute,
                deaf: self.self_deaf,
            });
        }
    }

    pub fn send_channel_text(&self, body: &str) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(VoipCommand::SendChannelText {
                channel_id: self.current_channel_id,
                body: body.to_string(),
            });
        }
    }

    pub fn poll(&mut self) {
        let raw_peak = f32::from_bits(self.mic_peak_bits.load(Ordering::Relaxed));
        self.mic_level = (self.mic_level * 0.7 + raw_peak * 0.3).clamp(0.0, 1.0);

        let Some(ref rx) = self.ev_rx else {
            return;
        };
        while let Ok(ev) = rx.try_recv() {
            match ev {
                VoipEvent::StateChanged(st) => self.state = st,
                VoipEvent::ChannelUpdated(ch) => {
                    self.channels.insert(ch.id, ch);
                }
                VoipEvent::UserUpdated(u) => {
                    if Some(u.session) == self.self_session {
                        self.current_channel_id = u.channel_id;
                    }
                    self.users.insert(u.session, u);
                }
                VoipEvent::UserRemoved(sess) => {
                    self.users.remove(&sess);
                }
                VoipEvent::SelfSession(sess) => {
                    self.self_session = Some(sess);
                }
                VoipEvent::TextReceived(msg) => {
                    self.text_messages.push_front(msg);
                    while self.text_messages.len() > 300 {
                        self.text_messages.pop_back();
                    }
                }
                VoipEvent::Log(line) => {
                    self.logs.push_front(format!("[{}] {}", Utc::now().format("%H:%M:%S"), line));
                    while self.logs.len() > 150 {
                        self.logs.pop_back();
                    }
                }
            }
        }
    }
}

fn run_mumble_session(
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    allow_self_signed: bool,
    cmd_rx: &Receiver<VoipCommand>,
    ev_tx: &Sender<VoipEvent>,
) -> Result<(), String> {
    let _ = ev_tx.send(VoipEvent::Log(format!("Connecting to Mumble {}:{}...", host, port)));

    let tcp = TcpStream::connect((host, port)).map_err(|e| format!("TCP connect failed: {}", e))?;
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();

    let connector = TlsConnector::builder()
        .danger_accept_invalid_certs(allow_self_signed)
        .build()
        .map_err(|e| format!("TLS init failed: {}", e))?;
    let mut tls = connector
        .connect(host, tcp)
        .map_err(|e| format!("Mumble TLS handshake failed: {}", e))?;

    // 1. Send Version (1.4.0 => (1<<16)|(4<<8)|0)
    let mut ver_pb = Vec::new();
    pb_write_field_varint(&mut ver_pb, 1, (1 << 16) | (4 << 8));
    pb_write_field_bytes(&mut ver_pb, 2, b"A.U.R.A. Standard 1.0");
    pb_write_field_bytes(&mut ver_pb, 3, std::env::consts::OS.as_bytes());
    send_mumble_packet(&mut tls, MSG_VERSION, &ver_pb)?;

    // 2. Send Authenticate
    let mut auth_pb = Vec::new();
    pb_write_field_bytes(&mut auth_pb, 1, username.as_bytes());
    if !password.is_empty() {
        pb_write_field_bytes(&mut auth_pb, 2, password.as_bytes());
    }
    pb_write_field_varint(&mut auth_pb, 5, 1); // opus = true
    send_mumble_packet(&mut tls, MSG_AUTHENTICATE, &auth_pb)?;

    let _ = ev_tx.send(VoipEvent::StateChanged(VoipConnectionState::Connected));
    let _ = ev_tx.send(VoipEvent::Log(format!("Authenticated to {} as {}", host, username)));

    tls.get_ref()
        .set_read_timeout(Some(Duration::from_millis(120)))
        .ok();
    let mut last_ping = Instant::now();
    let mut self_session: u32 = 0;

    loop {
        // Periodic Mumble Ping (every 15s)
        if last_ping.elapsed() >= Duration::from_secs(15) {
            last_ping = Instant::now();
            let mut ping_pb = Vec::new();
            pb_write_field_varint(&mut ping_pb, 1, Utc::now().timestamp() as u64);
            let _ = send_mumble_packet(&mut tls, MSG_PING, &ping_pb);
        }

        // Handle UI commands
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                VoipCommand::Disconnect => return Ok(()),
                VoipCommand::JoinChannel(ch_id) => {
                    let mut pb = Vec::new();
                    pb_write_field_varint(&mut pb, 1, self_session as u64);
                    pb_write_field_varint(&mut pb, 5, ch_id as u64);
                    let _ = send_mumble_packet(&mut tls, MSG_USER_STATE, &pb);
                }
                VoipCommand::SetMuteDeaf { mute, deaf } => {
                    let mut pb = Vec::new();
                    pb_write_field_varint(&mut pb, 1, self_session as u64);
                    pb_write_field_varint(&mut pb, 9, u64::from(mute));
                    pb_write_field_varint(&mut pb, 10, u64::from(deaf));
                    let _ = send_mumble_packet(&mut tls, MSG_USER_STATE, &pb);
                }
                VoipCommand::SendChannelText { channel_id, body } => {
                    let mut pb = Vec::new();
                    pb_write_field_varint(&mut pb, 3, channel_id as u64);
                    pb_write_field_bytes(&mut pb, 5, body.as_bytes());
                    let _ = send_mumble_packet(&mut tls, MSG_TEXT_MESSAGE, &pb);
                }
            }
        }

        // Read 6-byte Mumble frame header
        let mut hdr = [0u8; 6];
        match tls.read_exact(&mut hdr) {
            Ok(()) => {
                let msg_type = u16::from_be_bytes([hdr[0], hdr[1]]);
                let len = u32::from_be_bytes([hdr[2], hdr[3], hdr[4], hdr[5]]) as usize;
                if len > 2_097_152 {
                    return Err("Oversized Mumble frame received".to_string());
                }
                let mut payload = vec![0u8; len];
                if len > 0 {
                    tls.read_exact(&mut payload).map_err(|e| e.to_string())?;
                }
                let fields = pb_parse_fields(&payload);
                match msg_type {
                    MSG_SERVER_SYNC => {
                        for (f, _, _, v) in fields {
                            if f == 1 {
                                self_session = v as u32;
                                let _ = ev_tx.send(VoipEvent::SelfSession(self_session));
                            }
                        }
                    }
                    MSG_CHANNEL_STATE => {
                        let mut id = 0u32;
                        let mut parent = None;
                        let mut name = String::new();
                        for (f, _, b, v) in fields {
                            match f {
                                1 => id = v as u32,
                                2 => parent = Some(v as u32),
                                3 => name = String::from_utf8_lossy(&b).into_owned(),
                                _ => {}
                            }
                        }
                        let _ = ev_tx.send(VoipEvent::ChannelUpdated(MumbleChannel {
                            id,
                            parent_id: parent,
                            name,
                        }));
                    }
                    MSG_USER_STATE => {
                        let mut session = 0u32;
                        let mut name = String::new();
                        let mut channel_id = 0u32;
                        let mut self_mute = false;
                        let mut self_deaf = false;
                        for (f, _, b, v) in fields {
                            match f {
                                1 => session = v as u32,
                                3 => name = String::from_utf8_lossy(&b).into_owned(),
                                5 => channel_id = v as u32,
                                9 => self_mute = v != 0,
                                10 => self_deaf = v != 0,
                                _ => {}
                            }
                        }
                        if !name.is_empty() {
                            let _ = ev_tx.send(VoipEvent::UserUpdated(MumbleUser {
                                session,
                                name,
                                channel_id,
                                self_mute,
                                self_deaf,
                            }));
                        }
                    }
                    MSG_USER_REMOVE => {
                        for (f, _, _, v) in fields {
                            if f == 1 {
                                let _ = ev_tx.send(VoipEvent::UserRemoved(v as u32));
                            }
                        }
                    }
                    MSG_TEXT_MESSAGE => {
                        let mut actor = 0u32;
                        let mut msg = String::new();
                        for (f, _, b, v) in fields {
                            match f {
                                1 => actor = v as u32,
                                5 => msg = String::from_utf8_lossy(&b).into_owned(),
                                _ => {}
                            }
                        }
                        let _ = ev_tx.send(VoipEvent::TextReceived(MumbleTextMsg {
                            timestamp: Utc::now().format("%H:%M:%S").to_string(),
                            sender: format!("User#{}", actor),
                            body: msg,
                        }));
                    }
                    _ => {}
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => return Err(format!("Mumble connection closed: {}", e)),
        }
    }
}
