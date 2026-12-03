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

use crate::core::config::VoipTxMode;
use chrono::Utc;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use native_tls::TlsConnector;
use rusty_opus::{Application, OpusDecoder, OpusEncoder};
use std::cell::UnsafeCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub const OPUS_SAMPLE_RATE: usize = 48_000;
pub const OPUS_FRAME_SAMPLES: usize = 960; // 20 ms at 48 kHz mono
const OPUS_MAX_DECODE_SAMPLES: usize = 5760; // 120 ms max Opus packet
const OPUS_BITRATE_BPS: i32 = 40_000;
pub const MAX_SPEAKER_QUEUE_SAMPLES: usize = 9_600; // 200 ms jitter cap per speaker
const PLAYBACK_RING_CAPACITY: usize = 16_384; // power of two (~340 ms at 48 kHz)
const MAX_MUMBLE_FRAME_LEN: usize = 2_097_152; // 2 MiB safety cap
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const SPEAKING_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
const VAD_HANGOVER_MS: u64 = 250;

#[derive(Debug, Clone)]
pub struct MumbleChannel {
    pub id: u32,
    pub parent_id: Option<u32>,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct MumbleUser {
    pub session: u32,
    pub name: String,
    pub channel_id: u32,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub mute: bool,
    pub deaf: bool,
    pub is_speaking: bool,
}

#[derive(Debug, Clone)]
pub struct MumbleTextMsg {
    pub timestamp: String,
    pub sender: String,
    pub body: String,
    pub is_self: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoipConnectionState {
    Disconnected,
    Connecting,
    Authenticating,
    Connected,
    Error(String),
}

pub enum VoipCommand {
    JoinChannel(u32),
    SetMuteDeaf { mute: bool, deaf: bool },
    SendChannelText { channel_id: u32, body: String },
    Disconnect,
}

enum OutboundAudioMsg {
    Frame([f32; OPUS_FRAME_SAMPLES]),
    Terminator,
}

pub enum VoipEvent {
    StateChanged(VoipConnectionState),
    ChannelUpdated(MumbleChannel),
    ChannelRemoved(u32),
    UserPatched {
        session: u32,
        name: Option<String>,
        channel_id: Option<u32>,
        self_mute: Option<bool>,
        self_deaf: Option<bool>,
        mute: Option<bool>,
        deaf: Option<bool>,
    },
    UserRemoved(u32),
    SelfSession(u32),
    UserSpeaking {
        session: u32,
        speaking: bool,
    },
    TextReceived(MumbleTextMsg),
    AudioError(String),
    Log(String),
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

pub fn pb_write_varint(out: &mut Vec<u8>, mut val: u64) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7F) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

pub fn pb_write_field_varint(out: &mut Vec<u8>, field: u32, val: u64) {
    pb_write_varint(out, ((field as u64) << 3) | 0);
    pb_write_varint(out, val);
}

pub fn pb_write_field_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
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

pub fn pb_parse_fields(data: &[u8]) -> Vec<(u32, u8, Vec<u8>, u64)> {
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

/// Encode a Mumble `Authenticate` protobuf payload (username, optional password,
/// optional ACL access tokens on field 4, and `opus = true` on field 5).
pub fn encode_authenticate_payload(
    username: &str,
    password: &str,
    tokens: &[String],
) -> Vec<u8> {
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

impl MumbleFrameReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attempt to read the next complete `(msg_type, payload)` frame.
    ///
    /// Returns:
    /// - `Ok(Some((msg_type, payload)))` when a full frame has been assembled
    /// - `Ok(None)` when the underlying stream returned `WouldBlock` / `TimedOut`
    ///   (partial progress is preserved for the next call)
    /// - `Err(reason)` on EOF, oversized frame, or fatal I/O error
    pub fn poll_frame<R: Read>(&mut self, reader: &mut R) -> Result<Option<(u16, Vec<u8>)>, String> {
        if !self.reading_payload {
            while self.hdr_filled < 6 {
                match reader.read(&mut self.hdr[self.hdr_filled..]) {
                    Ok(0) => {
                        return Err("Mumble connection closed by server".to_string());
                    }
                    Ok(n) => {
                        self.hdr_filled += n;
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                    Err(e)
                        if e.kind() == ErrorKind::WouldBlock
                            || e.kind() == ErrorKind::TimedOut =>
                    {
                        return Ok(None);
                    }
                    Err(e) => return Err(format!("Mumble connection closed: {}", e)),
                }
            }
            let msg_type = u16::from_be_bytes([self.hdr[0], self.hdr[1]]);
            let len = u32::from_be_bytes([self.hdr[2], self.hdr[3], self.hdr[4], self.hdr[5]])
                as usize;
            if len > MAX_MUMBLE_FRAME_LEN {
                return Err("Oversized Mumble frame received".to_string());
            }
            if len == 0 {
                self.hdr_filled = 0;
                return Ok(Some((msg_type, Vec::new())));
            }
            self.msg_type = msg_type;
            self.payload_len = len;
            self.payload.resize(len, 0);
            self.payload_filled = 0;
            self.reading_payload = true;
        }

        while self.payload_filled < self.payload_len {
            match reader.read(&mut self.payload[self.payload_filled..self.payload_len]) {
                Ok(0) => {
                    return Err("Mumble connection closed mid-frame".to_string());
                }
                Ok(n) => {
                    self.payload_filled += n;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e)
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(format!("Mumble connection closed: {}", e)),
            }
        }

        let payload = std::mem::take(&mut self.payload);
        let msg_type = self.msg_type;
        self.hdr_filled = 0;
        self.payload_len = 0;
        self.payload_filled = 0;
        self.reading_payload = false;
        Ok(Some((msg_type, payload)))
    }
}

// ============================================================================
// Mumble Audio Varint & Opus Packet Framing (Mumble Protocol Spec)
// ============================================================================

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

/// Decode a Mumble big-endian prefix-coded varint.
pub fn mumble_varint_decode(data: &[u8], pos: &mut usize) -> Option<u64> {
    let first = *data.get(*pos)?;
    *pos += 1;

    if (first & 0x80) == 0 {
        Some((first & 0x7F) as u64)
    } else if (first & 0xC0) == 0x80 {
        let b1 = *data.get(*pos)? as u64;
        *pos += 1;
        Some((((first & 0x3F) as u64) << 8) | b1)
    } else if (first & 0xE0) == 0xC0 {
        let b1 = *data.get(*pos)? as u64;
        let b2 = *data.get(*pos + 1)? as u64;
        *pos += 2;
        Some((((first & 0x1F) as u64) << 16) | (b1 << 8) | b2)
    } else if (first & 0xF0) == 0xE0 {
        let b1 = *data.get(*pos)? as u64;
        let b2 = *data.get(*pos + 1)? as u64;
        let b3 = *data.get(*pos + 2)? as u64;
        *pos += 3;
        Some((((first & 0x0F) as u64) << 24) | (b1 << 16) | (b2 << 8) | b3)
    } else if (first & 0xFC) == 0xF0 {
        let bytes = data.get(*pos..*pos + 4)?;
        *pos += 4;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64)
    } else if (first & 0xFC) == 0xF4 {
        let bytes = data.get(*pos..*pos + 8)?;
        *pos += 8;
        Some(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    } else if (first & 0xFC) == 0xF8 {
        let inner = mumble_varint_decode(data, pos)?;
        Some((!inner).wrapping_add(1))
    } else {
        // 0xFC..=0xFF: 2-bit negative integer
        Some(!((first & 0x03) as u64))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MumbleAudioPacket {
    pub session: u32,
    pub sequence: u64,
    pub is_terminator: bool,
    pub opus_payload: Vec<u8>,
}

/// Build an outbound Mumble UDPTunnel Opus voice packet (client -> server).
pub fn encode_mumble_opus_packet(sequence: u64, opus_payload: &[u8], is_terminator: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + opus_payload.len());
    // Type 4 = Opus (bits 7..5), Target 0 = normal channel speech (bits 4..0)
    out.push(4u8 << 5);
    mumble_varint_encode(&mut out, sequence);
    let len_hdr = ((opus_payload.len() as u64) & 0x1FFF) | if is_terminator { 0x2000 } else { 0 };
    mumble_varint_encode(&mut out, len_hdr);
    out.extend_from_slice(opus_payload);
    out
}

/// Parse an inbound Mumble UDPTunnel Opus voice packet (server -> client).
/// Returns `None` for non-Opus codecs (e.g. legacy Speex/CELT or UDP ping) or malformed packets.
pub fn decode_mumble_opus_packet(data: &[u8]) -> Option<MumbleAudioPacket> {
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
    if pos + payload_len > data.len() {
        return None;
    }
    Some(MumbleAudioPacket {
        session,
        sequence,
        is_terminator,
        opus_payload: data[pos..pos + payload_len].to_vec(),
    })
}

/// Split an alliance channel path (e.g. `"Fleet 1 / Alpha"` or `"Fleet 1 > Alpha"`) into segments.
pub fn split_channel_path(path: &str) -> Vec<String> {
    path.split(|c| matches!(c, '/' | '>' | '›' | '»'))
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

/// Stateful linear resampler for mono `f32` audio streams.
pub struct LinearResampler {
    in_rate: f64,
    out_rate: f64,
    phase: f64,
    last_sample: f32,
}

impl LinearResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self {
            in_rate: in_rate.max(1) as f64,
            out_rate: out_rate.max(1) as f64,
            phase: 0.0,
            last_sample: 0.0,
        }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if (self.in_rate - self.out_rate).abs() < 0.5 {
            out.extend_from_slice(input);
            self.last_sample = *input.last().unwrap_or(&0.0);
            return;
        }
        let step = self.in_rate / self.out_rate;
        let len = input.len() as f64;
        while self.phase < len {
            let idx = self.phase.floor() as isize;
            let frac = (self.phase - idx as f64) as f32;
            let s0 = if idx < 0 {
                self.last_sample
            } else {
                input[idx as usize]
            };
            let s1 = if (idx + 1) as usize >= input.len() {
                input[input.len() - 1]
            } else if idx + 1 < 0 {
                self.last_sample
            } else {
                input[(idx + 1) as usize]
            };
            out.push(s0 + (s1 - s0) * frac);
            self.phase += step;
        }
        self.phase -= len;
        self.last_sample = *input.last().unwrap_or(&0.0);
    }
}

/// Lock-free single-producer single-consumer (SPSC) audio ring buffer for the
/// real-time `cpal` output callback. Zero mutexes and zero heap allocations on
/// the audio thread.
pub struct SpscAudioRing {
    buf: Box<[UnsafeCell<f32>]>,
    mask: usize,
    head: AtomicUsize,
    tail: AtomicUsize,
    clear_requested: AtomicBool,
}

// SAFETY: `SpscAudioRing` enforces single-producer (`push`) and single-consumer
// (`pop`) access to disjoint slots via `Acquire`/`Release` atomic indices.
unsafe impl Send for SpscAudioRing {}
unsafe impl Sync for SpscAudioRing {}

impl SpscAudioRing {
    pub fn new(capacity_pow2: usize) -> Self {
        let cap = capacity_pow2.next_power_of_two().max(64);
        let buf: Vec<UnsafeCell<f32>> = (0..cap).map(|_| UnsafeCell::new(0.0)).collect();
        Self {
            buf: buf.into_boxed_slice(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            clear_requested: AtomicBool::new(false),
        }
    }

    pub fn capacity(&self) -> usize {
        self.mask + 1
    }

    /// Number of samples currently buffered (approximate, safe to call from producer).
    pub fn len(&self) -> usize {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail)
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
            // SAFETY: slot `head & mask` is outside `[tail, head)`, exclusively owned by producer.
            unsafe {
                *self.buf[head & self.mask].get() = s;
            }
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
        // SAFETY: slot `tail & mask` is within `[tail, head)`, exclusively owned by consumer.
        let val = unsafe { *self.buf[tail & self.mask].get() };
        tail = tail.wrapping_add(1);
        self.tail.store(tail, Ordering::Release);
        Some(val)
    }
}

/// Multi-speaker 48 kHz mono PCM mixer used on the Mumble network thread to feed
/// the lock-free playback ring buffer.
pub struct PlaybackMixer {
    speakers: HashMap<u32, VecDeque<f32>>,
    resampler: LinearResampler,
    resampled_buf: VecDeque<f32>,
    resample_scratch: Vec<f32>,
}

impl PlaybackMixer {
    pub fn new(output_rate: u32) -> Self {
        Self {
            speakers: HashMap::new(),
            resampler: LinearResampler::new(OPUS_SAMPLE_RATE as u32, output_rate),
            resampled_buf: VecDeque::with_capacity(4096),
            resample_scratch: Vec::with_capacity(1024),
        }
    }

    pub fn set_output_rate(&mut self, output_rate: u32) {
        self.resampler = LinearResampler::new(OPUS_SAMPLE_RATE as u32, output_rate);
        self.resampled_buf.clear();
    }

    pub fn has_pending_audio(&self) -> bool {
        !self.resampled_buf.is_empty() || self.speakers.values().any(|q| !q.is_empty())
    }

    pub fn push_speaker_pcm(&mut self, session: u32, samples: &[f32]) {
        let q = self.speakers.entry(session).or_insert_with(|| VecDeque::with_capacity(2048));
        for &s in samples {
            q.push_back(s);
        }
        while q.len() > MAX_SPEAKER_QUEUE_SAMPLES {
            q.pop_front();
        }
    }

    pub fn speaker_queue_len(&self, session: u32) -> usize {
        self.speakers.get(&session).map(|q| q.len()).unwrap_or(0)
    }

    pub fn remove_speaker(&mut self, session: u32) {
        self.speakers.remove(&session);
    }

    pub fn clear(&mut self) {
        self.speakers.clear();
        self.resampled_buf.clear();
    }

    /// Pull `count` mono samples at the output device's native sample rate,
    /// returning the peak amplitude of the pulled block.
    pub fn pull_mixed(&mut self, count: usize, gain: f32, out: &mut Vec<f32>) -> f32 {
        out.clear();
        out.reserve(count);

        while self.resampled_buf.len() < count {
            // Mix up to 480 samples at 48 kHz across all active speakers
            let mut has_any = false;
            for q in self.speakers.values() {
                if !q.is_empty() {
                    has_any = true;
                    break;
                }
            }
            if !has_any {
                break;
            }
            let mut mixed_48k = [0.0f32; 480];
            let mut max_len = 0usize;
            for q in self.speakers.values_mut() {
                let n = q.len().min(480);
                if n > max_len {
                    max_len = n;
                }
                for slot in mixed_48k.iter_mut().take(n) {
                    if let Some(s) = q.pop_front() {
                        *slot += s;
                    }
                }
            }
            // Soft-limit summed speakers
            for s in mixed_48k.iter_mut().take(max_len) {
                *s = (*s).clamp(-1.0, 1.0);
            }
            self.resample_scratch.clear();
            self.resampler
                .process(&mixed_48k[..max_len], &mut self.resample_scratch);
            self.resampled_buf.extend(self.resample_scratch.iter().copied());
        }

        let mut peak = 0.0f32;
        for _ in 0..count {
            let s = self.resampled_buf.pop_front().unwrap_or(0.0) * gain;
            let clamped = s.clamp(-1.0, 1.0);
            peak = peak.max(clamped.abs());
            out.push(clamped);
        }
        peak
    }
}

const TX_MODE_PTT: u8 = 0;
const TX_MODE_VAD: u8 = 1;
const TX_MODE_OPEN_MIC: u8 = 2;

fn tx_mode_to_u8(mode: VoipTxMode) -> u8 {
    match mode {
        VoipTxMode::Ptt => TX_MODE_PTT,
        VoipTxMode::Vad => TX_MODE_VAD,
        VoipTxMode::OpenMic => TX_MODE_OPEN_MIC,
    }
}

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

fn spawn_capture_stream(
    selected_input: &str,
    controls: Arc<AudioControls>,
    audio_tx: Option<Sender<OutboundAudioMsg>>,
    ev_tx: Option<Sender<VoipEvent>>,
) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host
        .input_devices()
        .ok()
        .and_then(|mut devs| devs.find(|d| d.name().ok().as_deref() == Some(selected_input)))
        .or_else(|| host.default_input_device())
        .ok_or_else(|| "No audio input device available".to_string())?;

    let config = device
        .default_input_config()
        .map_err(|e| format!("Input config error: {}", e))?;
    let channels = config.channels() as usize;
    let in_rate = config.sample_rate().0;
    let fmt = config.sample_format();
    let stream_cfg: cpal::StreamConfig = config.into();

    const CAPTURE_CHUNK_FRAMES: usize = 2048;
    let mut resampler = LinearResampler::new(in_rate, OPUS_SAMPLE_RATE as u32);
    // Pre-allocate scratch buffers with ample headroom so the real-time capture
    // callback never allocates on the heap during audio processing.
    let resampled_cap = ((CAPTURE_CHUNK_FRAMES as u64 * OPUS_SAMPLE_RATE as u64)
        / (in_rate.max(8_000) as u64)
        + 64) as usize;
    let mut frame_accum: Vec<f32> = Vec::with_capacity(OPUS_FRAME_SAMPLES * 4 + resampled_cap);
    let mut resampled_scratch: Vec<f32> = Vec::with_capacity(resampled_cap);
    let mut mono_scratch: Vec<f32> = Vec::with_capacity(CAPTURE_CHUNK_FRAMES);
    let mut was_transmitting = false;
    let mut vad_last_voice: Option<Instant> = None;

    let mut handle_mono = move |mono: &[f32]| {
        let gain = (controls.input_gain_pct.load(Ordering::Relaxed).min(100) as f32) / 100.0;
        resampled_scratch.clear();
        resampler.process(mono, &mut resampled_scratch);

        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f32;
        for s in &mut resampled_scratch {
            *s = (*s * gain).clamp(-1.0, 1.0);
            peak = peak.max(s.abs());
            sum_sq += (*s) * (*s);
        }
        let rms = if resampled_scratch.is_empty() {
            0.0
        } else {
            (sum_sq / resampled_scratch.len() as f32).sqrt()
        };
        controls.mic_peak_bits.store(peak.to_bits(), Ordering::Relaxed);

        let tx_mode = controls.tx_mode.load(Ordering::Relaxed);
        let gate_open = match tx_mode {
            TX_MODE_OPEN_MIC => true,
            TX_MODE_VAD => {
                let thresh = f32::from_bits(controls.vad_threshold_bits.load(Ordering::Relaxed));
                if rms >= thresh {
                    vad_last_voice = Some(Instant::now());
                    true
                } else {
                    vad_last_voice
                        .map(|t| t.elapsed() <= Duration::from_millis(VAD_HANGOVER_MS))
                        .unwrap_or(false)
                }
            }
            _ => controls.ptt_active.load(Ordering::Relaxed),
        };
        controls.vad_active.store(gate_open, Ordering::Relaxed);

        let can_tx = gate_open
            && !controls.self_mute.load(Ordering::Relaxed)
            && !controls.self_deaf.load(Ordering::Relaxed);

        if let Some(ref tx) = audio_tx {
            if can_tx {
                was_transmitting = true;
                // Only extend within pre-allocated capacity to avoid RT heap allocation
                let avail = frame_accum.capacity().saturating_sub(frame_accum.len());
                let take = resampled_scratch.len().min(avail);
                frame_accum.extend_from_slice(&resampled_scratch[..take]);
                while frame_accum.len() >= OPUS_FRAME_SAMPLES {
                    let mut frame = [0.0f32; OPUS_FRAME_SAMPLES];
                    frame.copy_from_slice(&frame_accum[..OPUS_FRAME_SAMPLES]);
                    let rem = frame_accum.len() - OPUS_FRAME_SAMPLES;
                    frame_accum.copy_within(OPUS_FRAME_SAMPLES.., 0);
                    frame_accum.truncate(rem);
                    let _ = tx.try_send(OutboundAudioMsg::Frame(frame));
                }
            } else if was_transmitting {
                was_transmitting = false;
                frame_accum.clear();
                let _ = tx.try_send(OutboundAudioMsg::Terminator);
            } else {
                frame_accum.clear();
            }
        }
    };

    let err_tx = ev_tx.clone();
    let err_cb = move |err: cpal::StreamError| {
        if let Some(ref tx) = err_tx {
            let _ = tx.try_send(VoipEvent::AudioError(format!("Mic stream error: {}", err)));
        }
    };

    let stream = match fmt {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &stream_cfg,
            move |data: &[f32], _| {
                let ch = channels.max(1);
                for sub in data.chunks(CAPTURE_CHUNK_FRAMES * ch) {
                    mono_scratch.clear();
                    for frame in sub.chunks(ch) {
                        let sum: f32 = frame.iter().copied().sum();
                        mono_scratch.push(sum / ch as f32);
                    }
                    handle_mono(&mono_scratch);
                }
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &stream_cfg,
            move |data: &[i16], _| {
                let ch = channels.max(1);
                for sub in data.chunks(CAPTURE_CHUNK_FRAMES * ch) {
                    mono_scratch.clear();
                    for frame in sub.chunks(ch) {
                        let sum: f32 = frame.iter().map(|&s| s as f32 / 32768.0).sum();
                        mono_scratch.push(sum / ch as f32);
                    }
                    handle_mono(&mono_scratch);
                }
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &stream_cfg,
            move |data: &[u16], _| {
                let ch = channels.max(1);
                for sub in data.chunks(CAPTURE_CHUNK_FRAMES * ch) {
                    mono_scratch.clear();
                    for frame in sub.chunks(ch) {
                        let sum: f32 = frame.iter().map(|&s| (s as f32 / 32768.0) - 1.0).sum();
                        mono_scratch.push(sum / ch as f32);
                    }
                    handle_mono(&mono_scratch);
                }
            },
            err_cb,
            None,
        ),
        other => return Err(format!("Unsupported input sample format: {:?}", other)),
    };

    let st = stream.map_err(|e| format!("Mic stream open failed: {}", e))?;
    st.play()
        .map_err(|e| format!("Mic stream start failed: {}", e))?;
    Ok(st)
}

fn spawn_playback_stream(
    selected_output: &str,
    controls: Arc<AudioControls>,
    playback_ring: Arc<SpscAudioRing>,
    ev_tx: Option<Sender<VoipEvent>>,
) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host
        .output_devices()
        .ok()
        .and_then(|mut devs| devs.find(|d| d.name().ok().as_deref() == Some(selected_output)))
        .or_else(|| host.default_output_device())
        .ok_or_else(|| "No audio output device available".to_string())?;

    let config = device
        .default_output_config()
        .map_err(|e| format!("Output config error: {}", e))?;
    let channels = config.channels() as usize;
    let out_rate = config.sample_rate().0;
    let fmt = config.sample_format();
    let stream_cfg: cpal::StreamConfig = config.into();

    controls
        .output_sample_rate
        .store(out_rate, Ordering::Release);
    playback_ring.request_clear();

    let err_tx = ev_tx.clone();
    let err_cb = move |err: cpal::StreamError| {
        if let Some(ref tx) = err_tx {
            let _ = tx.try_send(VoipEvent::AudioError(format!("Speaker stream error: {}", err)));
        }
    };

    let stream = match fmt {
        cpal::SampleFormat::F32 => device.build_output_stream(
            &stream_cfg,
            move |data: &mut [f32], _| {
                let ch = channels.max(1);
                let frames = data.len() / ch;
                if controls.self_deaf.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    // Drain buffered audio so stale voice doesn't play when undeafening
                    for _ in 0..frames {
                        let _ = playback_ring.pop();
                    }
                    controls.spk_peak_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                    return;
                }
                let gain = (controls.output_gain_pct.load(Ordering::Relaxed).min(100) as f32) / 100.0;
                let mut peak = 0.0f32;
                for i in 0..frames {
                    let s = (playback_ring.pop().unwrap_or(0.0) * gain).clamp(-1.0, 1.0);
                    peak = peak.max(s.abs());
                    let base = i * ch;
                    for c in 0..ch {
                        if base + c < data.len() {
                            data[base + c] = s;
                        }
                    }
                }
                controls.spk_peak_bits.store(peak.to_bits(), Ordering::Relaxed);
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            &stream_cfg,
            move |data: &mut [i16], _| {
                let ch = channels.max(1);
                let frames = data.len() / ch;
                if controls.self_deaf.load(Ordering::Relaxed) {
                    data.fill(0);
                    for _ in 0..frames {
                        let _ = playback_ring.pop();
                    }
                    controls.spk_peak_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                    return;
                }
                let gain = (controls.output_gain_pct.load(Ordering::Relaxed).min(100) as f32) / 100.0;
                let mut peak = 0.0f32;
                for i in 0..frames {
                    let s = (playback_ring.pop().unwrap_or(0.0) * gain).clamp(-1.0, 1.0);
                    peak = peak.max(s.abs());
                    let sample_i16 = (s * 32767.0).clamp(-32768.0, 32767.0) as i16;
                    let base = i * ch;
                    for c in 0..ch {
                        if base + c < data.len() {
                            data[base + c] = sample_i16;
                        }
                    }
                }
                controls.spk_peak_bits.store(peak.to_bits(), Ordering::Relaxed);
            },
            err_cb,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_output_stream(
            &stream_cfg,
            move |data: &mut [u16], _| {
                let ch = channels.max(1);
                let frames = data.len() / ch;
                if controls.self_deaf.load(Ordering::Relaxed) {
                    data.fill(32768);
                    for _ in 0..frames {
                        let _ = playback_ring.pop();
                    }
                    controls.spk_peak_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
                    return;
                }
                let gain = (controls.output_gain_pct.load(Ordering::Relaxed).min(100) as f32) / 100.0;
                let mut peak = 0.0f32;
                for i in 0..frames {
                    let s = (playback_ring.pop().unwrap_or(0.0) * gain).clamp(-1.0, 1.0);
                    peak = peak.max(s.abs());
                    let sample_u16 = ((s + 1.0) * 32767.5).clamp(0.0, 65535.0) as u16;
                    let base = i * ch;
                    for c in 0..ch {
                        if base + c < data.len() {
                            data[base + c] = sample_u16;
                        }
                    }
                }
                controls.spk_peak_bits.store(peak.to_bits(), Ordering::Relaxed);
            },
            err_cb,
            None,
        ),
        other => return Err(format!("Unsupported output sample format: {:?}", other)),
    };

    let st = stream.map_err(|e| format!("Speaker stream open failed: {}", e))?;
    st.play()
        .map_err(|e| format!("Speaker stream start failed: {}", e))?;
    Ok(st)
}

// ============================================================================
// VoipService
// ============================================================================

pub struct VoipService {
    pub state: VoipConnectionState,
    pub channels: BTreeMap<u32, MumbleChannel>,
    pub users: BTreeMap<u32, MumbleUser>,
    pub self_session: Option<u32>,
    pub current_channel_id: u32,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub ptt_active: bool,
    pub tx_mode: VoipTxMode,
    pub vad_threshold: f32,
    pub is_transmitting: bool,
    pub last_audio_error: Option<String>,
    pub input_devices: Vec<String>,
    pub output_devices: Vec<String>,
    pub selected_input: String,
    pub selected_output: String,
    pub input_volume_pct: u32,
    pub output_volume_pct: u32,
    pub mic_level: f32,
    pub inbound_level: f32,
    pub text_messages: VecDeque<MumbleTextMsg>,
    pub logs: VecDeque<String>,
    cmd_tx: Option<Sender<VoipCommand>>,
    ev_tx: Option<Sender<VoipEvent>>,
    ev_rx: Option<Receiver<VoipEvent>>,
    audio_tx: Option<Sender<OutboundAudioMsg>>,
    controls: Arc<AudioControls>,
    playback_ring: Arc<SpscAudioRing>,
    _mic_stream: Option<cpal::Stream>,
    _spk_stream: Option<cpal::Stream>,
    own_username: String,
    devices_loaded: bool,
}

impl Default for VoipService {
    fn default() -> Self {
        Self::new()
    }
}

impl VoipService {
    /// Creates a lightweight `VoipService` without probing OS audio drivers on cold boot.
    /// Audio devices are enumerated lazily on first VOIP tab open or `connect()`.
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
            logs: VecDeque::with_capacity(200),
            cmd_tx: None,
            ev_tx: None,
            ev_rx: None,
            audio_tx: None,
            controls: Arc::new(AudioControls::new()),
            playback_ring: Arc::new(SpscAudioRing::new(PLAYBACK_RING_CAPACITY)),
            _mic_stream: None,
            _spk_stream: None,
            own_username: String::new(),
            devices_loaded: false,
        }
    }

    /// Lazily enumerate OS audio devices once (avoids blocking cold boot on WASAPI/COM).
    pub fn ensure_audio_devices_loaded(&mut self) {
        if !self.devices_loaded {
            self.refresh_audio_devices();
        }
    }

    pub fn refresh_audio_devices(&mut self) {
        let (inputs, outputs) = list_audio_devices();
        if self.selected_input == "System Default" {
            if let Some(first) = inputs.first() {
                self.selected_input = first.clone();
            }
        }
        if self.selected_output == "System Default" {
            if let Some(first) = outputs.first() {
                self.selected_output = first.clone();
            }
        }
        self.input_devices = inputs;
        self.output_devices = outputs;
        self.devices_loaded = true;
    }

    pub fn set_ptt_active(&mut self, active: bool) {
        self.ptt_active = active;
        self.controls.ptt_active.store(active, Ordering::Relaxed);
    }

    /// Configure voice transmission mode (`Ptt`, `Vad`, `OpenMic`) and RMS VAD threshold.
    pub fn set_tx_mode(&mut self, mode: VoipTxMode, vad_threshold: f32) {
        self.tx_mode = mode;
        self.vad_threshold = vad_threshold.clamp(0.005, 0.5);
        self.controls
            .tx_mode
            .store(tx_mode_to_u8(mode), Ordering::Relaxed);
        self.controls
            .vad_threshold_bits
            .store(self.vad_threshold.to_bits(), Ordering::Relaxed);
    }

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

    pub fn restart_audio_streams(&mut self) {
        self.last_audio_error = None;
        let mut errs = Vec::new();
        match spawn_capture_stream(
            &self.selected_input,
            self.controls.clone(),
            self.audio_tx.clone(),
            self.ev_tx.clone(),
        ) {
            Ok(st) => self._mic_stream = Some(st),
            Err(e) => {
                self._mic_stream = None;
                errs.push(e);
            }
        }
        match spawn_playback_stream(
            &self.selected_output,
            self.controls.clone(),
            self.playback_ring.clone(),
            self.ev_tx.clone(),
        ) {
            Ok(st) => self._spk_stream = Some(st),
            Err(e) => {
                self._spk_stream = None;
                errs.push(e);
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
            self.logs
                .push_front(format!("[{}] Audio warning: {}", Utc::now().format("%H:%M:%S"), msg));
            while self.logs.len() > 150 {
                self.logs.pop_back();
            }
        }
    }

    pub fn connect(
        &mut self,
        host: String,
        port: u16,
        username: String,
        password: String,
        auto_channel: String,
        allow_self_signed: bool,
    ) {
        self.connect_with_tokens(
            host,
            port,
            username,
            password,
            Vec::new(),
            auto_channel,
            allow_self_signed,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn connect_with_tokens(
        &mut self,
        host: String,
        port: u16,
        username: String,
        mut password: String,
        mut tokens: Vec<String>,
        auto_channel: String,
        allow_self_signed: bool,
    ) {
        self.disconnect();
        let (cmd_tx, cmd_rx) = unbounded();
        let (ev_tx, ev_rx) = unbounded();
        let (audio_tx, audio_rx) = bounded::<OutboundAudioMsg>(16);
        self.cmd_tx = Some(cmd_tx);
        self.ev_tx = Some(ev_tx.clone());
        self.ev_rx = Some(ev_rx);
        self.audio_tx = Some(audio_tx);
        self.own_username = username.clone();
        self.state = VoipConnectionState::Connecting;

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

        // Fresh SPSC ring buffer per session guarantees strictly single-producer /
        // single-consumer ownership even if a previous session thread is still winding down.
        self.playback_ring = Arc::new(SpscAudioRing::new(PLAYBACK_RING_CAPACITY));
        self.ensure_audio_devices_loaded();
        self.restart_audio_streams();

        let controls = self.controls.clone();
        let playback_ring = self.playback_ring.clone();

        thread::spawn(move || {
            let res = run_mumble_session(
                &host,
                port,
                &username,
                &password,
                &tokens,
                &auto_channel,
                allow_self_signed,
                &cmd_rx,
                &audio_rx,
                &ev_tx,
                &controls,
                &playback_ring,
            );
            // Zeroize ephemeral password and access tokens immediately on exit
            unsafe {
                for b in password.as_bytes_mut() {
                    std::ptr::write_volatile(b, 0);
                }
                for tok in &mut tokens {
                    for b in tok.as_bytes_mut() {
                        std::ptr::write_volatile(b, 0);
                    }
                    tok.clear();
                }
            }
            password.clear();
            tokens.clear();

            playback_ring.request_clear();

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
        self.ev_tx = None;
        self.audio_tx = None;
        self._mic_stream = None;
        self._spk_stream = None;
        self.controls.ptt_active.store(false, Ordering::Relaxed);
        self.controls.vad_active.store(false, Ordering::Relaxed);
        self.ptt_active = false;
        self.is_transmitting = false;
        self.mic_level = 0.0;
        self.inbound_level = 0.0;
        self.playback_ring.request_clear();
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

    pub fn join_channel_by_path(&mut self, path: &str) -> bool {
        if let Some(ch_id) = resolve_channel_path(&self.channels, path) {
            self.join_channel(ch_id);
            true
        } else {
            false
        }
    }

    pub fn set_mute_deaf(&mut self, mute: bool, deaf: bool) {
        self.self_mute = mute || deaf;
        self.self_deaf = deaf;
        self.controls
            .self_mute
            .store(self.self_mute, Ordering::Relaxed);
        self.controls
            .self_deaf
            .store(self.self_deaf, Ordering::Relaxed);
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(VoipCommand::SetMuteDeaf {
                mute: self.self_mute,
                deaf: self.self_deaf,
            });
        }
    }

    pub fn send_channel_text(&mut self, body: &str) {
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(VoipCommand::SendChannelText {
                channel_id: self.current_channel_id,
                body: trimmed.to_string(),
            });
            let sender = if self.own_username.is_empty() {
                "You".to_string()
            } else {
                self.own_username.clone()
            };
            self.text_messages.push_front(MumbleTextMsg {
                timestamp: Utc::now().format("%H:%M:%S").to_string(),
                sender,
                body: trimmed.to_string(),
                is_self: true,
            });
            while self.text_messages.len() > 300 {
                self.text_messages.pop_back();
            }
        }
    }

    pub fn poll(&mut self) {
        let raw_mic = f32::from_bits(self.controls.mic_peak_bits.load(Ordering::Relaxed));
        self.mic_level = (self.mic_level * 0.65 + raw_mic * 0.35).clamp(0.0, 1.0);
        let raw_spk = f32::from_bits(self.controls.spk_peak_bits.load(Ordering::Relaxed));
        self.inbound_level = (self.inbound_level * 0.65 + raw_spk * 0.35).clamp(0.0, 1.0);
        self.is_transmitting = self.controls.vad_active.load(Ordering::Relaxed)
            && !self.self_mute
            && !self.self_deaf;

        let Some(ref rx) = self.ev_rx else {
            return;
        };
        while let Ok(ev) = rx.try_recv() {
            match ev {
                VoipEvent::StateChanged(st) => self.state = st,
                VoipEvent::ChannelUpdated(ch) => {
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
                } => {
                    let entry = self.users.entry(session).or_insert_with(|| MumbleUser {
                        session,
                        name: name.clone().unwrap_or_else(|| format!("Pilot#{}", session)),
                        channel_id: channel_id.unwrap_or(0),
                        self_mute: false,
                        self_deaf: false,
                        mute: false,
                        deaf: false,
                        is_speaking: false,
                    });
                    if let Some(n) = name {
                        if !n.is_empty() {
                            entry.name = n;
                        }
                    }
                    if let Some(cid) = channel_id {
                        entry.channel_id = cid;
                        if Some(session) == self.self_session {
                            self.current_channel_id = cid;
                        }
                    }
                    if let Some(v) = self_mute {
                        entry.self_mute = v;
                    }
                    if let Some(v) = self_deaf {
                        entry.self_deaf = v;
                    }
                    if let Some(v) = mute {
                        entry.mute = v;
                    }
                    if let Some(v) = deaf {
                        entry.deaf = v;
                    }
                }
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
                VoipEvent::TextReceived(msg) => {
                    self.text_messages.push_front(msg);
                    while self.text_messages.len() > 300 {
                        self.text_messages.pop_back();
                    }
                }
                VoipEvent::AudioError(err) => {
                    self.last_audio_error = Some(err.clone());
                    self.logs
                        .push_front(format!("[{}] Audio error: {}", Utc::now().format("%H:%M:%S"), err));
                    while self.logs.len() > 150 {
                        self.logs.pop_back();
                    }
                }
                VoipEvent::Log(line) => {
                    self.logs
                        .push_front(format!("[{}] {}", Utc::now().format("%H:%M:%S"), line));
                    while self.logs.len() > 150 {
                        self.logs.pop_back();
                    }
                }
            }
        }
    }
}

// ============================================================================
// Mumble Session Thread (TLS Control + Pure-Rust Opus UDPTunnel Audio)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn run_mumble_session(
    host: &str,
    port: u16,
    username: &str,
    password: &str,
    tokens: &[String],
    auto_channel: &str,
    allow_self_signed: bool,
    cmd_rx: &Receiver<VoipCommand>,
    audio_rx: &Receiver<OutboundAudioMsg>,
    ev_tx: &Sender<VoipEvent>,
    controls: &Arc<AudioControls>,
    playback_ring: &Arc<SpscAudioRing>,
) -> Result<(), String> {
    let _ = ev_tx.send(VoipEvent::Log(format!(
        "Connecting to Mumble {}:{}...",
        host, port
    )));

    let tcp = connect_tcp_with_timeout(host, port, TCP_CONNECT_TIMEOUT)?;
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(10))).ok();

    let connector = TlsConnector::builder()
        .danger_accept_invalid_certs(allow_self_signed)
        .build()
        .map_err(|e| {
            let msg = format!("TLS init failed: {}", e);
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::VoipTlsError,
                "run_mumble_session",
                &msg,
            );
            msg
        })?;
    let mut tls = connector
        .connect(host, tcp)
        .map_err(|e| {
            let msg = format!("Mumble TLS handshake failed: {}", e);
            crate::core::error_handler::log_diagnostic_error(
                crate::core::error_handler::AuraErrorCode::VoipTlsError,
                "run_mumble_session",
                &msg,
            );
            msg
        })?;

    // Initialize pure-Rust Opus encoder (48 kHz mono VOIP)
    let mut opus_encoder = OpusEncoder::new(OPUS_SAMPLE_RATE as i32, 1, Application::Voip)
        .map_err(|e| format!("Opus encoder init failed: {:?}", e))?;
    opus_encoder.bitrate_bps = OPUS_BITRATE_BPS;

    // Per-speaker pure-Rust Opus decoders & network-thread mixer (never locked by RT audio)
    let mut decoders: HashMap<u32, OpusDecoder> = HashMap::new();
    let mut current_out_rate = controls.output_sample_rate.load(Ordering::Acquire).max(8_000);
    let mut mixer = PlaybackMixer::new(current_out_rate);
    let mut mix_scratch: Vec<f32> = Vec::with_capacity(2048);
    let mut decode_buf = vec![0.0f32; OPUS_MAX_DECODE_SAMPLES];
    let mut encode_buf = [0u8; 1500];
    let mut tx_sequence: u64 = 0;
    let mut frame_reader = MumbleFrameReader::new();

    // Local shadow maps for auto-join path resolution and sender name lookup
    let mut channels: BTreeMap<u32, MumbleChannel> = BTreeMap::new();
    let mut user_names: HashMap<u32, String> = HashMap::new();
    let mut speaking_timers: HashMap<u32, Instant> = HashMap::new();

    // 1. Send Version (1.4.0 => (1<<16)|(4<<8)|0)
    let mut ver_pb = Vec::new();
    pb_write_field_varint(&mut ver_pb, 1, (1 << 16) | (4 << 8));
    pb_write_field_bytes(&mut ver_pb, 2, b"A.U.R.A. Standard 1.0");
    pb_write_field_bytes(&mut ver_pb, 3, std::env::consts::OS.as_bytes());
    send_mumble_packet(&mut tls, MSG_VERSION, &ver_pb)?;

    // 2. Send Authenticate (advertising Opus support + optional ACL access tokens)
    let auth_pb = encode_authenticate_payload(username, password, tokens);
    send_mumble_packet(&mut tls, MSG_AUTHENTICATE, &auth_pb)?;

    // Stay in Authenticating until the server confirms with MSG_SERVER_SYNC
    let _ = ev_tx.send(VoipEvent::StateChanged(VoipConnectionState::Authenticating));
    let _ = ev_tx.send(VoipEvent::Log(format!(
        "Authenticating to {} as {} (awaiting ServerSync)...",
        host, username
    )));

    // Low 10 ms read timeout keeps outbound 20 ms voice frames low-latency
    tls.get_ref()
        .set_read_timeout(Some(Duration::from_millis(10)))
        .ok();
    let mut last_ping = Instant::now();
    let auth_started = Instant::now();
    let mut synced = false;
    let mut self_session: u32 = 0;

    loop {
        if !synced && auth_started.elapsed() > HANDSHAKE_TIMEOUT {
            return Err("Mumble authentication timed out waiting for ServerSync (30s)".to_string());
        }
        // Periodic Mumble Ping (every 15s)
        if last_ping.elapsed() >= Duration::from_secs(15) {
            last_ping = Instant::now();
            let mut ping_pb = Vec::new();
            pb_write_field_varint(&mut ping_pb, 1, Utc::now().timestamp() as u64);
            let _ = send_mumble_packet(&mut tls, MSG_PING, &ping_pb);
        }

        // Expire speaking indicators after 3 seconds of silence
        let expired: Vec<u32> = speaking_timers
            .iter()
            .filter(|(_, ts)| ts.elapsed() > SPEAKING_TIMEOUT)
            .map(|(&s, _)| s)
            .collect();
        for sess in expired {
            speaking_timers.remove(&sess);
            let _ = ev_tx.send(VoipEvent::UserSpeaking {
                session: sess,
                speaking: false,
            });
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

        // Encode and transmit outbound 48 kHz mono Opus frames over UDPTunnel
        while let Ok(msg) = audio_rx.try_recv() {
            match msg {
                OutboundAudioMsg::Frame(pcm) => {
                    if let Ok(encoded_len) =
                        opus_encoder.encode(&pcm, OPUS_FRAME_SAMPLES, &mut encode_buf)
                    {
                        let pkt = encode_mumble_opus_packet(
                            tx_sequence,
                            &encode_buf[..encoded_len],
                            false,
                        );
                        tx_sequence = tx_sequence.wrapping_add(2); // 20 ms = 2 x 10 ms ticks
                        if let Err(e) = send_mumble_packet(&mut tls, MSG_UDP_TUNNEL, &pkt) {
                            return Err(format!("Voice send failed: {}", e));
                        }
                    }
                }
                OutboundAudioMsg::Terminator => {
                    let pkt = encode_mumble_opus_packet(tx_sequence, &[], true);
                    tx_sequence = tx_sequence.wrapping_add(2);
                    let _ = send_mumble_packet(&mut tls, MSG_UDP_TUNNEL, &pkt);
                }
            }
        }

        // Track dynamic output device sample-rate changes from cpal stream restarts
        let target_out_rate = controls.output_sample_rate.load(Ordering::Acquire).max(8_000);
        if target_out_rate != current_out_rate {
            current_out_rate = target_out_rate;
            mixer.set_output_rate(current_out_rate);
        }

        // Flush mixed audio into the lock-free SPSC playback ring buffer
        if mixer.has_pending_audio() && playback_ring.len() < (current_out_rate as usize / 10) {
            let chunk = ((current_out_rate as usize) / 50).clamp(256, 2048); // ~20 ms at out_rate
            mixer.pull_mixed(chunk, 1.0, &mut mix_scratch);
            playback_ring.push_slice(&mix_scratch);
        }

        // Incrementally read Mumble 6-byte header + payload (preserves partial bytes on timeout)
        match frame_reader.poll_frame(&mut tls)? {
            Some((msg_type, payload)) => {
                // Fast path: inbound voice packet (MSG_UDP_TUNNEL = 1)
                if msg_type == MSG_UDP_TUNNEL {
                    if let Some(pkt) = decode_mumble_opus_packet(&payload) {
                        if pkt.is_terminator && pkt.opus_payload.is_empty() {
                            if speaking_timers.remove(&pkt.session).is_some() {
                                let _ = ev_tx.send(VoipEvent::UserSpeaking {
                                    session: pkt.session,
                                    speaking: false,
                                });
                            }
                            continue;
                        }

                        let was_speaking = speaking_timers.contains_key(&pkt.session);
                        speaking_timers.insert(pkt.session, Instant::now());
                        if !was_speaking {
                            let _ = ev_tx.send(VoipEvent::UserSpeaking {
                                session: pkt.session,
                                speaking: true,
                            });
                        }

                        if !controls.self_deaf.load(Ordering::Relaxed)
                            && !pkt.opus_payload.is_empty()
                        {
                            let dec = decoders.entry(pkt.session).or_insert_with(|| {
                                OpusDecoder::new(OPUS_SAMPLE_RATE as i32, 1)
                                    .expect("48 kHz mono OpusDecoder init")
                            });
                            if let Ok(decoded_n) = dec.decode(
                                &pkt.opus_payload,
                                OPUS_MAX_DECODE_SAMPLES,
                                &mut decode_buf,
                            ) {
                                if decoded_n > 0 {
                                    mixer.push_speaker_pcm(pkt.session, &decode_buf[..decoded_n]);
                                    if playback_ring.len() < (current_out_rate as usize / 10) {
                                        let chunk = ((current_out_rate as usize) / 50).clamp(256, 2048);
                                        mixer.pull_mixed(chunk, 1.0, &mut mix_scratch);
                                        playback_ring.push_slice(&mix_scratch);
                                    }
                                }
                            }
                        }

                        if pkt.is_terminator {
                            if speaking_timers.remove(&pkt.session).is_some() {
                                let _ = ev_tx.send(VoipEvent::UserSpeaking {
                                    session: pkt.session,
                                    speaking: false,
                                });
                            }
                        }
                    }
                    continue;
                }

                let fields = pb_parse_fields(&payload);
                match msg_type {
                    MSG_REJECT => {
                        let mut reason = String::new();
                        for (f, _, b, _) in fields {
                            if f == 2 {
                                reason = String::from_utf8_lossy(&b).into_owned();
                            }
                        }
                        let msg = if reason.is_empty() {
                            "Server rejected authentication".to_string()
                        } else {
                            format!("Rejected: {}", reason)
                        };
                        crate::core::error_handler::log_diagnostic_error(
                            crate::core::error_handler::AuraErrorCode::VoipAuthRejected,
                            "run_mumble_session",
                            &msg,
                        );
                        return Err(msg);
                    }
                    MSG_SERVER_SYNC => {
                        for (f, _, _, v) in fields {
                            if f == 1 {
                                self_session = v as u32;
                                let _ = ev_tx.send(VoipEvent::SelfSession(self_session));
                            }
                        }
                        if !synced {
                            synced = true;
                            let _ = ev_tx.send(VoipEvent::StateChanged(VoipConnectionState::Connected));
                            let _ = ev_tx.send(VoipEvent::Log(format!(
                                "Synced to {} as {} (48 kHz Pure-Rust Opus)",
                                host, username
                            )));
                        }
                        // Auto-join requested channel path once synced
                        if !auto_channel.trim().is_empty() {
                            if let Some(target_id) = resolve_channel_path(&channels, auto_channel) {
                                let mut pb = Vec::new();
                                pb_write_field_varint(&mut pb, 1, self_session as u64);
                                pb_write_field_varint(&mut pb, 5, target_id as u64);
                                let _ = send_mumble_packet(&mut tls, MSG_USER_STATE, &pb);
                                let _ = ev_tx.send(VoipEvent::Log(format!(
                                    "Auto-joined channel '{}'",
                                    auto_channel.trim()
                                )));
                            }
                        }
                    }
                    MSG_CHANNEL_STATE => {
                        let mut id = 0u32;
                        let mut parent = None;
                        let mut name = String::new();
                        let mut description = String::new();
                        for (f, _, b, v) in fields {
                            match f {
                                1 => id = v as u32,
                                2 => parent = Some(v as u32),
                                3 => name = String::from_utf8_lossy(&b).into_owned(),
                                6 => description = String::from_utf8_lossy(&b).into_owned(),
                                _ => {}
                            }
                        }
                        let ch = MumbleChannel {
                            id,
                            parent_id: parent,
                            name,
                            description,
                        };
                        channels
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
                        let _ = ev_tx.send(VoipEvent::ChannelUpdated(ch));
                    }
                    MSG_CHANNEL_REMOVE => {
                        for (f, _, _, v) in fields {
                            if f == 1 {
                                let cid = v as u32;
                                channels.remove(&cid);
                                let _ = ev_tx.send(VoipEvent::ChannelRemoved(cid));
                            }
                        }
                    }
                    MSG_USER_STATE => {
                        let mut session = 0u32;
                        let mut name: Option<String> = None;
                        let mut channel_id: Option<u32> = None;
                        let mut mute: Option<bool> = None;
                        let mut deaf: Option<bool> = None;
                        let mut self_mute: Option<bool> = None;
                        let mut self_deaf: Option<bool> = None;
                        for (f, _, b, v) in fields {
                            match f {
                                1 => session = v as u32,
                                3 => name = Some(String::from_utf8_lossy(&b).into_owned()),
                                5 => channel_id = Some(v as u32),
                                6 => mute = Some(v != 0),
                                7 => deaf = Some(v != 0),
                                9 => self_mute = Some(v != 0),
                                10 => self_deaf = Some(v != 0),
                                _ => {}
                            }
                        }
                        if let Some(ref n) = name {
                            if !n.is_empty() {
                                user_names.insert(session, n.clone());
                            }
                        }
                        let _ = ev_tx.send(VoipEvent::UserPatched {
                            session,
                            name,
                            channel_id,
                            self_mute,
                            self_deaf,
                            mute,
                            deaf,
                        });
                    }
                    MSG_USER_REMOVE => {
                        for (f, _, _, v) in fields {
                            if f == 1 {
                                let sess = v as u32;
                                user_names.remove(&sess);
                                decoders.remove(&sess);
                                speaking_timers.remove(&sess);
                                mixer.remove_speaker(sess);
                                let _ = ev_tx.send(VoipEvent::UserRemoved(sess));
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
                        let sender = user_names
                            .get(&actor)
                            .cloned()
                            .unwrap_or_else(|| format!("Pilot#{}", actor));
                        let _ = ev_tx.send(VoipEvent::TextReceived(MumbleTextMsg {
                            timestamp: Utc::now().format("%H:%M:%S").to_string(),
                            sender,
                            body: msg,
                            is_self: actor == self_session,
                        }));
                    }
                    _ => {}
                }
            }
            None => {}
        }
    }
}
