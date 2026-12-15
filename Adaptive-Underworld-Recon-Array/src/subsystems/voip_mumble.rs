// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Built-in Mumble VOIP Client Subsystem (100% Pure Rust):
// - TLS control channel (port 64738) with Mumble protobuf framing (Version,
//   Authenticate, Ping, Reject, ServerSync, ChannelState, ChannelRemove,
//   UserState, UserRemove, TextMessage)
// - Real 48 kHz mono Opus voice comms over Mumble UDPTunnel (type 1) using
//   `rusty-opus` (pure Rust RFC 6716 encoder/decoder, zero C/FFI dependencies)
// - Full-duplex audio capture & multi-speaker playback mixer via `cpal` with
//   automatic sample-rate resampling, input/output gain, PTT gating, and live
//   outbound/inbound level meters
// - Hierarchical channel tree with auto-join path support, speaking indicators,
//   server-synced mute/deafen, and channel text chat
// - OPSEC: Ephemeral in-memory credentials wiped on disconnect; explicit
//   per-session opt-in required for self-signed community Mumble servers.

//! Pure-Rust Mumble VOIP client: TLS Protobuf control channel, 48 kHz mono `rusty-opus` voice over `UDPTunnel`, and lock-free `cpal` audio mixer.

use crate::core::config::VoipTxMode;
use crate::core::fast_hash::FxHashMap;
use chrono::Utc;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use native_tls::TlsConnector;
use rusty_opus::{Application, OpusDecoder, OpusEncoder};
use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

/// Native Opus sample rate in Hz (48 kHz mono).
pub const OPUS_SAMPLE_RATE: usize = 48_000;
/// Samples per 20 ms Opus voice frame at 48 kHz mono.
pub const OPUS_FRAME_SAMPLES: usize = 960; // 20 ms at 48 kHz mono
const OPUS_MAX_DECODE_SAMPLES: usize = 5760; // 120 ms max Opus packet
const OPUS_BITRATE_BPS: i32 = 40_000;
/// Maximum buffered jitter samples per remote speaker (200 ms at 48 kHz).
pub const MAX_SPEAKER_QUEUE_SAMPLES: usize = 9_600; // 200 ms jitter cap per speaker
const PLAYBACK_RING_CAPACITY: usize = 16_384; // power of two (~340 ms at 48 kHz)
const MAX_MUMBLE_FRAME_LEN: usize = 2_097_152; // 2 MiB safety cap
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const SPEAKING_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const VAD_HANGOVER_MS: u64 = 250;
const VOIP_CHANNEL_CAP: usize = 256;
const MAX_CONCURRENT_SPEAKERS: usize = 256;
const SPEAKER_IDLE_EVICT: Duration = Duration::from_secs(60);
const MAX_MUMBLE_CHANNELS: usize = 1024;
const MAX_MUMBLE_USERS: usize = 2048;
const PING_LIVENESS_TIMEOUT: Duration = Duration::from_secs(45);

/// Metadata describing a Mumble server channel node.
#[derive(Debug, Clone)]
pub struct MumbleChannel {
    /// Server-assigned unique channel identifier (`0` is Root).
    pub id: u32,
    /// Optional parent channel identifier (`None` for Root).
    pub parent_id: Option<u32>,
    /// Display name of the channel.
    pub name: String,
    /// Optional HTML/text channel description.
    pub description: String,
}

/// Live state for a connected user on the Mumble server.
#[derive(Debug, Clone)]
pub struct MumbleUser {
    /// Server-assigned ephemeral session identifier.
    pub session: u32,
    /// User's display name.
    pub name: String,
    /// Current channel identifier the user occupies.
    pub channel_id: u32,
    /// Whether the user has muted their own microphone.
    pub self_mute: bool,
    /// Whether the user has deafened themselves.
    pub self_deaf: bool,
    /// Whether the server has muted this user.
    pub mute: bool,
    /// Whether the server has deafened this user.
    pub deaf: bool,
    /// Whether voice packets are currently being received from this user.
    pub is_speaking: bool,
}

/// A chat message sent or received on a Mumble channel.
#[derive(Debug, Clone)]
pub struct MumbleTextMsg {
    /// Formatted `HH:MM:SS` UTC timestamp.
    pub timestamp: String,
    /// Display name of the sender.
    pub sender: String,
    /// Message text body.
    pub body: String,
    /// `true` if sent by the local user.
    pub is_self: bool,
}

/// Connection lifecycle state for [`VoipService`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoipConnectionState {
    /// No active connection.
    Disconnected,
    /// Establishing TCP/TLS connection to the server.
    Connecting,
    /// TLS established; waiting for `ServerSync`.
    Authenticating,
    /// Authenticated and synced with the Mumble server.
    Connected,
    /// Disconnected due to a fatal connection or authentication error.
    Error(String),
}

/// Control commands sent from the UI thread to the Mumble session thread.
pub enum VoipCommand {
    /// Request to move the local user to the given channel ID.
    JoinChannel(u32),
    /// Synchronize local self-mute and self-deafen flags with the server.
    SetMuteDeaf { mute: bool, deaf: bool },
    /// Broadcast a text message to the specified channel ID.
    SendChannelText { channel_id: u32, body: String },
    /// Gracefully terminate the Mumble session.
    Disconnect,
}

/// Outbound PCM voice frames or speech-end markers sent from the capture callback.
// Intentionally unboxed so the real-time `cpal` capture callback performs zero heap allocations.
#[allow(clippy::large_enum_variant)]
enum OutboundAudioMsg {
    Frame([f32; OPUS_FRAME_SAMPLES]),
    Terminator,
}

/// Asynchronous events emitted by the Mumble session and audio threads to [`VoipService`].
pub enum VoipEvent {
    /// Connection state transition.
    StateChanged(VoipConnectionState),
    /// Channel created or updated on the server.
    ChannelUpdated(MumbleChannel),
    /// Channel removed from the server.
    ChannelRemoved(u32),
    /// Incremental patch to a user's session state.
    UserPatched {
        session: u32,
        name: Option<String>,
        channel_id: Option<u32>,
        self_mute: Option<bool>,
        self_deaf: Option<bool>,
        mute: Option<bool>,
        deaf: Option<bool>,
    },
    /// User disconnected from the server.
    UserRemoved(u32),
    /// Server-assigned session ID for the local client.
    SelfSession(u32),
    /// Remote user started or stopped transmitting voice.
    UserSpeaking { session: u32, speaking: bool },
    /// Channel text message received from the server.
    TextReceived(MumbleTextMsg),
    /// Non-fatal audio stream or codec error message.
    AudioError(String),
    /// Informational diagnostic log line.
    Log(String),
    /// Updated lists of available `(input, output)` audio device names.
    DevicesRefreshed(Vec<String>, Vec<String>),
}

// ============================================================================
// Minimal Mumble Protobuf Wire Encoder/Decoder (no protoc dependency)
// ============================================================================

const MSG_VERSION: u16 = 0;
const MSG_UDP_TUNNEL: u16 = 1;
const MSG_AUTHENTICATE: u16 = 2;
const MSG_PING: u16 = 3;
const MSG_REJECT: u16 = 4;
const MSG_SERVER_SYNC: u16 = 5;
const MSG_CHANNEL_REMOVE: u16 = 6;
const MSG_CHANNEL_STATE: u16 = 7;
const MSG_USER_REMOVE: u16 = 8;
const MSG_USER_STATE: u16 = 9;
const MSG_TEXT_MESSAGE: u16 = 11;

/// Borrowed parsed Protobuf field tuple: `(field_number, wire_type, bytes, varint)`.
type PbFieldRef<'a> = (u32, u8, &'a [u8], u64);

/// Outcome of reading a single Protobuf field from a byte slice.
enum PbFieldStep<'a> {
    Field(PbFieldRef<'a>),
    Skip,
    Done,
}

/// Append a Protobuf LEB128 unsigned varint to `out`.
pub fn pb_write_varint(out: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

/// Append a Protobuf varint field (`wire_type = 0`) to `out`.
pub fn pb_write_field_varint(out: &mut Vec<u8>, field: u32, val: u64) {
    pb_write_varint(out, (field as u64) << 3);
    pb_write_varint(out, val);
}

/// Append a Protobuf length-delimited field (`wire_type = 2`) to `out`.
pub fn pb_write_field_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    pb_write_varint(out, ((field as u64) << 3) | 2);
    pb_write_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

/// Read a single Protobuf LEB128 varint from `data` starting at `*pos`.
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

/// Decode one Protobuf field from `data` at `*pos`, advancing `*pos` on success.
fn pb_read_next_field<'a>(data: &'a [u8], pos: &mut usize) -> PbFieldStep<'a> {
    let Some(tag) = pb_read_varint(data, pos) else {
        return PbFieldStep::Done;
    };
    let field = (tag >> 3) as u32;
    let wire = (tag & 0x7) as u8;
    match wire {
        0 => match pb_read_varint(data, pos) {
            Some(v) => PbFieldStep::Field((field, wire, &[][..], v)),
            None => PbFieldStep::Done,
        },
        2 => {
            let Some(len_u64) = pb_read_varint(data, pos) else {
                return PbFieldStep::Done;
            };
            let Ok(len) = usize::try_from(len_u64) else {
                return PbFieldStep::Done;
            };
            if len > data.len().saturating_sub(*pos) {
                return PbFieldStep::Done;
            }
            let bytes = &data[*pos..*pos + len];
            *pos += len;
            PbFieldStep::Field((field, wire, bytes, 0))
        }
        1 if data.len().saturating_sub(*pos) >= 8 => {
            *pos += 8;
            PbFieldStep::Skip
        }
        5 if data.len().saturating_sub(*pos) >= 4 => {
            *pos += 4;
            PbFieldStep::Skip
        }
        _ => PbFieldStep::Done,
    }
}

/// Parse a Protobuf wire buffer into owned `(field, wire_type, bytes, varint)` tuples.
pub fn pb_parse_fields(data: &[u8]) -> Vec<(u32, u8, Vec<u8>, u64)> {
    let mut refs = Vec::new();
    pb_parse_fields_ref(data, &mut refs);
    refs.into_iter()
        .map(|(f, w, b, v)| (f, w, b.to_vec(), v))
        .collect()
}

/// Parse a Protobuf wire buffer into borrowed field tuples without per-field allocations.
fn pb_parse_fields_ref<'a>(data: &'a [u8], out: &mut Vec<PbFieldRef<'a>>) {
    out.clear();
    let mut pos = 0;
    while pos < data.len() {
        match pb_read_next_field(data, &mut pos) {
            PbFieldStep::Field(f) => out.push(f),
            PbFieldStep::Skip => {}
            PbFieldStep::Done => break,
        }
    }
}

/// Encode a Mumble `Authenticate` protobuf payload (username, optional password,
/// optional ACL access tokens on field 4, and `opus = true` on field 5).
pub fn encode_authenticate_payload(username: &str, password: &str, tokens: &[String]) -> Vec<u8> {
    let mut auth_pb = Vec::new();
    pb_write_field_bytes(&mut auth_pb, 1, username.as_bytes());
    if !password.is_empty() {
        pb_write_field_bytes(&mut auth_pb, 2, password.as_bytes());
    }
    for tok in tokens {
        let trimmed = tok.trim();
        if !trimmed.is_empty() {
            pb_write_field_bytes(&mut auth_pb, 4, trimmed.as_bytes());
        }
    }
    pb_write_field_varint(&mut auth_pb, 5, 1); // opus = true
    auth_pb
}

/// Encode a Mumble `Authenticate` payload into a [`Zeroizing`] buffer so credentials
/// are scrubbed from memory on drop.
fn encode_authenticate_payload_zeroizing<S: AsRef<str>>(
    username: &str,
    password: &str,
    tokens: &[S],
) -> Zeroizing<Vec<u8>> {
    let mut auth_pb = Zeroizing::new(Vec::new());
    pb_write_field_bytes(&mut auth_pb, 1, username.as_bytes());
    if !password.is_empty() {
        pb_write_field_bytes(&mut auth_pb, 2, password.as_bytes());
    }
    for tok in tokens {
        let trimmed = tok.as_ref().trim();
        if !trimmed.is_empty() {
            pb_write_field_bytes(&mut auth_pb, 4, trimmed.as_bytes());
        }
    }
    pb_write_field_varint(&mut auth_pb, 5, 1); // opus = true
    auth_pb
}

/// Write a 6-byte Mumble TCP frame header and payload to `w` and flush.
fn send_mumble_packet<W: Write>(w: &mut W, msg_type: u16, payload: &[u8]) -> Result<(), String> {
    let total_len = 6 + payload.len();
    let len_u32 =
        u32::try_from(payload.len()).map_err(|_| "Mumble payload too large".to_string())?;
    if total_len <= 2048 {
        let mut pkt = [0u8; 2048];
        pkt[0..2].copy_from_slice(&msg_type.to_be_bytes());
        pkt[2..6].copy_from_slice(&len_u32.to_be_bytes());
        if !payload.is_empty() {
            pkt[6..total_len].copy_from_slice(payload);
        }
        w.write_all(&pkt[..total_len]).map_err(|e| e.to_string())?;
    } else {
        let mut pkt = Vec::with_capacity(total_len);
        pkt.extend_from_slice(&msg_type.to_be_bytes());
        pkt.extend_from_slice(&len_u32.to_be_bytes());
        pkt.extend_from_slice(payload);
        w.write_all(&pkt).map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())
}

/// Connect to a TCP endpoint with an explicit per-address timeout so DNS/blackhole
/// servers cannot hang the background thread indefinitely.
pub fn connect_tcp_with_timeout(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<TcpStream, String> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS resolution failed for {}:{}: {}", host, port, e))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("No addresses resolved for {}:{}", host, port));
    }
    let mut last_err = String::new();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_err = e.to_string(),
        }
    }
    Err(format!("TCP connect timed out/failed: {}", last_err))
}

/// Stateful, incremental Mumble 6-byte-header + payload frame reader.
///
/// Preserves partial header and payload bytes across `WouldBlock` / `TimedOut`
/// reads so short socket read timeouts never drop bytes, desynchronize framing,
/// or cause spurious disconnects when a TLS record spans multiple TCP segments.
#[derive(Debug, Default)]
pub struct MumbleFrameReader {
    hdr: [u8; 6],
    hdr_filled: usize,
    msg_type: u16,
    payload: Vec<u8>,
    payload_len: usize,
    payload_filled: usize,
    reading_payload: bool,
}

/// Incrementally fill `buf[*filled..]` from `reader`, preserving progress on `WouldBlock`/`TimedOut`.
///
/// Returns `Ok(true)` once `buf` is completely filled, `Ok(false)` if the stream would block,
/// or `Err` on EOF or fatal I/O failure.
fn read_incremental<R: Read>(
    reader: &mut R,
    buf: &mut [u8],
    filled: &mut usize,
    eof_msg: &str,
) -> Result<bool, String> {
    while *filled < buf.len() {
        match reader.read(&mut buf[*filled..]) {
            Ok(0) => return Err(eof_msg.to_string()),
            Ok(n) => *filled += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
                return Ok(false);
            }
            Err(e) => return Err(format!("Mumble connection closed: {}", e)),
        }
    }
    Ok(true)
}

impl MumbleFrameReader {
    /// Create a new frame reader with empty internal buffers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse the completed 6-byte frame header and prepare payload state.
    ///
    /// Returns `Ok(Some(msg_type))` for zero-length frames that are immediately complete.
    fn finish_header(&mut self) -> Result<Option<u16>, String> {
        let msg_type = u16::from_be_bytes([self.hdr[0], self.hdr[1]]);
        let len = u32::from_be_bytes([self.hdr[2], self.hdr[3], self.hdr[4], self.hdr[5]]) as usize;
        if len > MAX_MUMBLE_FRAME_LEN {
            return Err("Oversized Mumble frame received".to_string());
        }
        self.msg_type = msg_type;
        self.payload_len = len;
        self.payload_filled = 0;
        if len == 0 {
            self.hdr_filled = 0;
            self.reading_payload = false;
            return Ok(Some(msg_type));
        }
        if self.payload.len() < len {
            self.payload.resize(len, 0);
        }
        self.reading_payload = true;
        Ok(None)
    }

    /// Attempt to read the next complete `(msg_type, payload)` frame, borrowing
    /// from the internal reusable payload buffer to avoid per-packet heap allocations.
    pub fn poll_frame_ref<R: Read>(
        &mut self,
        reader: &mut R,
    ) -> Result<Option<(u16, &[u8])>, String> {
        if !self.reading_payload {
            let ready = read_incremental(
                reader,
                &mut self.hdr,
                &mut self.hdr_filled,
                "Mumble connection closed by server",
            )?;
            if !ready {
                return Ok(None);
            }
            if let Some(empty_msg_type) = self.finish_header()? {
                return Ok(Some((empty_msg_type, &[][..])));
            }
        }

        let payload_ready = read_incremental(
            reader,
            &mut self.payload[..self.payload_len],
            &mut self.payload_filled,
            "Mumble connection closed mid-frame",
        )?;
        if !payload_ready {
            return Ok(None);
        }

        let msg_type = self.msg_type;
        let len = self.payload_len;
        self.hdr_filled = 0;
        self.payload_len = 0;
        self.payload_filled = 0;
        self.reading_payload = false;
        Ok(Some((msg_type, &self.payload[..len])))
    }

    /// Attempt to read the next complete `(msg_type, payload)` frame.
    ///
    /// Returns:
    /// - `Ok(Some((msg_type, payload)))` when a full frame has been assembled
    /// - `Ok(None)` when the underlying stream returned `WouldBlock` / `TimedOut`
    ///   (partial progress is preserved for the next call)
    /// - `Err(reason)` on EOF, oversized frame, or fatal I/O error
    pub fn poll_frame<R: Read>(
        &mut self,
        reader: &mut R,
    ) -> Result<Option<(u16, Vec<u8>)>, String> {
        Ok(self
            .poll_frame_ref(reader)?
            .map(|(msg_type, slice)| (msg_type, slice.to_vec())))
    }
}

// ============================================================================
// Mumble Audio Varint & Opus Packet Framing (Mumble Protocol Spec)
// ============================================================================

/// Single decoding step for a Mumble prefix-coded audio varint.
enum MumbleVarintStep {
    Value(u64),
    Negate,
}

/// Encode an unsigned integer using Mumble's big-endian prefix-coded varint format
/// (used in UDPTunnel voice packets, distinct from Protobuf LEB128 varints).
pub fn mumble_varint_encode(out: &mut Vec<u8>, value: u64) {
    if value < 0x80 {
        out.push(value as u8);
    } else if value < 0x4000 {
        out.push(0x80 | ((value >> 8) as u8));
        out.push((value & 0xFF) as u8);
    } else if value < 0x20_0000 {
        out.push(0xC0 | ((value >> 16) as u8));
        out.push(((value >> 8) & 0xFF) as u8);
        out.push((value & 0xFF) as u8);
    } else if value < 0x1000_0000 {
        out.push(0xE0 | ((value >> 24) as u8));
        out.push(((value >> 16) & 0xFF) as u8);
        out.push(((value >> 8) & 0xFF) as u8);
        out.push((value & 0xFF) as u8);
    } else if value < 0x1_0000_0000 {
        out.push(0xF0);
        out.extend_from_slice(&(value as u32).to_be_bytes());
    } else {
        out.push(0xF4);
        out.extend_from_slice(&value.to_be_bytes());
    }
}

/// Read `count` trailing bytes from `data` starting at `*pos`, advancing `*pos`.
fn take_varint_bytes<'a>(data: &'a [u8], pos: &mut usize, count: usize) -> Option<&'a [u8]> {
    let end = pos.checked_add(count)?;
    let bytes = data.get(*pos..end)?;
    *pos = end;
    Some(bytes)
}

/// Decode the body following the prefix byte of a Mumble audio varint.
fn decode_mumble_varint_step(first: u8, data: &[u8], pos: &mut usize) -> Option<MumbleVarintStep> {
    if (first & 0x80) == 0 {
        return Some(MumbleVarintStep::Value((first & 0x7F) as u64));
    }
    if (first & 0xC0) == 0x80 {
        let b = take_varint_bytes(data, pos, 1)?;
        return Some(MumbleVarintStep::Value(
            (((first & 0x3F) as u64) << 8) | b[0] as u64,
        ));
    }
    if (first & 0xE0) == 0xC0 {
        let b = take_varint_bytes(data, pos, 2)?;
        let val = (((first & 0x1F) as u64) << 16) | ((b[0] as u64) << 8) | b[1] as u64;
        return Some(MumbleVarintStep::Value(val));
    }
    if (first & 0xF0) == 0xE0 {
        let b = take_varint_bytes(data, pos, 3)?;
        let val = (((first & 0x0F) as u64) << 24)
            | ((b[0] as u64) << 16)
            | ((b[1] as u64) << 8)
            | b[2] as u64;
        return Some(MumbleVarintStep::Value(val));
    }
    match first & 0xFC {
        0xF0 => {
            let b = take_varint_bytes(data, pos, 4)?;
            Some(MumbleVarintStep::Value(
                u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as u64,
            ))
        }
        0xF4 => {
            let b = take_varint_bytes(data, pos, 8)?;
            Some(MumbleVarintStep::Value(u64::from_be_bytes([
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            ])))
        }
        0xF8 => Some(MumbleVarintStep::Negate),
        // 0xFC..=0xFF: 2-bit negative integer
        _ => Some(MumbleVarintStep::Value(!((first & 0x03) as u64))),
    }
}

/// Decode a Mumble big-endian prefix-coded varint (iterative, zero recursion).
pub fn mumble_varint_decode(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut negate = false;
    let raw = loop {
        let first = *data.get(*pos)?;
        *pos += 1;
        match decode_mumble_varint_step(first, data, pos)? {
            MumbleVarintStep::Value(v) => break v,
            MumbleVarintStep::Negate => negate = !negate,
        }
    };
    Some(if negate { (!raw).wrapping_add(1) } else { raw })
}

/// Decoded inbound Mumble `UDPTunnel` Opus voice packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MumbleAudioPacket {
    /// Sender's Mumble session ID.
    pub session: u32,
    /// Monotonic voice sequence number.
    pub sequence: u64,
    /// `true` if this packet signals the end of a talk spurt.
    pub is_terminator: bool,
    /// Raw Opus encoded frame bytes (empty on pure terminator packets).
    pub opus_payload: Vec<u8>,
}

/// Encode an outbound Mumble `UDPTunnel` Opus packet into a reusable buffer `out`.
fn encode_mumble_opus_packet_into(
    out: &mut Vec<u8>,
    sequence: u64,
    opus_payload: &[u8],
    is_terminator: bool,
) {
    out.clear();
    // Type 4 = Opus (bits 7..5), Target 0 = normal channel speech (bits 4..0)
    out.push(4u8 << 5);
    mumble_varint_encode(out, sequence);
    let len_hdr = ((opus_payload.len() as u64) & 0x1FFF) | if is_terminator { 0x2000 } else { 0 };
    mumble_varint_encode(out, len_hdr);
    out.extend_from_slice(opus_payload);
}

/// Build an outbound Mumble UDPTunnel Opus voice packet (client -> server).
pub fn encode_mumble_opus_packet(
    sequence: u64,
    opus_payload: &[u8],
    is_terminator: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + opus_payload.len());
    encode_mumble_opus_packet_into(&mut out, sequence, opus_payload, is_terminator);
    out
}

/// Parse an inbound Mumble `UDPTunnel` Opus voice packet, borrowing its Opus payload slice.
fn decode_mumble_opus_packet_ref(data: &[u8]) -> Option<(u32, u64, bool, &[u8])> {
    if data.len() < 2 {
        return None;
    }
    let header = data[0];
    let codec_type = (header >> 5) & 0x07;
    if codec_type != 4 {
        return None;
    }
    let mut pos = 1usize;
    let session = mumble_varint_decode(data, &mut pos)? as u32;
    let sequence = mumble_varint_decode(data, &mut pos)?;
    let size_hdr = mumble_varint_decode(data, &mut pos)?;
    let payload_len = (size_hdr & 0x1FFF) as usize;
    let is_terminator = (size_hdr & 0x2000) != 0;
    if payload_len > data.len().saturating_sub(pos) {
        return None;
    }
    Some((
        session,
        sequence,
        is_terminator,
        &data[pos..pos + payload_len],
    ))
}

/// Parse an inbound Mumble UDPTunnel Opus voice packet (server -> client).
/// Returns `None` for non-Opus codecs (e.g. legacy Speex/CELT or UDP ping) or malformed packets.
pub fn decode_mumble_opus_packet(data: &[u8]) -> Option<MumbleAudioPacket> {
    let (session, sequence, is_terminator, slice) = decode_mumble_opus_packet_ref(data)?;
    Some(MumbleAudioPacket {
        session,
        sequence,
        is_terminator,
        opus_payload: slice.to_vec(),
    })
}

/// Split an alliance channel path (e.g. `"Fleet 1 / Alpha"` or `"Fleet 1 > Alpha"`) into segments.
pub fn split_channel_path(path: &str) -> Vec<String> {
    path.split(['/', '>', '›', '»'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Resolve a channel path against the channel map (tree match first, then leaf name fallback).
pub fn resolve_channel_path(channels: &BTreeMap<u32, MumbleChannel>, path: &str) -> Option<u32> {
    let segs = split_channel_path(path);
    if segs.is_empty() {
        return None;
    }
    // Walk from Root (id 0)
    let mut current = 0u32;
    let mut matched_tree = true;
    for seg in &segs {
        if let Some(child) = channels
            .values()
            .find(|c| c.parent_id == Some(current) && c.name.eq_ignore_ascii_case(seg))
        {
            current = child.id;
        } else {
            matched_tree = false;
            break;
        }
    }
    if matched_tree {
        return Some(current);
    }
    // Fallback: match leaf name anywhere in tree
    let leaf = segs.last()?;
    channels
        .values()
        .find(|c| c.name.eq_ignore_ascii_case(leaf))
        .map(|c| c.id)
}

// ============================================================================
// Pure-Rust Linear Resampler & Multi-Speaker Playback Mixer
// ============================================================================

/// Clamp non-finite floating-point audio samples (`NaN` / `±Inf`) to `0.0`.
#[inline]
fn sanitize_sample(s: f32) -> f32 {
    if s.is_finite() { s } else { 0.0 }
}

/// Stateful linear resampler for mono `f32` audio streams.
pub struct LinearResampler {
    in_rate: f64,
    out_rate: f64,
    phase: f64,
    last_sample: f32,
}

impl LinearResampler {
    /// Construct a new resampler converting from `in_rate` Hz to `out_rate` Hz.
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self {
            in_rate: in_rate.max(1) as f64,
            out_rate: out_rate.max(1) as f64,
            phase: 0.0,
            last_sample: 0.0,
        }
    }

    /// Fetch a sanitized sample at signed index `idx`, falling back to `last_sample`
    /// for negative indices and the final input sample past the end.
    #[inline]
    fn sample_at(&self, input: &[f32], idx: isize) -> f32 {
        let raw = if idx < 0 {
            self.last_sample
        } else if (idx as usize) >= input.len() {
            input[input.len() - 1]
        } else {
            input[idx as usize]
        };
        sanitize_sample(raw)
    }

    /// Resample `input` and append the resulting mono samples to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        self.last_sample = sanitize_sample(self.last_sample);
        if !self.phase.is_finite() {
            self.phase = 0.0;
        }
        if (self.in_rate - self.out_rate).abs() < 0.5 {
            out.reserve(input.len());
            out.extend(input.iter().map(|&s| sanitize_sample(s)));
            self.last_sample = sanitize_sample(*input.last().unwrap_or(&0.0));
            return;
        }
        let step = self.in_rate / self.out_rate;
        if !step.is_finite() || step <= 0.0 {
            return;
        }
        let len = input.len() as f64;
        while self.phase < len {
            let idx = self.phase.floor() as isize;
            let frac = (self.phase - idx as f64) as f32;
            let s0 = self.sample_at(input, idx);
            let s1 = self.sample_at(input, idx + 1);
            out.push(s0 + (s1 - s0) * frac);
            self.phase += step;
        }
        self.phase -= len;
        self.last_sample = sanitize_sample(*input.last().unwrap_or(&0.0));
    }
}

/// Lock-free single-producer single-consumer (SPSC) audio ring buffer for the
/// real-time `cpal` output callback. Zero mutexes and zero heap allocations on
/// the audio thread.
pub struct SpscAudioRing {
    buf: Box<[AtomicU32]>,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
    clear_requested: AtomicBool,
}

impl SpscAudioRing {
    /// Allocate a new lock-free ring buffer rounded up to the next power of two (minimum 64).
    pub fn new(capacity_pow2: usize) -> Self {
        let cap = capacity_pow2.next_power_of_two().max(64);
        let buf: Vec<AtomicU32> = (0..cap).map(|_| AtomicU32::new(0.0f32.to_bits())).collect();
        Self {
            buf: buf.into_boxed_slice(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            clear_requested: AtomicBool::new(false),
        }
    }

    /// Total capacity of the ring buffer in samples.
    pub fn capacity(&self) -> usize {
        self.mask + 1
    }

    /// Number of samples currently buffered (approximate, safe to call from producer).
    pub fn len(&self) -> usize {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail)
    }

    /// Returns `true` if no samples are currently buffered.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Request that the consumer discard any buffered samples on its next pop.
    pub fn request_clear(&self) {
        self.clear_requested.store(true, Ordering::Release);
    }

    /// Producer-only: push a slice of samples; returns number of samples written.
    pub fn push_slice(&self, samples: &[f32]) -> usize {
        let cap = self.capacity();
        let mut head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        let free = cap.saturating_sub(head.wrapping_sub(tail));
        let to_write = samples.len().min(free);
        for &s in &samples[..to_write] {
            self.buf[head & self.mask].store(s.to_bits(), Ordering::Relaxed);
            head = head.wrapping_add(1);
        }
        if to_write > 0 {
            self.head.store(head, Ordering::Release);
        }
        to_write
    }

    /// Consumer-only (real-time audio thread): pop one sample, or `None` if empty.
    #[inline]
    pub fn pop(&self) -> Option<f32> {
        let mut tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if self.clear_requested.swap(false, Ordering::AcqRel) {
            self.tail.store(head, Ordering::Release);
            return None;
        }
        if tail == head {
            return None;
        }
        let val = f32::from_bits(self.buf[tail & self.mask].load(Ordering::Relaxed));
        tail = tail.wrapping_add(1);
        self.tail.store(tail, Ordering::Release);
        Some(val)
    }
}

/// Per-speaker jitter queue and last-activity timestamp.
struct SpeakerQueue {
    samples: VecDeque<f32>,
    last_active: Instant,
}

/// Multi-speaker 48 kHz mono PCM mixer used on the Mumble network thread to feed
/// the lock-free playback ring buffer.
pub struct PlaybackMixer {
    speakers: FxHashMap<u32, SpeakerQueue>,
    resampler: LinearResampler,
    resampled_buf: VecDeque<f32>,
    resample_scratch: Vec<f32>,
}

impl PlaybackMixer {
    /// Create a new mixer resampling 48 kHz voice streams to `output_rate` Hz.
    pub fn new(output_rate: u32) -> Self {
        Self {
            speakers: FxHashMap::default(),
            resampler: LinearResampler::new(OPUS_SAMPLE_RATE as u32, output_rate),
            resampled_buf: VecDeque::with_capacity(4096),
            resample_scratch: Vec::with_capacity(1024),
        }
    }

    /// Update the mixer's target output sample rate and flush resampled leftovers.
    pub fn set_output_rate(&mut self, output_rate: u32) {
        self.resampler = LinearResampler::new(OPUS_SAMPLE_RATE as u32, output_rate);
        self.resampled_buf.clear();
    }

    /// Return `true` if any speaker queue or the resampled output buffer has audio pending.
    pub fn has_pending_audio(&self) -> bool {
        !self.resampled_buf.is_empty() || self.speakers.values().any(|q| !q.samples.is_empty())
    }

    /// Return the number of tracked remote speakers.
    pub fn speaker_count(&self) -> usize {
        self.speakers.len()
    }

    /// Remove speaker queues that have been inactive for at least `max_age`.
    pub fn evict_idle_speakers(&mut self, max_age: Duration) -> usize {
        let now = Instant::now();
        let before = self.speakers.len();
        self.speakers
            .retain(|_, q| now.duration_since(q.last_active) < max_age);
        before.saturating_sub(self.speakers.len())
    }

    /// Append decoded 48 kHz mono PCM samples for `session`, enforcing speaker count and jitter caps.
    pub fn push_speaker_pcm(&mut self, session: u32, samples: &[f32]) {
        let now = Instant::now();
        if !self.speakers.contains_key(&session) && self.speakers.len() >= MAX_CONCURRENT_SPEAKERS {
            self.evict_idle_speakers(SPEAKER_IDLE_EVICT);
            if self.speakers.len() >= MAX_CONCURRENT_SPEAKERS
                && let Some((&oldest_sess, _)) =
                    self.speakers.iter().min_by_key(|(_, q)| q.last_active)
            {
                self.speakers.remove(&oldest_sess);
            }
        }
        let q = self
            .speakers
            .entry(session)
            .or_insert_with(|| SpeakerQueue {
                samples: VecDeque::with_capacity(2048),
                last_active: now,
            });
        q.last_active = now;
        for &s in samples {
            q.samples.push_back(sanitize_sample(s));
        }
        while q.samples.len() > MAX_SPEAKER_QUEUE_SAMPLES {
            q.samples.pop_front();
        }
    }

    /// Return the number of buffered 48 kHz samples for `session`.
    pub fn speaker_queue_len(&self, session: u32) -> usize {
        self.speakers
            .get(&session)
            .map(|q| q.samples.len())
            .unwrap_or(0)
    }

    /// Drop the jitter queue for `session`.
    pub fn remove_speaker(&mut self, session: u32) {
        self.speakers.remove(&session);
    }

    /// Clear all speaker queues and resampled output buffers.
    pub fn clear(&mut self) {
        self.speakers.clear();
        self.resampled_buf.clear();
    }

    /// Mix up to 480 samples (10 ms at 48 kHz) across all active speakers and resample
    /// into `resampled_buf`. Returns `false` if no speakers had pending audio.
    fn mix_next_48k_chunk(&mut self) -> bool {
        if !self.speakers.values().any(|q| !q.samples.is_empty()) {
            return false;
        }
        let mut mixed_48k = [0.0f32; 480];
        let mut max_len = 0usize;
        for q in self.speakers.values_mut() {
            let n = q.samples.len().min(480);
            max_len = max_len.max(n);
            for slot in mixed_48k.iter_mut().take(n) {
                if let Some(s) = q.samples.pop_front() {
                    *slot += s;
                }
            }
        }
        for s in mixed_48k.iter_mut().take(max_len) {
            *s = sanitize_sample(*s).clamp(-1.0, 1.0);
        }
        self.resample_scratch.clear();
        self.resampler
            .process(&mixed_48k[..max_len], &mut self.resample_scratch);
        self.resampled_buf
            .extend(self.resample_scratch.iter().copied());
        true
    }

    /// Pull `count` mono samples at the output device's native sample rate,
    /// returning the peak amplitude of the pulled block.
    pub fn pull_mixed(&mut self, count: usize, gain: f32, out: &mut Vec<f32>) -> f32 {
        out.clear();
        out.reserve(count);
        let safe_gain = if gain.is_finite() { gain.max(0.0) } else { 1.0 };

        while self.resampled_buf.len() < count && self.mix_next_48k_chunk() {}

        let mut peak = 0.0f32;
        for _ in 0..count {
            let raw = self.resampled_buf.pop_front().unwrap_or(0.0);
            let clamped = sanitize_sample(sanitize_sample(raw) * safe_gain).clamp(-1.0, 1.0);
            peak = peak.max(clamped.abs());
            out.push(clamped);
        }
        sanitize_sample(peak)
    }
}

const TX_MODE_PTT: u8 = 0;
const TX_MODE_VAD: u8 = 1;
const TX_MODE_OPEN_MIC: u8 = 2;

/// Convert a [`VoipTxMode`] enum into its atomic `u8` wire representation.
fn tx_mode_to_u8(mode: VoipTxMode) -> u8 {
    match mode {
        VoipTxMode::Ptt => TX_MODE_PTT,
        VoipTxMode::Vad => TX_MODE_VAD,
        VoipTxMode::OpenMic => TX_MODE_OPEN_MIC,
    }
}

/// Lock-free atomic audio control and metering state shared between UI, network, and audio threads.
struct AudioControls {
    ptt_active: AtomicBool,
    tx_mode: AtomicU8,
    vad_threshold_bits: AtomicU32,
    vad_active: AtomicBool,
    self_mute: AtomicBool,
    self_deaf: AtomicBool,
    input_gain_pct: AtomicU32,
    output_gain_pct: AtomicU32,
    output_sample_rate: AtomicU32,
    mic_peak_bits: AtomicU32,
    spk_peak_bits: AtomicU32,
}

impl AudioControls {
    /// Construct default audio controls (80% gain, PTT mode, 48 kHz output rate).
    fn new() -> Self {
        Self {
            ptt_active: AtomicBool::new(false),
            tx_mode: AtomicU8::new(TX_MODE_PTT),
            vad_threshold_bits: AtomicU32::new(0.03f32.to_bits()),
            vad_active: AtomicBool::new(false),
            self_mute: AtomicBool::new(false),
            self_deaf: AtomicBool::new(false),
            input_gain_pct: AtomicU32::new(80),
            output_gain_pct: AtomicU32::new(80),
            output_sample_rate: AtomicU32::new(OPUS_SAMPLE_RATE as u32),
            mic_peak_bits: AtomicU32::new(0),
            spk_peak_bits: AtomicU32::new(0),
        }
    }
}

// ============================================================================
// Audio Device Enumeration & Full-Duplex cpal Streams
// ============================================================================

/// Enumerate available OS audio `(input_names, output_names)` via `cpal`.
pub fn list_audio_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|devs| devs.filter_map(|d| d.name().ok()).collect::<Vec<String>>())
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|devs| devs.filter_map(|d| d.name().ok()).collect::<Vec<String>>())
        .unwrap_or_default();
    (inputs, outputs)
}

/// Negotiated `cpal` stream parameters extracted from a device's default configuration.
struct StreamSpec {
    channels: usize,
    sample_rate: u32,
    sample_format: cpal::SampleFormat,
    stream_cfg: cpal::StreamConfig,
}

/// Select the named audio input device or fall back to the host default.
fn select_input_device(selected_input: &str) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    host.input_devices()
        .ok()
        .and_then(|mut devs| devs.find(|d| d.name().ok().as_deref() == Some(selected_input)))
        .or_else(|| host.default_input_device())
        .ok_or_else(|| "No audio input device available".to_string())
}

/// Query and unpack the default input configuration for `device`.
fn negotiate_input_config(device: &cpal::Device) -> Result<StreamSpec, String> {
    let config = device
        .default_input_config()
        .map_err(|e| format!("Input config error: {}", e))?;
    Ok(StreamSpec {
        channels: config.channels() as usize,
        sample_rate: config.sample_rate().0,
        sample_format: config.sample_format(),
        stream_cfg: config.into(),
    })
}

/// Select the named audio output device or fall back to the host default.
fn select_output_device(selected_output: &str) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    host.output_devices()
        .ok()
        .and_then(|mut devs| devs.find(|d| d.name().ok().as_deref() == Some(selected_output)))
        .or_else(|| host.default_output_device())
        .ok_or_else(|| "No audio output device available".to_string())
}

/// Query and unpack the default output configuration for `device`.
fn negotiate_output_config(device: &cpal::Device) -> Result<StreamSpec, String> {
    let config = device
        .default_output_config()
        .map_err(|e| format!("Output config error: {}", e))?;
    Ok(StreamSpec {
        channels: config.channels() as usize,
        sample_rate: config.sample_rate().0,
        sample_format: config.sample_format(),
        stream_cfg: config.into(),
    })
}

/// Real-time microphone capture processor owning pre-allocated scratch buffers so
/// the `cpal` input callback performs zero heap allocations during audio capture.
struct CaptureProcessor {
    resampler: LinearResampler,
    frame_accum: Vec<f32>,
    resampled_scratch: Vec<f32>,
    was_transmitting: bool,
    vad_last_voice: Option<Instant>,
    controls: Arc<AudioControls>,
    audio_tx: Option<Sender<OutboundAudioMsg>>,
}

impl CaptureProcessor {
    /// Initialize a capture processor with pre-allocated scratch capacity for `in_rate`.
    fn new(
        in_rate: u32,
        capture_chunk_frames: usize,
        controls: Arc<AudioControls>,
        audio_tx: Option<Sender<OutboundAudioMsg>>,
    ) -> Self {
        let eff_in_rate = in_rate.max(1_000);
        let resampled_cap = ((capture_chunk_frames as u64 * OPUS_SAMPLE_RATE as u64)
            / (eff_in_rate as u64)
            + 64) as usize;
        Self {
            resampler: LinearResampler::new(eff_in_rate, OPUS_SAMPLE_RATE as u32),
            frame_accum: Vec::with_capacity(OPUS_FRAME_SAMPLES * 4 + resampled_cap),
            resampled_scratch: Vec::with_capacity(resampled_cap),
            was_transmitting: false,
            vad_last_voice: None,
            controls,
            audio_tx,
        }
    }

    /// Zero meters and emit a speech terminator if transitioning out of transmission.
    fn handle_muted_or_idle(&mut self) {
        self.controls
            .mic_peak_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        self.controls.vad_active.store(false, Ordering::Relaxed);
        self.frame_accum.clear();
        if self.was_transmitting {
            self.was_transmitting = false;
            if let Some(ref tx) = self.audio_tx {
                let _ = tx.try_send(OutboundAudioMsg::Terminator);
            }
        }
    }

    /// Apply input gain in-place on `resampled_scratch`, returning `(peak, rms)`.
    fn apply_gain_and_meter(&mut self, gain: f32) -> (f32, f32) {
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f32;
        for s in &mut self.resampled_scratch {
            let clamped = sanitize_sample(sanitize_sample(*s) * gain).clamp(-1.0, 1.0);
            *s = clamped;
            peak = peak.max(clamped.abs());
            sum_sq += clamped * clamped;
        }
        let rms = if self.resampled_scratch.is_empty() {
            0.0
        } else {
            sanitize_sample((sum_sq / self.resampled_scratch.len() as f32).sqrt())
        };
        (sanitize_sample(peak), rms)
    }

    /// Determine whether outbound voice transmission should be open for the current chunk.
    fn evaluate_tx_gate(&mut self, tx_mode: u8, ptt_held: bool, rms: f32) -> bool {
        match tx_mode {
            TX_MODE_OPEN_MIC => true,
            TX_MODE_VAD => {
                let raw_thresh =
                    f32::from_bits(self.controls.vad_threshold_bits.load(Ordering::Relaxed));
                let thresh = if raw_thresh.is_finite() {
                    raw_thresh.clamp(0.005, 0.5)
                } else {
                    0.03
                };
                if rms >= thresh {
                    self.vad_last_voice = Some(Instant::now());
                    true
                } else {
                    self.vad_last_voice
                        .map(|t| t.elapsed() <= Duration::from_millis(VAD_HANGOVER_MS))
                        .unwrap_or(false)
                }
            }
            _ => ptt_held,
        }
    }

    /// Accumulate 20 ms Opus frames when transmitting, or send a terminator when closing.
    fn dispatch_outbound_frames(&mut self, gate_open: bool) {
        let Some(ref tx) = self.audio_tx else {
            return;
        };
        if gate_open {
            self.was_transmitting = true;
            // Only extend within pre-allocated capacity to avoid RT heap allocation
            let avail = self
                .frame_accum
                .capacity()
                .saturating_sub(self.frame_accum.len());
            let take = self.resampled_scratch.len().min(avail);
            self.frame_accum
                .extend_from_slice(&self.resampled_scratch[..take]);
            while self.frame_accum.len() >= OPUS_FRAME_SAMPLES {
                let mut frame = [0.0f32; OPUS_FRAME_SAMPLES];
                frame.copy_from_slice(&self.frame_accum[..OPUS_FRAME_SAMPLES]);
                let rem = self.frame_accum.len() - OPUS_FRAME_SAMPLES;
                self.frame_accum.copy_within(OPUS_FRAME_SAMPLES.., 0);
                self.frame_accum.truncate(rem);
                let _ = tx.try_send(OutboundAudioMsg::Frame(frame));
            }
        } else {
            self.frame_accum.clear();
            if self.was_transmitting {
                self.was_transmitting = false;
                let _ = tx.try_send(OutboundAudioMsg::Terminator);
            }
        }
    }

    /// Process a downmixed mono input slice through resampling, metering, gating, and framing.
    fn process_mono(&mut self, mono: &[f32]) {
        let self_mute = self.controls.self_mute.load(Ordering::Relaxed);
        let self_deaf = self.controls.self_deaf.load(Ordering::Relaxed);
        let tx_mode = self.controls.tx_mode.load(Ordering::Relaxed);
        let ptt_held = self.controls.ptt_active.load(Ordering::Relaxed);

        // Skip resampling and metering when muted/deafened or PTT is inactive.
        if self_mute || self_deaf || (tx_mode == TX_MODE_PTT && !ptt_held) {
            self.handle_muted_or_idle();
            return;
        }

        let gain = (self
            .controls
            .input_gain_pct
            .load(Ordering::Relaxed)
            .min(100) as f32)
            / 100.0;
        self.resampled_scratch.clear();
        self.resampler.process(mono, &mut self.resampled_scratch);

        let (peak, rms) = self.apply_gain_and_meter(gain);
        self.controls
            .mic_peak_bits
            .store(peak.to_bits(), Ordering::Relaxed);

        let gate_open = self.evaluate_tx_gate(tx_mode, ptt_held, rms);
        self.controls.vad_active.store(gate_open, Ordering::Relaxed);
        self.dispatch_outbound_frames(gate_open);
    }
}

/// Downmix interleaved multi-channel input samples into `mono_scratch` in bounded chunks
/// and feed each chunk to `processor`.
fn downmix_and_process<T: Copy>(
    data: &[T],
    ch: usize,
    chunk_frames: usize,
    mono_scratch: &mut Vec<f32>,
    to_f32: impl Fn(T) -> f32,
    processor: &mut CaptureProcessor,
) {
    let ch = ch.max(1);
    for sub in data.chunks(chunk_frames * ch) {
        mono_scratch.clear();
        for frame in sub.chunks(ch) {
            let sum: f32 = frame.iter().map(|&s| to_f32(s)).sum();
            mono_scratch.push(sum / ch as f32);
        }
        processor.process_mono(mono_scratch);
    }
}

/// Build the `cpal` input stream matching `spec.sample_format` (`F32`, `I16`, or `U16`).
fn build_capture_stream_for_format(
    device: &cpal::Device,
    spec: &StreamSpec,
    capture_chunk_frames: usize,
    mut processor: CaptureProcessor,
    ev_tx: Option<Sender<VoipEvent>>,
) -> Result<cpal::Stream, String> {
    let channels = spec.channels;
    let mut mono_scratch: Vec<f32> = Vec::with_capacity(capture_chunk_frames);
    let err_cb = move |err: cpal::StreamError| {
        if let Some(ref tx) = ev_tx {
            let _ = tx.try_send(VoipEvent::AudioError(format!("Mic stream error: {}", err)));
        }
    };

    let stream = match spec.sample_format {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &spec.stream_cfg,
            move |data: &[f32], _| {
                downmix_and_process(
                    data,
                    channels,
                    capture_chunk_frames,
                    &mut mono_scratch,
                    |s| s,
                    &mut processor,
                );
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &spec.stream_cfg,
            move |data: &[i16], _| {
                downmix_and_process(
                    data,
                    channels,
                    capture_chunk_frames,
                    &mut mono_scratch,
                    |s| s as f32 / 32768.0,
                    &mut processor,
                );
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &spec.stream_cfg,
            move |data: &[u16], _| {
                downmix_and_process(
                    data,
                    channels,
                    capture_chunk_frames,
                    &mut mono_scratch,
                    |s| (s as f32 / 32768.0) - 1.0,
                    &mut processor,
                );
            },
            err_cb,
            None,
        ),
        other => return Err(format!("Unsupported input sample format: {:?}", other)),
    };

    stream.map_err(|e| format!("Mic stream open failed: {}", e))
}

/// Open and start a `cpal` microphone capture stream feeding 48 kHz mono frames to `audio_tx`.
fn spawn_capture_stream(
    selected_input: &str,
    controls: Arc<AudioControls>,
    audio_tx: Option<Sender<OutboundAudioMsg>>,
    ev_tx: Option<Sender<VoipEvent>>,
) -> Result<cpal::Stream, String> {
    let device = select_input_device(selected_input)?;
    let spec = negotiate_input_config(&device)?;
    let capture_chunk_frames: usize = if spec.sample_rate < 8_000 { 512 } else { 2048 };
    let processor =
        CaptureProcessor::new(spec.sample_rate, capture_chunk_frames, controls, audio_tx);
    let stream =
        build_capture_stream_for_format(&device, &spec, capture_chunk_frames, processor, ev_tx)?;
    stream
        .play()
        .map_err(|e| format!("Mic stream start failed: {}", e))?;
    Ok(stream)
}

/// Fill an interleaved `cpal` output callback buffer from `playback_ring`, applying
/// deafened silence-draining, output gain, peak metering, and sample conversion.
fn fill_playback_buffer<T: Copy>(
    data: &mut [T],
    channels: usize,
    controls: &AudioControls,
    playback_ring: &SpscAudioRing,
    silence: T,
    convert: impl Fn(f32) -> T,
) {
    let ch = channels.max(1);
    let frames = data.len() / ch;
    if controls.self_deaf.load(Ordering::Relaxed) {
        data.fill(silence);
        // Drain buffered audio so stale voice doesn't play when undeafening
        for _ in 0..frames {
            let _ = playback_ring.pop();
        }
        controls
            .spk_peak_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        return;
    }

    let gain = (controls.output_gain_pct.load(Ordering::Relaxed).min(100) as f32) / 100.0;
    let mut peak = 0.0f32;
    for frame in data.chunks_exact_mut(ch) {
        let raw = playback_ring.pop().unwrap_or(0.0);
        let s = if raw.is_finite() {
            (raw * gain).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        peak = peak.max(s.abs());
        frame.fill(convert(s));
    }
    controls
        .spk_peak_bits
        .store(peak.to_bits(), Ordering::Relaxed);
}

/// Build the `cpal` output stream matching `spec.sample_format` (`F32`, `I16`, or `U16`).
fn build_playback_stream_for_format(
    device: &cpal::Device,
    spec: &StreamSpec,
    controls: Arc<AudioControls>,
    playback_ring: Arc<SpscAudioRing>,
    ev_tx: Option<Sender<VoipEvent>>,
) -> Result<cpal::Stream, String> {
    let channels = spec.channels;
    let err_cb = move |err: cpal::StreamError| {
        if let Some(ref tx) = ev_tx {
            let _ = tx.try_send(VoipEvent::AudioError(format!(
                "Speaker stream error: {}",
                err
            )));
        }
    };

    let stream = match spec.sample_format {
        cpal::SampleFormat::F32 => device.build_output_stream(
            &spec.stream_cfg,
            move |data: &mut [f32], _| {
                fill_playback_buffer(data, channels, &controls, &playback_ring, 0.0f32, |s| s);
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            &spec.stream_cfg,
            move |data: &mut [i16], _| {
                fill_playback_buffer(data, channels, &controls, &playback_ring, 0i16, |s| {
                    (s * 32767.0).clamp(-32768.0, 32767.0) as i16
                });
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_output_stream(
            &spec.stream_cfg,
            move |data: &mut [u16], _| {
                fill_playback_buffer(data, channels, &controls, &playback_ring, 32768u16, |s| {
                    ((s + 1.0) * 32767.5).clamp(0.0, 65535.0) as u16
                });
            },
            err_cb,
            None,
        ),
        other => return Err(format!("Unsupported output sample format: {:?}", other)),
    };

    stream.map_err(|e| format!("Speaker stream open failed: {}", e))
}

/// Open and start a `cpal` speaker playback stream reading mono samples from `playback_ring`.
fn spawn_playback_stream(
    selected_output: &str,
    controls: Arc<AudioControls>,
    playback_ring: Arc<SpscAudioRing>,
    ev_tx: Option<Sender<VoipEvent>>,
) -> Result<cpal::Stream, String> {
    let device = select_output_device(selected_output)?;
    let spec = negotiate_output_config(&device)?;
    controls
        .output_sample_rate
        .store(spec.sample_rate, Ordering::Release);
    playback_ring.request_clear();
    let stream = build_playback_stream_for_format(&device, &spec, controls, playback_ring, ev_tx)?;
    stream
        .play()
        .map_err(|e| format!("Speaker stream start failed: {}", e))?;
    Ok(stream)
}

// ============================================================================
// VoipService
// ============================================================================

/// UI-facing Mumble VOIP client state and controller managing audio streams,
/// channel/user rosters, level meters, and the background TLS session thread.
pub struct VoipService {
    /// Current connection lifecycle state.
    pub state: VoipConnectionState,
    /// Map of server channel IDs to channel metadata.
    pub channels: BTreeMap<u32, MumbleChannel>,
    /// Map of connected user session IDs to user state.
    pub users: BTreeMap<u32, MumbleUser>,
    /// Server-assigned session ID for the local client, once synced.
    pub self_session: Option<u32>,
    /// Currently joined channel ID.
    pub current_channel_id: u32,
    /// Local self-mute flag.
    pub self_mute: bool,
    /// Local self-deafen flag.
    pub self_deaf: bool,
    /// Push-to-talk key state.
    pub ptt_active: bool,
    /// Active microphone transmission gating mode (`Ptt`, `Vad`, `OpenMic`).
    pub tx_mode: VoipTxMode,
    /// RMS threshold for voice activity detection (`0.005..=0.5`).
    pub vad_threshold: f32,
    /// Whether outbound microphone audio is currently being transmitted.
    pub is_transmitting: bool,
    /// Most recent audio device or codec error message, if any.
    pub last_audio_error: Option<String>,
    /// Discovered OS audio input device names.
    pub input_devices: Vec<String>,
    /// Discovered OS audio output device names.
    pub output_devices: Vec<String>,
    /// Selected input device name (or `"System Default"`).
    pub selected_input: String,
    /// Selected output device name (or `"System Default"`).
    pub selected_output: String,
    /// Microphone input gain percentage (`0..=100`).
    pub input_volume_pct: u32,
    /// Speaker output gain percentage (`0..=100`).
    pub output_volume_pct: u32,
    /// Smoothed outbound microphone peak level (`0.0..=1.0`).
    pub mic_level: f32,
    /// Smoothed inbound speaker peak level (`0.0..=1.0`).
    pub inbound_level: f32,
    /// Recent channel text messages (newest first, capped at 300).
    pub text_messages: VecDeque<MumbleTextMsg>,
    /// Diagnostic VOIP log lines (newest first, capped at 150).
    pub logs: VecDeque<String>,
    cmd_tx: Option<Sender<VoipCommand>>,
    ev_tx: Option<Sender<VoipEvent>>,
    ev_rx: Option<Receiver<VoipEvent>>,
    audio_tx: Option<Sender<OutboundAudioMsg>>,
    controls: Arc<AudioControls>,
    playback_ring: Option<Arc<SpscAudioRing>>,
    _mic_stream: Option<cpal::Stream>,
    _spk_stream: Option<cpal::Stream>,
    own_username: String,
    devices_loaded: bool,
    device_scan_in_flight: bool,
    device_scan_rx: Option<Receiver<(Vec<String>, Vec<String>)>>,
    revision: u64,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for VoipService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for VoipService {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Connection parameters for initiating a Mumble VOIP session.
pub struct VoipConnectParams {
    /// Mumble server hostname or IP address.
    pub host: String,
    /// Mumble server TCP port (typically `64738`).
    pub port: u16,
    /// Username to authenticate with.
    pub username: String,
    /// Optional server or registered-user password.
    pub password: String,
    /// Optional ACL access tokens submitted during authentication.
    pub tokens: Vec<String>,
    /// Optional channel path to auto-join after `ServerSync`.
    pub auto_channel: String,
    /// Explicit per-session opt-in to accept self-signed TLS certificates.
    pub allow_self_signed: bool,
}

/// Bundled inter-thread channels and shared controls used by the Mumble session loop.
struct MumbleSessionChannels<'a> {
    cmd_rx: &'a Receiver<VoipCommand>,
    audio_rx: &'a Receiver<OutboundAudioMsg>,
    ev_tx: &'a Sender<VoipEvent>,
    controls: &'a Arc<AudioControls>,
    playback_ring: &'a Arc<SpscAudioRing>,
    repaint_cb: Option<&'a Arc<dyn Fn() + Send + Sync>>,
}

/// Incremental user-state patch fields bundled to keep `handle_user_patched` concise.
struct UserPatch {
    session: u32,
    name: Option<String>,
    channel_id: Option<u32>,
    self_mute: Option<bool>,
    self_deaf: Option<bool>,
    mute: Option<bool>,
    deaf: Option<bool>,
}

/// Owned channels and credentials moved into the background Mumble session thread.
struct SessionThreadLaunch {
    params: VoipConnectParams,
    password: Zeroizing<String>,
    tokens: Vec<Zeroizing<String>>,
    cmd_rx: Receiver<VoipCommand>,
    audio_rx: Receiver<OutboundAudioMsg>,
    ev_tx: Sender<VoipEvent>,
    controls: Arc<AudioControls>,
    playback_ring: Arc<SpscAudioRing>,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Send a [`VoipEvent`] to the UI thread and trigger a repaint if registered.
fn emit_voip_event(
    ev_tx: &Sender<VoipEvent>,
    repaint_cb: Option<&Arc<dyn Fn() + Send + Sync>>,
    ev: VoipEvent,
    critical: bool,
) {
    let sent = if critical {
        ev_tx.send_timeout(ev, Duration::from_millis(25)).is_ok()
    } else {
        ev_tx.try_send(ev).is_ok()
    };
    if sent && let Some(cb) = repaint_cb {
        cb();
    }
}

/// Spawn the background Mumble network session thread and emit terminal state events on exit.
fn spawn_mumble_session_thread(mut launch: SessionThreadLaunch) {
    thread::spawn(move || {
        let channels = MumbleSessionChannels {
            cmd_rx: &launch.cmd_rx,
            audio_rx: &launch.audio_rx,
            ev_tx: &launch.ev_tx,
            controls: &launch.controls,
            playback_ring: &launch.playback_ring,
            repaint_cb: launch.repaint_cb.as_ref(),
        };
        let res = run_mumble_session(
            &launch.params,
            &mut launch.password,
            &mut launch.tokens,
            &channels,
        );
        // Ensure credentials are wiped even if auth failed early.
        launch.password.zeroize();
        for tok in &mut launch.tokens {
            tok.zeroize();
        }
        launch.tokens.clear();
        launch.playback_ring.request_clear();

        match res {
            Ok(()) => {
                emit_voip_event(
                    &launch.ev_tx,
                    launch.repaint_cb.as_ref(),
                    VoipEvent::StateChanged(VoipConnectionState::Disconnected),
                    true,
                );
            }
            Err(e) => {
                emit_voip_event(
                    &launch.ev_tx,
                    launch.repaint_cb.as_ref(),
                    VoipEvent::Log(format!("Mumble error: {}", e)),
                    false,
                );
                emit_voip_event(
                    &launch.ev_tx,
                    launch.repaint_cb.as_ref(),
                    VoipEvent::StateChanged(VoipConnectionState::Error(e)),
                    true,
                );
            }
        }
    });
}

impl VoipService {
    /// Creates a lightweight `VoipService` without probing OS audio drivers or
    /// allocating the 64 KiB playback ring buffer on cold boot.
    pub fn new() -> Self {
        Self {
            state: VoipConnectionState::Disconnected,
            channels: BTreeMap::new(),
            users: BTreeMap::new(),
            self_session: None,
            current_channel_id: 0,
            self_mute: false,
            self_deaf: false,
            ptt_active: false,
            tx_mode: VoipTxMode::Ptt,
            vad_threshold: 0.03,
            is_transmitting: false,
            last_audio_error: None,
            input_devices: Vec::new(),
            output_devices: Vec::new(),
            selected_input: "System Default".to_string(),
            selected_output: "System Default".to_string(),
            input_volume_pct: 80,
            output_volume_pct: 80,
            mic_level: 0.0,
            inbound_level: 0.0,
            text_messages: VecDeque::with_capacity(300),
            logs: VecDeque::with_capacity(150),
            cmd_tx: None,
            ev_tx: None,
            ev_rx: None,
            audio_tx: None,
            controls: Arc::new(AudioControls::new()),
            playback_ring: None,
            _mic_stream: None,
            _spk_stream: None,
            own_username: String::new(),
            devices_loaded: false,
            device_scan_in_flight: false,
            device_scan_rx: None,
            revision: 0,
            repaint_cb: None,
        }
    }

    /// Monotonically increasing revision counter incremented on UI-visible state changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Register a callback invoked when background threads enqueue UI-visible events.
    pub fn set_repaint_callback(&mut self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.repaint_cb = Some(cb);
    }

    /// Lazily enumerate OS audio devices once (avoids blocking cold boot on WASAPI/COM).
    pub fn ensure_audio_devices_loaded(&mut self) {
        if !self.devices_loaded {
            self.refresh_audio_devices();
        }
    }

    /// Apply freshly enumerated input/output device names and update default selections.
    fn apply_audio_device_list(&mut self, inputs: Vec<String>, outputs: Vec<String>) {
        if self.selected_input == "System Default"
            && let Some(first) = inputs.first()
        {
            self.selected_input = first.clone();
        }
        if self.selected_output == "System Default"
            && let Some(first) = outputs.first()
        {
            self.selected_output = first.clone();
        }
        self.input_devices = inputs;
        self.output_devices = outputs;
        self.devices_loaded = true;
        self.device_scan_in_flight = false;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Synchronously enumerate OS audio devices and update device lists.
    pub fn refresh_audio_devices(&mut self) {
        let (inputs, outputs) = list_audio_devices();
        self.apply_audio_device_list(inputs, outputs);
    }

    /// Enumerate OS audio input/output devices asynchronously on a background thread.
    pub fn request_refresh_audio_devices(&mut self) {
        if self.device_scan_in_flight {
            return;
        }
        self.device_scan_in_flight = true;
        let (tx, rx) = bounded(1);
        self.device_scan_rx = Some(rx);
        let repaint_cb = self.repaint_cb.clone();
        thread::spawn(move || {
            let devs = list_audio_devices();
            if tx.try_send(devs).is_ok()
                && let Some(cb) = repaint_cb
            {
                cb();
            }
        });
    }

    /// Set the push-to-talk key state and mirror it to the capture audio thread.
    pub fn set_ptt_active(&mut self, active: bool) {
        self.ptt_active = active;
        self.controls.ptt_active.store(active, Ordering::Relaxed);
    }

    /// Configure voice transmission mode (`Ptt`, `Vad`, `OpenMic`) and RMS VAD threshold.
    pub fn set_tx_mode(&mut self, mode: VoipTxMode, vad_threshold: f32) {
        self.tx_mode = mode;
        let safe_vad = if vad_threshold.is_finite() {
            vad_threshold.clamp(0.005, 0.5)
        } else {
            0.03
        };
        self.vad_threshold = safe_vad;
        self.controls
            .tx_mode
            .store(tx_mode_to_u8(mode), Ordering::Relaxed);
        self.controls
            .vad_threshold_bits
            .store(self.vad_threshold.to_bits(), Ordering::Relaxed);
    }

    /// Set microphone input and speaker output volume percentages (clamped to `0..=100`).
    pub fn set_volumes(&mut self, input_pct: u32, output_pct: u32) {
        self.input_volume_pct = input_pct.min(100);
        self.output_volume_pct = output_pct.min(100);
        self.controls
            .input_gain_pct
            .store(self.input_volume_pct, Ordering::Relaxed);
        self.controls
            .output_gain_pct
            .store(self.output_volume_pct, Ordering::Relaxed);
    }

    /// Push a timestamped diagnostic log entry, capping the log ring at 150 lines.
    fn push_log_entry(&mut self, line: String) {
        self.logs
            .push_front(format!("[{}] {}", Utc::now().format("%H:%M:%S"), line));
        while self.logs.len() > 150 {
            self.logs.pop_back();
        }
    }

    /// Push a channel text message onto the front of `text_messages`, capped at 300 entries.
    fn push_text_message(&mut self, msg: MumbleTextMsg) {
        self.text_messages.push_front(msg);
        while self.text_messages.len() > 300 {
            self.text_messages.pop_back();
        }
    }

    /// Mirror current mute/deaf, volume, TX mode, and VAD settings into atomic `controls`.
    fn sync_controls_from_state(&self) {
        self.controls
            .self_mute
            .store(self.self_mute, Ordering::Relaxed);
        self.controls
            .self_deaf
            .store(self.self_deaf, Ordering::Relaxed);
        self.controls
            .input_gain_pct
            .store(self.input_volume_pct, Ordering::Relaxed);
        self.controls
            .output_gain_pct
            .store(self.output_volume_pct, Ordering::Relaxed);
        self.controls
            .tx_mode
            .store(tx_mode_to_u8(self.tx_mode), Ordering::Relaxed);
        self.controls
            .vad_threshold_bits
            .store(self.vad_threshold.to_bits(), Ordering::Relaxed);
    }

    /// Stop active audio streams, reset level meters, and release the playback ring buffer.
    fn clear_audio_session_state(&mut self) {
        self._mic_stream = None;
        self._spk_stream = None;
        self.controls.ptt_active.store(false, Ordering::Relaxed);
        self.controls.vad_active.store(false, Ordering::Relaxed);
        self.ptt_active = false;
        self.is_transmitting = false;
        self.mic_level = 0.0;
        self.inbound_level = 0.0;
        if let Some(ref ring) = self.playback_ring {
            ring.request_clear();
        }
        self.playback_ring = None;
    }

    /// Drop and re-open full-duplex `cpal` capture and playback streams for the selected devices.
    pub fn restart_audio_streams(&mut self) {
        // Explicitly drop old streams BEFORE spawning new ones to guarantee SPSC safety (B12).
        self._spk_stream = None;
        self._mic_stream = None;
        self.last_audio_error = None;
        let mut errs = Vec::new();
        match spawn_capture_stream(
            &self.selected_input,
            self.controls.clone(),
            self.audio_tx.clone(),
            self.ev_tx.clone(),
        ) {
            Ok(st) => self._mic_stream = Some(st),
            Err(e) => errs.push(e),
        }
        if let Some(ref ring) = self.playback_ring {
            match spawn_playback_stream(
                &self.selected_output,
                self.controls.clone(),
                ring.clone(),
                self.ev_tx.clone(),
            ) {
                Ok(st) => self._spk_stream = Some(st),
                Err(e) => errs.push(e),
            }
        }
        if !errs.is_empty() {
            let msg = errs.join(" | ");
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::VoipAudioDeviceError,
                "VoipService::restart_audio_streams",
                &msg,
            );
            self.last_audio_error = Some(msg.clone());
            self.push_log_entry(format!("Audio warning: {}", msg));
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Connect to a Mumble server without ACL access tokens.
    pub fn connect(
        &mut self,
        host: String,
        port: u16,
        username: String,
        password: String,
        auto_channel: String,
        allow_self_signed: bool,
    ) {
        self.connect_with_tokens(VoipConnectParams {
            host,
            port,
            username,
            password,
            tokens: Vec::new(),
            auto_channel,
            allow_self_signed,
        });
    }

    /// Connect to a Mumble server with full [`VoipConnectParams`] including optional ACL tokens.
    pub fn connect_with_tokens(&mut self, mut params: VoipConnectParams) {
        self.disconnect();
        let (cmd_tx, cmd_rx) = bounded(VOIP_CHANNEL_CAP);
        let (ev_tx, ev_rx) = bounded(VOIP_CHANNEL_CAP);
        let (audio_tx, audio_rx) = bounded::<OutboundAudioMsg>(16);
        self.cmd_tx = Some(cmd_tx);
        self.ev_tx = Some(ev_tx.clone());
        self.ev_rx = Some(ev_rx);
        self.audio_tx = Some(audio_tx);
        self.own_username = params.username.clone();
        self.state = VoipConnectionState::Connecting;
        self.revision = self.revision.wrapping_add(1);
        self.sync_controls_from_state();

        // Fresh lazy-allocated 64 KiB SPSC ring buffer per session guarantees strictly
        // single-producer / single-consumer ownership.
        let playback_ring = Arc::new(SpscAudioRing::new(PLAYBACK_RING_CAPACITY));
        self.playback_ring = Some(playback_ring.clone());
        if !self.devices_loaded {
            self.request_refresh_audio_devices();
        }
        self.restart_audio_streams();

        let password = Zeroizing::new(std::mem::take(&mut params.password));
        let tokens: Vec<Zeroizing<String>> = params.tokens.drain(..).map(Zeroizing::new).collect();
        params.password.zeroize();

        spawn_mumble_session_thread(SessionThreadLaunch {
            params,
            password,
            tokens,
            cmd_rx,
            audio_rx,
            ev_tx,
            controls: self.controls.clone(),
            playback_ring,
            repaint_cb: self.repaint_cb.clone(),
        });
    }

    /// Disconnect from the active Mumble server, stop audio streams, and clear session rosters.
    pub fn disconnect(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.try_send(VoipCommand::Disconnect);
        }
        self.ev_tx = None;
        self.ev_rx = None;
        self.audio_tx = None;
        self.clear_audio_session_state();
        self.state = VoipConnectionState::Disconnected;
        self.channels.clear();
        self.users.clear();
        self.self_session = None;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Request to join the channel identified by `channel_id`.
    pub fn join_channel(&mut self, channel_id: u32) {
        self.current_channel_id = channel_id;
        self.revision = self.revision.wrapping_add(1);
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(VoipCommand::JoinChannel(channel_id));
        }
    }

    /// Resolve a hierarchical channel path and join it, returning `true` if found.
    pub fn join_channel_by_path(&mut self, path: &str) -> bool {
        if let Some(ch_id) = resolve_channel_path(&self.channels, path) {
            self.join_channel(ch_id);
            true
        } else {
            false
        }
    }

    /// Update local self-mute and self-deafen state (deafening implies muting) and notify the server.
    pub fn set_mute_deaf(&mut self, mute: bool, deaf: bool) {
        self.self_mute = mute || deaf;
        self.self_deaf = deaf;
        self.controls
            .self_mute
            .store(self.self_mute, Ordering::Relaxed);
        self.controls
            .self_deaf
            .store(self.self_deaf, Ordering::Relaxed);
        self.revision = self.revision.wrapping_add(1);
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(VoipCommand::SetMuteDeaf {
                mute: self.self_mute,
                deaf: self.self_deaf,
            });
        }
    }

    /// Send a trimmed text message to the current channel and record it locally.
    pub fn send_channel_text(&mut self, body: &str) {
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(VoipCommand::SendChannelText {
                channel_id: self.current_channel_id,
                body: trimmed.to_string(),
            });
            let sender = if self.own_username.is_empty() {
                "You".to_string()
            } else {
                self.own_username.clone()
            };
            self.push_text_message(MumbleTextMsg {
                timestamp: Utc::now().format("%H:%M:%S").to_string(),
                sender,
                body: trimmed.to_string(),
                is_self: true,
            });
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Poll any completed background audio-device enumeration task.
    fn poll_device_scan(&mut self) {
        let Some(ref dev_rx) = self.device_scan_rx else {
            return;
        };
        match dev_rx.try_recv() {
            Ok((inputs, outputs)) => {
                self.device_scan_rx = None;
                self.apply_audio_device_list(inputs, outputs);
            }
            Err(TryRecvError::Disconnected) => {
                self.device_scan_rx = None;
                self.device_scan_in_flight = false;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    /// Smooth the atomic microphone/speaker peak meters and refresh `is_transmitting`.
    fn update_audio_meters(&mut self) {
        let raw_mic = sanitize_sample(f32::from_bits(
            self.controls.mic_peak_bits.load(Ordering::Relaxed),
        ));
        self.mic_level = (self.mic_level * 0.65 + raw_mic * 0.35).clamp(0.0, 1.0);
        let raw_spk = sanitize_sample(f32::from_bits(
            self.controls.spk_peak_bits.load(Ordering::Relaxed),
        ));
        self.inbound_level = (self.inbound_level * 0.65 + raw_spk * 0.35).clamp(0.0, 1.0);
        self.is_transmitting =
            self.controls.vad_active.load(Ordering::Relaxed) && !self.self_mute && !self.self_deaf;
    }

    /// Apply a connection state change event, releasing audio streams on disconnect/error.
    fn handle_state_changed(&mut self, st: VoipConnectionState) {
        if matches!(
            st,
            VoipConnectionState::Error(_) | VoipConnectionState::Disconnected
        ) {
            self.clear_audio_session_state();
        }
        self.state = st;
    }

    /// Insert or merge a channel update event, respecting `MAX_MUMBLE_CHANNELS`.
    fn handle_channel_updated(&mut self, ch: MumbleChannel) {
        if self.channels.len() >= MAX_MUMBLE_CHANNELS && !self.channels.contains_key(&ch.id) {
            return;
        }
        self.channels
            .entry(ch.id)
            .and_modify(|existing| {
                if !ch.name.is_empty() {
                    existing.name = ch.name.clone();
                }
                if ch.parent_id.is_some() {
                    existing.parent_id = ch.parent_id;
                }
                if !ch.description.is_empty() {
                    existing.description = ch.description.clone();
                }
            })
            .or_insert(ch);
    }

    /// Insert or incrementally patch a connected user's state, respecting `MAX_MUMBLE_USERS`.
    fn handle_user_patched(&mut self, patch: UserPatch) {
        if self.users.len() >= MAX_MUMBLE_USERS && !self.users.contains_key(&patch.session) {
            return;
        }
        let session = patch.session;
        let entry = self.users.entry(session).or_insert_with(|| MumbleUser {
            session,
            name: patch
                .name
                .clone()
                .unwrap_or_else(|| format!("Pilot#{}", session)),
            channel_id: patch.channel_id.unwrap_or(0),
            self_mute: false,
            self_deaf: false,
            mute: false,
            deaf: false,
            is_speaking: false,
        });
        if let Some(n) = patch.name
            && !n.is_empty()
        {
            entry.name = n;
        }
        if let Some(cid) = patch.channel_id {
            entry.channel_id = cid;
            if Some(session) == self.self_session {
                self.current_channel_id = cid;
            }
        }
        if let Some(v) = patch.self_mute {
            entry.self_mute = v;
        }
        if let Some(v) = patch.self_deaf {
            entry.self_deaf = v;
        }
        if let Some(v) = patch.mute {
            entry.mute = v;
        }
        if let Some(v) = patch.deaf {
            entry.deaf = v;
        }
    }

    /// Dispatch a single [`VoipEvent`] received from the session or audio threads.
    fn handle_voip_event(&mut self, ev: VoipEvent) {
        match ev {
            VoipEvent::StateChanged(st) => self.handle_state_changed(st),
            VoipEvent::ChannelUpdated(ch) => self.handle_channel_updated(ch),
            VoipEvent::ChannelRemoved(ch_id) => {
                self.channels.remove(&ch_id);
            }
            VoipEvent::UserPatched {
                session,
                name,
                channel_id,
                self_mute,
                self_deaf,
                mute,
                deaf,
            } => self.handle_user_patched(UserPatch {
                session,
                name,
                channel_id,
                self_mute,
                self_deaf,
                mute,
                deaf,
            }),
            VoipEvent::UserRemoved(sess) => {
                self.users.remove(&sess);
            }
            VoipEvent::SelfSession(sess) => {
                self.self_session = Some(sess);
                if let Some(u) = self.users.get(&sess) {
                    self.current_channel_id = u.channel_id;
                }
            }
            VoipEvent::UserSpeaking { session, speaking } => {
                if let Some(u) = self.users.get_mut(&session) {
                    u.is_speaking = speaking;
                }
            }
            VoipEvent::TextReceived(msg) => self.push_text_message(msg),
            VoipEvent::AudioError(err) => {
                self.last_audio_error = Some(err.clone());
                self.push_log_entry(format!("Audio error: {}", err));
            }
            VoipEvent::Log(line) => self.push_log_entry(line),
            VoipEvent::DevicesRefreshed(inputs, outputs) => {
                self.apply_audio_device_list(inputs, outputs);
            }
        }
    }

    /// Drain all pending [`VoipEvent`] messages from the background channel without blocking.
    fn drain_voip_events(&mut self) {
        let Some(rx) = self.ev_rx.take() else {
            return;
        };
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(ev) => {
                    self.revision = self.revision.wrapping_add(1);
                    self.handle_voip_event(ev);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if !disconnected {
            self.ev_rx = Some(rx);
        }
    }

    /// Poll background device scans, update audio level meters, and drain incoming VOIP events.
    pub fn poll(&mut self) {
        self.poll_device_scan();
        self.update_audio_meters();
        self.drain_voip_events();
    }
}

// ============================================================================
// Mumble Session Thread (TLS Control + Pure-Rust Opus UDPTunnel Audio)
// ============================================================================

/// Mutable per-session state owned exclusively by the Mumble network thread.
struct MumbleSessionState {
    decoders: FxHashMap<u32, (OpusDecoder, Instant)>,
    current_out_rate: u32,
    mixer: PlaybackMixer,
    mix_scratch: Vec<f32>,
    decode_buf: Vec<f32>,
    channels: BTreeMap<u32, MumbleChannel>,
    user_names: FxHashMap<u32, String>,
    speaking_timers: FxHashMap<u32, Instant>,
    synced: bool,
    self_session: u32,
    last_pong: Instant,
    audio_init_error_reported: bool,
}

/// Periodic liveness and housekeeping timestamps for the Mumble session loop.
struct SessionTimers {
    last_ping: Instant,
    last_idle_evict: Instant,
    auth_started: Instant,
}

/// Reusable outbound Opus encoding buffers and sequence counter for the session loop.
struct OutboundAudioState {
    encode_buf: [u8; 1500],
    outbound_pkt_buf: Vec<u8>,
    tx_sequence: u64,
}

/// Establish TCP + TLS connection to the Mumble server and transmit `Version` and `Authenticate`.
fn mumble_connect_and_auth(
    params: &VoipConnectParams,
    password: &Zeroizing<String>,
    tokens: &[Zeroizing<String>],
    ev_tx: &Sender<VoipEvent>,
    repaint_cb: Option<&Arc<dyn Fn() + Send + Sync>>,
) -> Result<native_tls::TlsStream<std::net::TcpStream>, String> {
    let host = params.host.as_str();
    emit_voip_event(
        ev_tx,
        repaint_cb,
        VoipEvent::Log(format!("Connecting to Mumble {}:{}...", host, params.port)),
        false,
    );

    let tcp = connect_tcp_with_timeout(host, params.port, TCP_CONNECT_TIMEOUT)?;
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(10))).ok();

    let connector = TlsConnector::builder()
        .danger_accept_invalid_certs(params.allow_self_signed)
        .build()
        .map_err(|e| {
            let msg = format!("TLS init failed: {}", e);
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::VoipTlsError,
                "mumble_connect_and_auth",
                &msg,
            );
            msg
        })?;
    let mut tls = connector.connect(host, tcp).map_err(|e| {
        let msg = format!("Mumble TLS handshake failed: {}", e);
        crate::core::error_handler::log_diagnostic_error(
            crate::core::error_handler::AuraErrorCode::VoipTlsError,
            "mumble_connect_and_auth",
            &msg,
        );
        msg
    })?;

    // 1. Send Version (1.4.0 => (1<<16)|(4<<8)|0)
    let mut ver_pb = Vec::new();
    pb_write_field_varint(&mut ver_pb, 1, (1 << 16) | (4 << 8));
    pb_write_field_bytes(&mut ver_pb, 2, b"A.U.R.A. Standard 1.0");
    pb_write_field_bytes(&mut ver_pb, 3, std::env::consts::OS.as_bytes());
    send_mumble_packet(&mut tls, MSG_VERSION, &ver_pb)?;

    // 2. Send Authenticate (advertising Opus support + optional ACL access tokens)
    let auth_pb = encode_authenticate_payload_zeroizing(&params.username, password, tokens);
    send_mumble_packet(&mut tls, MSG_AUTHENTICATE, &auth_pb)?;

    emit_voip_event(
        ev_tx,
        repaint_cb,
        VoipEvent::StateChanged(VoipConnectionState::Authenticating),
        true,
    );
    emit_voip_event(
        ev_tx,
        repaint_cb,
        VoipEvent::Log(format!(
            "Authenticating to {} as {} (awaiting ServerSync)...",
            host, params.username
        )),
        false,
    );
    Ok(tls)
}

/// Encode and send a single UI [`VoipCommand`] over TLS; returns `true` if disconnect was requested.
fn mumble_handle_command(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    cmd: VoipCommand,
    self_session: u32,
) -> bool {
    match cmd {
        VoipCommand::Disconnect => return true,
        VoipCommand::JoinChannel(ch_id) => {
            let mut pb = Vec::new();
            pb_write_field_varint(&mut pb, 1, self_session as u64);
            pb_write_field_varint(&mut pb, 5, ch_id as u64);
            let _ = send_mumble_packet(tls, MSG_USER_STATE, &pb);
        }
        VoipCommand::SetMuteDeaf { mute, deaf } => {
            let mut pb = Vec::new();
            pb_write_field_varint(&mut pb, 1, self_session as u64);
            pb_write_field_varint(&mut pb, 9, u64::from(mute));
            pb_write_field_varint(&mut pb, 10, u64::from(deaf));
            let _ = send_mumble_packet(tls, MSG_USER_STATE, &pb);
        }
        VoipCommand::SendChannelText { channel_id, body } => {
            let mut pb = Vec::new();
            pb_write_field_varint(&mut pb, 3, channel_id as u64);
            pb_write_field_bytes(&mut pb, 5, body.as_bytes());
            let _ = send_mumble_packet(tls, MSG_TEXT_MESSAGE, &pb);
        }
    }
    false
}

/// Evict idle remote speaker Opus decoders and mixer queues older than `SPEAKER_IDLE_EVICT`.
fn evict_idle_session_speakers(state: &mut MumbleSessionState, now: Instant) {
    state
        .decoders
        .retain(|_, (_, last_used)| now.duration_since(*last_used) < SPEAKER_IDLE_EVICT);
    state.mixer.evict_idle_speakers(SPEAKER_IDLE_EVICT);
}

/// Mark a remote user as actively speaking and emit a `UserSpeaking(true)` event on transition.
fn mark_speaker_active(
    session: u32,
    now: Instant,
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    let was_speaking = state.speaking_timers.contains_key(&session);
    if !was_speaking && state.speaking_timers.len() >= MAX_CONCURRENT_SPEAKERS {
        state
            .speaking_timers
            .retain(|_, ts| now.duration_since(*ts) <= SPEAKING_TIMEOUT);
    }
    if was_speaking || state.speaking_timers.len() < MAX_CONCURRENT_SPEAKERS {
        state.speaking_timers.insert(session, now);
        if !was_speaking {
            emit_voip_event(
                channels.ev_tx,
                channels.repaint_cb,
                VoipEvent::UserSpeaking {
                    session,
                    speaking: true,
                },
                false,
            );
        }
    }
}

/// Clear a remote user's speaking timer and emit `UserSpeaking(false)` if they were speaking.
fn mark_speaker_inactive(
    session: u32,
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    if state.speaking_timers.remove(&session).is_some() {
        emit_voip_event(
            channels.ev_tx,
            channels.repaint_cb,
            VoipEvent::UserSpeaking {
                session,
                speaking: false,
            },
            false,
        );
    }
}

/// Ensure an [`OpusDecoder`] exists for `session`, evicting the oldest speaker if at capacity.
fn ensure_opus_decoder(
    session: u32,
    now: Instant,
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) -> bool {
    if !state.decoders.contains_key(&session) && state.decoders.len() >= MAX_CONCURRENT_SPEAKERS {
        evict_idle_session_speakers(state, now);
        if state.decoders.len() >= MAX_CONCURRENT_SPEAKERS
            && let Some((&oldest_sess, _)) = state.decoders.iter().min_by_key(|(_, (_, ts))| *ts)
        {
            state.decoders.remove(&oldest_sess);
        }
    }
    if let std::collections::hash_map::Entry::Vacant(entry) = state.decoders.entry(session) {
        match OpusDecoder::new(OPUS_SAMPLE_RATE as i32, 1) {
            Ok(dec) => {
                entry.insert((dec, now));
            }
            Err(e) => {
                if !state.audio_init_error_reported {
                    state.audio_init_error_reported = true;
                    emit_voip_event(
                        channels.ev_tx,
                        channels.repaint_cb,
                        VoipEvent::AudioError(format!("Opus decoder init failed: {:?}", e)),
                        false,
                    );
                }
                return false;
            }
        }
    }
    true
}

/// Pull a mixed chunk from `state.mixer` into `channels.playback_ring` if ring buffer fill is low.
fn pump_playback_ring(state: &mut MumbleSessionState, channels: &MumbleSessionChannels<'_>) {
    if channels.playback_ring.len() < (state.current_out_rate as usize / 10) {
        let chunk = ((state.current_out_rate as usize) / 50).clamp(256, 2048);
        state.mixer.pull_mixed(chunk, 1.0, &mut state.mix_scratch);
        channels.playback_ring.push_slice(&state.mix_scratch);
    }
}

/// Decode an inbound Opus payload for `session`, enqueue it in the mixer, and top up playback.
fn decode_and_mix_voice(
    session: u32,
    opus_payload: &[u8],
    now: Instant,
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    if !ensure_opus_decoder(session, now, state, channels) {
        return;
    }
    if let Some((dec, last_used)) = state.decoders.get_mut(&session) {
        *last_used = now;
        if let Ok(decoded_n) =
            dec.decode(opus_payload, OPUS_MAX_DECODE_SAMPLES, &mut state.decode_buf)
            && decoded_n > 0
        {
            state
                .mixer
                .push_speaker_pcm(session, &state.decode_buf[..decoded_n]);
            pump_playback_ring(state, channels);
        }
    }
}

/// Process an inbound `UDPTunnel` Opus voice packet, updating speaking indicators and playback.
fn mumble_handle_udp_tunnel(
    payload: &[u8],
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    let Some((session, _sequence, is_terminator, opus_payload)) =
        decode_mumble_opus_packet_ref(payload)
    else {
        return;
    };
    if is_terminator && opus_payload.is_empty() {
        mark_speaker_inactive(session, state, channels);
        return;
    }

    let now = Instant::now();
    mark_speaker_active(session, now, state, channels);

    if !channels.controls.self_deaf.load(Ordering::Relaxed) && !opus_payload.is_empty() {
        decode_and_mix_voice(session, opus_payload, now, state, channels);
    }

    if is_terminator {
        mark_speaker_inactive(session, state, channels);
    }
}

/// Handle a Mumble `Reject` control packet by logging diagnostics and returning an error.
fn handle_reject(fields: &[PbFieldRef<'_>]) -> Result<(), String> {
    let reason = fields
        .iter()
        .find(|(f, _, _, _)| *f == 2)
        .map(|(_, _, b, _)| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let msg = if reason.is_empty() {
        "Server rejected authentication".to_string()
    } else {
        format!("Rejected: {}", reason)
    };
    crate::core::error_handler::log_diagnostic_error(
        crate::core::error_handler::AuraErrorCode::VoipAuthRejected,
        "mumble_handle_control_packet",
        &msg,
    );
    Err(msg)
}

/// Handle a Mumble `ServerSync` control packet, finalizing handshake and optional auto-join.
fn handle_server_sync(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    fields: &[PbFieldRef<'_>],
    params: &VoipConnectParams,
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    state.last_pong = Instant::now();
    for &(f, _, _, v) in fields {
        if f == 1 {
            state.self_session = v as u32;
            emit_voip_event(
                channels.ev_tx,
                channels.repaint_cb,
                VoipEvent::SelfSession(state.self_session),
                true,
            );
        }
    }
    if !state.synced {
        state.synced = true;
        emit_voip_event(
            channels.ev_tx,
            channels.repaint_cb,
            VoipEvent::StateChanged(VoipConnectionState::Connected),
            true,
        );
        emit_voip_event(
            channels.ev_tx,
            channels.repaint_cb,
            VoipEvent::Log(format!(
                "Synced to {} as {} (48 kHz Pure-Rust Opus)",
                params.host, params.username
            )),
            false,
        );
    }
    if !params.auto_channel.trim().is_empty()
        && let Some(target_id) = resolve_channel_path(&state.channels, &params.auto_channel)
    {
        let mut pb = Vec::new();
        pb_write_field_varint(&mut pb, 1, state.self_session as u64);
        pb_write_field_varint(&mut pb, 5, target_id as u64);
        let _ = send_mumble_packet(tls, MSG_USER_STATE, &pb);
        emit_voip_event(
            channels.ev_tx,
            channels.repaint_cb,
            VoipEvent::Log(format!(
                "Auto-joined channel '{}'",
                params.auto_channel.trim()
            )),
            false,
        );
    }
}

/// Handle a Mumble `ChannelState` control packet, updating the session channel tree.
fn handle_channel_state(
    fields: &[PbFieldRef<'_>],
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    let mut id = 0u32;
    let mut parent = None;
    let mut name = String::new();
    let mut description = String::new();
    for &(f, _, b, v) in fields {
        match f {
            1 => id = v as u32,
            2 => parent = Some(v as u32),
            3 => name = String::from_utf8_lossy(b).into_owned(),
            6 => description = String::from_utf8_lossy(b).into_owned(),
            _ => {}
        }
    }
    if state.channels.len() >= MAX_MUMBLE_CHANNELS && !state.channels.contains_key(&id) {
        return;
    }
    let ch = MumbleChannel {
        id,
        parent_id: parent,
        name,
        description,
    };
    state
        .channels
        .entry(ch.id)
        .and_modify(|e| {
            if !ch.name.is_empty() {
                e.name = ch.name.clone();
            }
            if ch.parent_id.is_some() {
                e.parent_id = ch.parent_id;
            }
            if !ch.description.is_empty() {
                e.description = ch.description.clone();
            }
        })
        .or_insert_with(|| ch.clone());
    emit_voip_event(
        channels.ev_tx,
        channels.repaint_cb,
        VoipEvent::ChannelUpdated(ch),
        true,
    );
}

/// Handle a Mumble `ChannelRemove` control packet.
fn handle_channel_remove(
    fields: &[PbFieldRef<'_>],
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    for &(f, _, _, v) in fields {
        if f == 1 {
            let cid = v as u32;
            state.channels.remove(&cid);
            emit_voip_event(
                channels.ev_tx,
                channels.repaint_cb,
                VoipEvent::ChannelRemoved(cid),
                true,
            );
        }
    }
}

/// Handle a Mumble `UserState` control packet, caching display names and emitting `UserPatched`.
fn handle_user_state(
    fields: &[PbFieldRef<'_>],
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    let mut session = 0u32;
    let mut name: Option<String> = None;
    let mut channel_id: Option<u32> = None;
    let mut mute: Option<bool> = None;
    let mut deaf: Option<bool> = None;
    let mut self_mute: Option<bool> = None;
    let mut self_deaf: Option<bool> = None;
    for &(f, _, b, v) in fields {
        match f {
            1 => session = v as u32,
            3 => name = Some(String::from_utf8_lossy(b).into_owned()),
            5 => channel_id = Some(v as u32),
            6 => mute = Some(v != 0),
            7 => deaf = Some(v != 0),
            9 => self_mute = Some(v != 0),
            10 => self_deaf = Some(v != 0),
            _ => {}
        }
    }
    if let Some(ref n) = name
        && !n.is_empty()
        && (state.user_names.len() < MAX_MUMBLE_USERS || state.user_names.contains_key(&session))
    {
        state.user_names.insert(session, n.clone());
    }
    emit_voip_event(
        channels.ev_tx,
        channels.repaint_cb,
        VoipEvent::UserPatched {
            session,
            name,
            channel_id,
            self_mute,
            self_deaf,
            mute,
            deaf,
        },
        true,
    );
}

/// Handle a Mumble `UserRemove` control packet, cleaning up per-user decoder and mixer state.
fn handle_user_remove(
    fields: &[PbFieldRef<'_>],
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    for &(f, _, _, v) in fields {
        if f == 1 {
            let sess = v as u32;
            state.user_names.remove(&sess);
            state.decoders.remove(&sess);
            state.speaking_timers.remove(&sess);
            state.mixer.remove_speaker(sess);
            emit_voip_event(
                channels.ev_tx,
                channels.repaint_cb,
                VoipEvent::UserRemoved(sess),
                true,
            );
        }
    }
}

/// Handle a Mumble `TextMessage` control packet and forward it to the UI.
fn handle_text_message(
    fields: &[PbFieldRef<'_>],
    state: &MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) {
    let mut actor = 0u32;
    let mut msg = String::new();
    for &(f, _, b, v) in fields {
        match f {
            1 => actor = v as u32,
            5 => msg = String::from_utf8_lossy(b).into_owned(),
            _ => {}
        }
    }
    let sender = state
        .user_names
        .get(&actor)
        .cloned()
        .unwrap_or_else(|| format!("Pilot#{}", actor));
    emit_voip_event(
        channels.ev_tx,
        channels.repaint_cb,
        VoipEvent::TextReceived(MumbleTextMsg {
            timestamp: Utc::now().format("%H:%M:%S").to_string(),
            sender,
            body: msg,
            is_self: actor == state.self_session,
        }),
        false,
    );
}

/// Parse and dispatch an inbound Mumble Protobuf control packet to its variant handler.
fn mumble_handle_control_packet(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    msg_type: u16,
    payload: &[u8],
    params: &VoipConnectParams,
    state: &mut MumbleSessionState,
    channels: &MumbleSessionChannels<'_>,
) -> Result<(), String> {
    if msg_type == MSG_PING {
        state.last_pong = Instant::now();
        return Ok(());
    }
    let mut fields: Vec<PbFieldRef<'_>> = Vec::with_capacity(16);
    pb_parse_fields_ref(payload, &mut fields);
    match msg_type {
        MSG_REJECT => return handle_reject(&fields),
        MSG_SERVER_SYNC => handle_server_sync(tls, &fields, params, state, channels),
        MSG_CHANNEL_STATE => handle_channel_state(&fields, state, channels),
        MSG_CHANNEL_REMOVE => handle_channel_remove(&fields, state, channels),
        MSG_USER_STATE => handle_user_state(&fields, state, channels),
        MSG_USER_REMOVE => handle_user_remove(&fields, state, channels),
        MSG_TEXT_MESSAGE => handle_text_message(&fields, state, channels),
        _ => {}
    }
    Ok(())
}

/// Initialize the per-session state container using the active playback sample rate.
fn init_session_state(controls: &AudioControls) -> MumbleSessionState {
    let current_out_rate = controls
        .output_sample_rate
        .load(Ordering::Acquire)
        .max(8_000);
    MumbleSessionState {
        decoders: FxHashMap::default(),
        current_out_rate,
        mixer: PlaybackMixer::new(current_out_rate),
        mix_scratch: Vec::with_capacity(2048),
        decode_buf: vec![0.0f32; OPUS_MAX_DECODE_SAMPLES],
        channels: BTreeMap::new(),
        user_names: FxHashMap::default(),
        speaking_timers: FxHashMap::default(),
        synced: false,
        self_session: 0,
        last_pong: Instant::now(),
        audio_init_error_reported: false,
    }
}

/// Enforce handshake/ping timeouts, send periodic keepalive pings, and evict idle speakers.
fn check_session_health_and_timers(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    state: &mut MumbleSessionState,
    timers: &mut SessionTimers,
) -> Result<(), String> {
    if !state.synced && timers.auth_started.elapsed() > HANDSHAKE_TIMEOUT {
        return Err("Mumble authentication timed out waiting for ServerSync (30s)".to_string());
    }
    if state.synced && state.last_pong.elapsed() > PING_LIVENESS_TIMEOUT {
        return Err("Mumble server ping timeout (connection lost)".to_string());
    }
    if timers.last_ping.elapsed() >= Duration::from_secs(15) {
        timers.last_ping = Instant::now();
        let mut ping_pb = Vec::new();
        pb_write_field_varint(&mut ping_pb, 1, Utc::now().timestamp() as u64);
        if let Err(e) = send_mumble_packet(tls, MSG_PING, &ping_pb) {
            return Err(format!("Mumble ping write failed: {}", e));
        }
    }
    if timers.last_idle_evict.elapsed() >= Duration::from_secs(15) {
        timers.last_idle_evict = Instant::now();
        evict_idle_session_speakers(state, timers.last_idle_evict);
    }
    Ok(())
}

/// Expire stale remote speaking indicators that have exceeded `SPEAKING_TIMEOUT`.
fn expire_speaking_timers(state: &mut MumbleSessionState, channels: &MumbleSessionChannels<'_>) {
    let now = Instant::now();
    let expired: Vec<u32> = state
        .speaking_timers
        .iter()
        .filter(|(_, ts)| now.duration_since(**ts) > SPEAKING_TIMEOUT)
        .map(|(&s, _)| s)
        .collect();
    for sess in expired {
        mark_speaker_inactive(sess, state, channels);
    }
}

/// Drain pending UI commands; returns `true` when the session should terminate cleanly.
fn drain_session_commands(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    self_session: u32,
    cmd_rx: &Receiver<VoipCommand>,
) -> bool {
    loop {
        match cmd_rx.try_recv() {
            Ok(cmd) => {
                if mumble_handle_command(tls, cmd, self_session) {
                    return true;
                }
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => return true,
        }
    }
}

/// Encode and transmit all queued outbound capture frames and talk-spurt terminators.
fn drain_outbound_audio(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    opus_encoder: &mut OpusEncoder,
    tx_state: &mut OutboundAudioState,
    audio_rx: &Receiver<OutboundAudioMsg>,
) -> Result<(), String> {
    while let Ok(msg) = audio_rx.try_recv() {
        match msg {
            OutboundAudioMsg::Frame(pcm) => {
                if let Ok(encoded_len) =
                    opus_encoder.encode(&pcm, OPUS_FRAME_SAMPLES, &mut tx_state.encode_buf)
                {
                    encode_mumble_opus_packet_into(
                        &mut tx_state.outbound_pkt_buf,
                        tx_state.tx_sequence,
                        &tx_state.encode_buf[..encoded_len],
                        false,
                    );
                    tx_state.tx_sequence = tx_state.tx_sequence.wrapping_add(2);
                    if let Err(e) =
                        send_mumble_packet(tls, MSG_UDP_TUNNEL, &tx_state.outbound_pkt_buf)
                    {
                        return Err(format!("Voice send failed: {}", e));
                    }
                }
            }
            OutboundAudioMsg::Terminator => {
                encode_mumble_opus_packet_into(
                    &mut tx_state.outbound_pkt_buf,
                    tx_state.tx_sequence,
                    &[],
                    true,
                );
                tx_state.tx_sequence = tx_state.tx_sequence.wrapping_add(2);
                let _ = send_mumble_packet(tls, MSG_UDP_TUNNEL, &tx_state.outbound_pkt_buf);
            }
        }
    }
    Ok(())
}

/// Sync the mixer's output sample rate if the playback device changed and top up the ring buffer.
fn update_playback_output(state: &mut MumbleSessionState, channels: &MumbleSessionChannels<'_>) {
    let target_out_rate = channels
        .controls
        .output_sample_rate
        .load(Ordering::Acquire)
        .max(8_000);
    if target_out_rate != state.current_out_rate {
        state.current_out_rate = target_out_rate;
        state.mixer.set_output_rate(state.current_out_rate);
    }
    if state.mixer.has_pending_audio() {
        pump_playback_ring(state, channels);
    }
}

/// Run the full Mumble TLS + Opus `UDPTunnel` session event loop until disconnect or error.
fn run_mumble_session(
    params: &VoipConnectParams,
    password: &mut Zeroizing<String>,
    tokens: &mut Vec<Zeroizing<String>>,
    channels: &MumbleSessionChannels<'_>,
) -> Result<(), String> {
    let tls_res = mumble_connect_and_auth(
        params,
        password,
        tokens,
        channels.ev_tx,
        channels.repaint_cb,
    );
    // Wipe credentials immediately after mumble_connect_and_auth completes (not kept for session).
    password.zeroize();
    for tok in tokens.iter_mut() {
        tok.zeroize();
    }
    tokens.clear();
    let mut tls = tls_res?;

    let mut opus_encoder = OpusEncoder::new(OPUS_SAMPLE_RATE as i32, 1, Application::Voip)
        .map_err(|e| format!("Opus encoder init failed: {:?}", e))?;
    opus_encoder.bitrate_bps = OPUS_BITRATE_BPS;

    let mut state = init_session_state(channels.controls);
    let mut tx_state = OutboundAudioState {
        encode_buf: [0u8; 1500],
        outbound_pkt_buf: Vec::with_capacity(1532),
        tx_sequence: 0,
    };
    let mut frame_reader = MumbleFrameReader::new();

    // Low 10 ms read timeout keeps outbound 20 ms voice frames low-latency
    tls.get_ref()
        .set_read_timeout(Some(Duration::from_millis(10)))
        .ok();
    let now = Instant::now();
    let mut timers = SessionTimers {
        last_ping: now,
        last_idle_evict: now,
        auth_started: now,
    };

    loop {
        check_session_health_and_timers(&mut tls, &mut state, &mut timers)?;
        expire_speaking_timers(&mut state, channels);
        if drain_session_commands(&mut tls, state.self_session, channels.cmd_rx) {
            return Ok(());
        }
        drain_outbound_audio(
            &mut tls,
            &mut opus_encoder,
            &mut tx_state,
            channels.audio_rx,
        )?;
        update_playback_output(&mut state, channels);

        if let Some((msg_type, payload)) = frame_reader.poll_frame_ref(&mut tls)? {
            if msg_type == MSG_UDP_TUNNEL {
                mumble_handle_udp_tunnel(payload, &mut state, channels);
            } else {
                mumble_handle_control_packet(
                    &mut tls, msg_type, payload, params, &mut state, channels,
                )?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::io;

    /// Mock reader that delivers predefined byte chunks interspersed with `WouldBlock` responses.
    struct ChunkedReader {
        chunks: VecDeque<io::Result<Vec<u8>>>,
        current: Vec<u8>,
        offset: usize,
    }

    impl ChunkedReader {
        fn new(chunks: Vec<io::Result<Vec<u8>>>) -> Self {
            Self {
                chunks: chunks.into(),
                current: Vec::new(),
                offset: 0,
            }
        }
    }

    impl Read for ChunkedReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            while self.offset >= self.current.len() {
                match self.chunks.pop_front() {
                    Some(Ok(chunk)) => {
                        self.current = chunk;
                        self.offset = 0;
                    }
                    Some(Err(e)) => return Err(e),
                    None => return Ok(0),
                }
            }
            let avail = self.current.len() - self.offset;
            let n = avail.min(buf.len());
            buf[..n].copy_from_slice(&self.current[self.offset..self.offset + n]);
            self.offset += n;
            Ok(n)
        }
    }

    #[test]
    fn pb_varint_and_fields_roundtrip() {
        let mut buf = Vec::new();
        pb_write_field_varint(&mut buf, 1, 0);
        pb_write_field_varint(&mut buf, 2, 127);
        pb_write_field_varint(&mut buf, 3, 128);
        pb_write_field_varint(&mut buf, 4, u64::MAX);
        pb_write_field_bytes(&mut buf, 5, b"AURA-VOIP");
        // Append a 64-bit fixed field (wire 1) and 32-bit fixed field (wire 5) to verify skipping
        pb_write_varint(&mut buf, (6 << 3) | 1);
        buf.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        pb_write_varint(&mut buf, (7 << 3) | 5);
        buf.extend_from_slice(&[9, 10, 11, 12]);
        pb_write_field_varint(&mut buf, 8, 42);

        let fields = pb_parse_fields(&buf);
        assert_eq!(fields.len(), 6);
        assert_eq!(fields[0], (1, 0, Vec::new(), 0));
        assert_eq!(fields[1], (2, 0, Vec::new(), 127));
        assert_eq!(fields[2], (3, 0, Vec::new(), 128));
        assert_eq!(fields[3], (4, 0, Vec::new(), u64::MAX));
        assert_eq!(fields[4], (5, 2, b"AURA-VOIP".to_vec(), 0));
        assert_eq!(fields[5], (8, 0, Vec::new(), 42));
    }

    #[test]
    fn encode_authenticate_payload_omits_empty_password_and_blank_tokens() {
        let empty_input = String::new();
        let payload = encode_authenticate_payload(
            "PilotOne",
            &empty_input,
            &[
                "  alpha  ".to_string(),
                "   ".to_string(),
                "beta".to_string(),
            ],
        );
        let fields = pb_parse_fields(&payload);
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0], (1, 2, b"PilotOne".to_vec(), 0));
        assert_eq!(fields[1], (4, 2, b"alpha".to_vec(), 0));
        assert_eq!(fields[2], (4, 2, b"beta".to_vec(), 0));
        assert_eq!(fields[3], (5, 0, Vec::new(), 1));

        let sample_input: String = (0_u8..6).map(|i| (b'a' + i) as char).collect();
        let with_pw = encode_authenticate_payload("PilotTwo", &sample_input, &[]);
        let pw_fields = pb_parse_fields(&with_pw);
        assert_eq!(pw_fields.len(), 3);
        assert_eq!(pw_fields[1], (2, 2, sample_input.into_bytes(), 0));
    }

    #[test]
    fn mumble_varint_roundtrips_all_width_bands() {
        let values = [
            0u64,
            1,
            0x7F,
            0x80,
            0x3FFF,
            0x4000,
            0x1F_FFFF,
            0x20_0000,
            0x0FFF_FFFF,
            0x1000_0000,
            0xFFFF_FFFF,
            0x1_0000_0000,
            u64::MAX,
        ];
        for &val in &values {
            let mut buf = Vec::new();
            mumble_varint_encode(&mut buf, val);
            let mut pos = 0;
            let decoded = mumble_varint_decode(&buf, &mut pos);
            assert_eq!(decoded, Some(val), "failed for value {val}");
            assert_eq!(pos, buf.len());
        }

        // 2-bit negative integer (0xFC..=0xFF)
        let mut pos = 0;
        assert_eq!(mumble_varint_decode(&[0xFC], &mut pos), Some(!0u64));
        // Negated prefix (0xF8 followed by 5) => two's complement of 5
        let mut pos = 0;
        assert_eq!(
            mumble_varint_decode(&[0xF8, 5], &mut pos),
            Some((!5u64).wrapping_add(1))
        );
        // Truncated varint returns None
        let mut pos = 0;
        assert_eq!(mumble_varint_decode(&[0xF4, 1, 2], &mut pos), None);
    }

    #[test]
    fn mumble_opus_packet_encode_and_decode() {
        let outbound = encode_mumble_opus_packet(1234, &[0xAA, 0xBB, 0xCC], false);
        assert_eq!(outbound[0], 4u8 << 5);

        // Server-to-client format inserts sender session varint after header byte
        let mut inbound = Vec::new();
        inbound.push(4u8 << 5);
        mumble_varint_encode(&mut inbound, 77); // session
        mumble_varint_encode(&mut inbound, 1234); // sequence
        mumble_varint_encode(&mut inbound, 3 | 0x2000); // len = 3, terminator = true
        inbound.extend_from_slice(&[0xAA, 0xBB, 0xCC]);

        let pkt = decode_mumble_opus_packet(&inbound).expect("valid opus packet");
        assert_eq!(
            pkt,
            MumbleAudioPacket {
                session: 77,
                sequence: 1234,
                is_terminator: true,
                opus_payload: vec![0xAA, 0xBB, 0xCC],
            }
        );

        // Non-Opus codec type (e.g. type 0) is rejected
        let mut non_opus = inbound.clone();
        non_opus[0] = 0;
        assert_eq!(decode_mumble_opus_packet(&non_opus), None);
        // Truncated payload is rejected
        assert_eq!(
            decode_mumble_opus_packet(&inbound[..inbound.len() - 1]),
            None
        );
    }

    #[test]
    fn frame_reader_handles_partial_reads_wouldblock_and_errors() {
        let mut raw_frame = Vec::new();
        send_mumble_packet(&mut raw_frame, MSG_PING, b"pong").expect("serialize frame");
        let mut empty_frame = Vec::new();
        send_mumble_packet(&mut empty_frame, MSG_VERSION, &[]).expect("serialize empty frame");

        let mut reader = ChunkedReader::new(vec![
            Ok(raw_frame[..3].to_vec()),
            Err(io::Error::new(ErrorKind::WouldBlock, "wait")),
            Ok(raw_frame[3..7].to_vec()),
            Err(io::Error::new(ErrorKind::TimedOut, "timeout")),
            Ok(raw_frame[7..].to_vec()),
            Ok(empty_frame),
        ]);
        let mut fr = MumbleFrameReader::new();
        assert_eq!(fr.poll_frame(&mut reader).expect("wouldblock"), None);
        assert_eq!(fr.poll_frame(&mut reader).expect("timedout"), None);
        assert_eq!(
            fr.poll_frame(&mut reader).expect("complete frame"),
            Some((MSG_PING, b"pong".to_vec()))
        );
        assert_eq!(
            fr.poll_frame(&mut reader).expect("empty frame"),
            Some((MSG_VERSION, Vec::new()))
        );
        assert!(fr.poll_frame(&mut reader).is_err());

        // Oversized header is rejected
        let mut oversized = [0u8; 6];
        oversized[0..2].copy_from_slice(&MSG_PING.to_be_bytes());
        oversized[2..6].copy_from_slice(&((MAX_MUMBLE_FRAME_LEN as u32) + 1).to_be_bytes());
        let mut over_reader = ChunkedReader::new(vec![Ok(oversized.to_vec())]);
        let mut fr2 = MumbleFrameReader::new();
        let err = fr2.poll_frame(&mut over_reader).unwrap_err();
        assert!(err.contains("Oversized"));
    }

    #[test]
    fn channel_path_splitting_and_resolution() {
        assert_eq!(
            split_channel_path(" Fleet 1 / Alpha > Wing › Recon "),
            vec!["Fleet 1", "Alpha", "Wing", "Recon"]
        );

        let mut channels = BTreeMap::new();
        channels.insert(
            0,
            MumbleChannel {
                id: 0,
                parent_id: None,
                name: "Root".to_string(),
                description: String::new(),
            },
        );
        channels.insert(
            10,
            MumbleChannel {
                id: 10,
                parent_id: Some(0),
                name: "Fleet 1".to_string(),
                description: String::new(),
            },
        );
        channels.insert(
            20,
            MumbleChannel {
                id: 20,
                parent_id: Some(10),
                name: "Alpha".to_string(),
                description: String::new(),
            },
        );

        assert_eq!(resolve_channel_path(&channels, "fleet 1 / alpha"), Some(20));
        // Leaf fallback when parent path does not match
        assert_eq!(resolve_channel_path(&channels, "Unknown / Alpha"), Some(20));
        assert_eq!(resolve_channel_path(&channels, "   "), None);
    }

    #[test]
    fn linear_resampler_passthrough_sanitizes_and_resamples() {
        let mut same = LinearResampler::new(48_000, 48_000);
        let mut out = Vec::new();
        same.process(&[0.5, f32::NAN, f32::INFINITY, -0.25], &mut out);
        assert_eq!(out, vec![0.5, 0.0, 0.0, -0.25]);

        let mut up = LinearResampler::new(24_000, 48_000);
        out.clear();
        up.process(&[0.0, 1.0, 0.0, -1.0], &mut out);
        assert_eq!(out.len(), 8);
        assert!(out.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn spsc_audio_ring_fifo_and_clear() {
        let ring = SpscAudioRing::new(64);
        assert_eq!(ring.capacity(), 64);
        assert!(ring.is_empty());

        let written = ring.push_slice(&[0.25, -0.5, 0.75]);
        assert_eq!(written, 3);
        assert_eq!(ring.len(), 3);
        assert_eq!(ring.pop(), Some(0.25));
        assert_eq!(ring.pop(), Some(-0.5));

        ring.request_clear();
        assert_eq!(ring.pop(), None);
        assert!(ring.is_empty());
    }

    #[test]
    fn playback_mixer_sums_clamps_and_evicts() {
        let mut mixer = PlaybackMixer::new(48_000);
        mixer.push_speaker_pcm(1, &[0.7, 0.7, f32::NAN]);
        mixer.push_speaker_pcm(2, &[0.6, -0.2, 0.5]);
        assert_eq!(mixer.speaker_count(), 2);
        assert!(mixer.has_pending_audio());

        let mut out = Vec::new();
        let peak = mixer.pull_mixed(3, 1.0, &mut out);
        assert_eq!(out.len(), 3);
        // 0.7 + 0.6 = 1.3 -> clamped to 1.0
        assert!((out[0] - 1.0).abs() < 1e-5);
        assert!((out[1] - 0.5).abs() < 1e-5);
        assert!((out[2] - 0.5).abs() < 1e-5);
        assert!((peak - 1.0).abs() < 1e-5);

        mixer.remove_speaker(1);
        assert_eq!(mixer.speaker_count(), 1);
        mixer.clear();
        assert_eq!(mixer.speaker_count(), 0);
        assert!(!mixer.has_pending_audio());
    }

    #[test]
    fn voip_service_poll_applies_events_and_controls() {
        let mut svc = VoipService::new();
        let (ev_tx, ev_rx) = bounded(VOIP_CHANNEL_CAP);
        svc.ev_rx = Some(ev_rx);

        svc.set_tx_mode(VoipTxMode::Vad, f32::NAN);
        assert!((svc.vad_threshold - 0.03).abs() < 1e-6);
        svc.set_mute_deaf(false, true);
        assert!(svc.self_mute && svc.self_deaf);

        ev_tx
            .send(VoipEvent::ChannelUpdated(MumbleChannel {
                id: 5,
                parent_id: Some(0),
                name: "Comms".to_string(),
                description: "Main".to_string(),
            }))
            .expect("send channel");
        ev_tx
            .send(VoipEvent::SelfSession(9))
            .expect("send self session");
        ev_tx
            .send(VoipEvent::UserPatched {
                session: 9,
                name: Some("Commander".to_string()),
                channel_id: Some(5),
                self_mute: Some(true),
                self_deaf: Some(false),
                mute: None,
                deaf: None,
            })
            .expect("send user patch");
        ev_tx
            .send(VoipEvent::UserSpeaking {
                session: 9,
                speaking: true,
            })
            .expect("send speaking");
        ev_tx
            .send(VoipEvent::TextReceived(MumbleTextMsg {
                timestamp: "12:00:00".to_string(),
                sender: "Commander".to_string(),
                body: "Check".to_string(),
                is_self: true,
            }))
            .expect("send text");

        svc.poll();
        assert_eq!(svc.channels.get(&5).map(|c| c.name.as_str()), Some("Comms"));
        assert_eq!(svc.self_session, Some(9));
        assert_eq!(svc.current_channel_id, 5);
        assert_eq!(svc.users.get(&9).map(|u| u.is_speaking), Some(true));
        assert_eq!(svc.text_messages.len(), 1);

        // Error state clears audio state and updates connection state
        ev_tx
            .send(VoipEvent::StateChanged(VoipConnectionState::Error(
                "timeout".to_string(),
            )))
            .expect("send error");
        svc.poll();
        assert_eq!(svc.state, VoipConnectionState::Error("timeout".to_string()));
        assert!(!svc.is_transmitting);
    }
}
