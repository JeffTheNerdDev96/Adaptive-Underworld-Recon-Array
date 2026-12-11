// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Alliance XMPP / Jabber Tactical Messaging & Broadcast Ping Receiver (Pure Rust):
// - RFC 6120/6121 TCP + STARTTLS / Direct TLS (native-tls), SASL PLAIN,
//   Resource Binding, Session Establishment, proactive XEP-0199 keepalive pings,
//   and automatic exponential-backoff reconnect on transient drops
// - Full stanza dispatcher: <message>, <presence>, <iq> (Ping Pong, XEP-0092
//   Software Version, XEP-0030 Disco Info & MUC Directory, XEP-0048 Bookmarks,
//   RFC 6121 Roster & authorized roster push validation)
// - Real-time MUC broadcast channel monitoring (XEP-0045) & direct messages
// - Structured alliance broadcast ping extraction (FC, Doctrine, Staging, Comms, PAP)
//   and urgency classification (STAND DOWN, CTA, STRATOP, FORMUP, INTEL, NORMAL)
// - OPSEC: Credentials exist strictly in volatile memory and are wiped on
//   disconnect. Never written to disk or config files.

//! Pure-Rust RFC 6120/6121 XMPP alliance chat client with mandatory TLS/STARTTLS, SASL PLAIN, MUC rooms, roster/bookmarks, and EVE fleet broadcast ping parsing.

use crate::core::error_handler::{AuraErrorCode, log_diagnostic_error};
use crate::core::xml_parser::{self, XmlElement, XmlError};
use crate::subsystems::voip_mumble::connect_tcp_with_timeout;
use base64::Engine;
use chrono::Utc;
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};
use native_tls::TlsConnector;
use regex::Regex;
use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

const MAX_HANDSHAKE_BUFFER: usize = 256 * 1024;
const MAX_RECV_BUFFER: usize = 1024 * 1024;
const ACCUM_SHRINK_THRESHOLD: usize = 16 * 1024;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const PING_LIVENESS_TIMEOUT: Duration = Duration::from_secs(45);
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_READ_SLICE: Duration = Duration::from_millis(500);
const XMPP_CHANNEL_CAP: usize = 512;
const MAX_XMPP_ROSTER: usize = 2_000;
const MAX_XMPP_BOOKMARKS: usize = 200;
const MAX_XMPP_JOINED_ROOMS: usize = 200;
const MAX_XMPP_DIRECTORY: usize = 500;
const MAX_XMPP_MESSAGES: usize = 500;
const MAX_XMPP_LOGS: usize = 150;

/// Tactical urgency tier assigned to an incoming XMPP message or fleet broadcast ping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingUrgency {
    /// Routine chat message with no tactical urgency keywords.
    Normal,
    /// Intel alert (hostiles, cynos, spikes, camps, or roams).
    Intel,
    /// Standard fleet formup or doctrine ping.
    Formup,
    /// Strategic operation or structure timer ping.
    StratOp,
    /// Call-to-arms / maximum-numbers emergency ping.
    Cta,
    /// Fleet stand-down or cancelled operation notice.
    StandDown,
}

impl PingUrgency {
    /// Return the uppercase display label for this urgency tier.
    pub fn as_str(&self) -> &'static str {
        match self {
            PingUrgency::Normal => "NORMAL",
            PingUrgency::Intel => "INTEL",
            PingUrgency::Formup => "FORMUP",
            PingUrgency::StratOp => "STRATOP",
            PingUrgency::Cta => "CTA",
            PingUrgency::StandDown => "STAND DOWN",
        }
    }
}

/// Structured tactical metadata extracted from an alliance or fleet broadcast ping.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BroadcastPing {
    /// Uppercase staging or formup system name, if present.
    pub staging_system: String,
    /// Normalized fleet doctrine / hull composition, if present.
    pub doctrine: String,
    /// Fleet commander name, if present and not a placeholder.
    pub fc_name: String,
    /// Mumble or voice comms channel, if present.
    pub mumble_channel: String,
    /// PAP link or fatigue classification, if present.
    pub pap_link: String,
    /// Urgency tier detected for this broadcast.
    pub urgency: Option<PingUrgency>,
}

/// A received or locally echoed XMPP chat or MUC message.
#[derive(Debug, Clone)]
pub struct XmppMessage {
    /// UTC `HH:MM:SS` timestamp when the message was recorded.
    pub timestamp: String,
    /// Room bare JID (for MUC) or peer bare JID (for direct messages).
    pub room_or_peer: String,
    /// Sender nickname (MUC) or local-part username (DM).
    pub sender: String,
    /// Plain-text message body.
    pub body: String,
    /// Classified tactical urgency level.
    pub urgency: PingUrgency,
    /// `true` if this message came from a MUC groupchat room.
    pub is_muc: bool,
    /// `true` if this message was authored by the local pilot.
    pub is_self: bool,
    /// Optional parsed broadcast ping fields when the message is a fleet broadcast.
    pub broadcast: Option<BroadcastPing>,
}

/// A roster contact or direct-message peer tracked by [`XmppService`].
#[derive(Debug, Clone)]
pub struct XmppRosterContact {
    /// Bare JID (`user@domain`) of the contact.
    pub jid: String,
    /// Display name from the roster or JID local-part fallback.
    pub name: String,
    /// Roster group name (e.g. `"Pilots"` or `"Direct Messages"`).
    pub group: String,
    /// Current presence status (`"available"`, `"away"`, `"offline"`, etc.).
    pub presence: String,
    /// `true` if the contact has been engaged in a direct chat session.
    pub is_direct_chat: bool,
}

/// Metadata for a Multi-User Chat (MUC) room from bookmarks or server directory discovery.
#[derive(Debug, Clone)]
pub struct XmppMucRoom {
    /// Bare room JID (`room@conference.domain`).
    pub jid: String,
    /// Human-readable room name or JID local-part fallback.
    pub name: String,
    /// `true` if the room was discovered via XEP-0048 private bookmarks.
    pub is_bookmarked: bool,
    /// `true` if the room was discovered via XEP-0030 `disco#items`.
    pub is_directory: bool,
}

/// Lifecycle state of the XMPP client connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmppConnectionState {
    /// No active connection or worker thread.
    Disconnected,
    /// Opening TCP/TLS transport or waiting to reconnect.
    Connecting,
    /// Performing SASL PLAIN authentication and resource binding.
    Authenticating,
    /// Authenticated and actively exchanging XMPP stanzas.
    Connected,
    /// Terminated due to a fatal configuration, TLS, or authentication error.
    Error(String),
}

/// Outbound commands sent from the UI/service thread to the XMPP worker thread.
pub enum XmppCommand {
    /// Join a MUC room with the given nickname.
    JoinRoom {
        /// Bare JID of the MUC room to join.
        room_jid: String,
        /// Desired nickname (falls back to default nick when blank).
        nick: String,
    },
    /// Leave a MUC room with the given nickname.
    LeaveRoom {
        /// Bare JID of the MUC room to leave.
        room_jid: String,
        /// Nickname used in the room (falls back to default nick when blank).
        nick: String,
    },
    /// Query the conference host for available MUC rooms via XEP-0030 `disco#items`.
    RefreshDirectory {
        /// Conference service JID (e.g. `conference.example.com`).
        conference_host: String,
    },
    /// Send a chat or MUC groupchat message.
    SendMessage {
        /// Destination room or peer JID.
        to: String,
        /// Message text body.
        body: String,
        /// `true` for MUC `groupchat`, `false` for direct `chat`.
        is_muc: bool,
    },
    /// Gracefully close the XML stream and terminate the worker thread.
    Disconnect,
}

/// Inbound events emitted by the XMPP worker thread to [`XmppService`].
pub enum XmppEvent {
    /// Connection lifecycle state changed.
    StateChanged(XmppConnectionState),
    /// A new MUC or direct message was received.
    MessageReceived(XmppMessage),
    /// The client sent a join presence for a MUC room.
    RoomJoined(String),
    /// A roster item or direct-chat contact was added or updated.
    RosterUpdated(XmppRosterContact),
    /// A contact's presence status changed.
    PresenceUpdated {
        /// Bare JID whose presence changed.
        bare_jid: String,
        /// New presence string (`"available"`, `"offline"`, etc.).
        presence: String,
    },
    /// A bookmarked MUC room was discovered via XEP-0048.
    BookmarkDiscovered(XmppMucRoom),
    /// A batch of MUC directory rooms was discovered via XEP-0030.
    DirectoryDiscovered(Vec<XmppMucRoom>),
    /// Diagnostic or status log line from the XMPP worker.
    SystemLog(String),
}

struct PingRegexes {
    header: Regex,
    stand_down: Regex,
    cta: Regex,
    strat: Regex,
    formup: Regex,
    intel: Regex,
    fc: Regex,
    doctrine: Regex,
    location: Regex,
    pap: Regex,
    mumble: Regex,
}

static PING_RE: OnceLock<PingRegexes> = OnceLock::new();

/// Lazily compile and return the static regular expressions used for ping classification and parsing.
fn ping_regexes() -> &'static PingRegexes {
    PING_RE.get_or_init(|| PingRegexes {
        header: Regex::new(
            r"(?i)(?:\*\*\*+\s*(?:alliance|coalition|corp|fleet)\s*(?:broadcast|ping)\s*\*\*\*+|^\s*(?:alliance|corp|fleet)\s*ping:|~~~+\s*(?:this was a\s*)?(?:coord\s*)?broadcast\b)",
        )
        .expect("valid static regex"),
        stand_down: Regex::new(r"(?i)\b(?:stand\s*down|standdown|cancelled|disperse|op\s*over)\b")
            .expect("valid static regex"),
        cta: Regex::new(
            r"(?i)\b(?:cta|call to arms|max dudes|max numbers|all hands|red pen|red alert|emergency)\b",
        )
        .expect("valid static regex"),
        strat: Regex::new(
            r"(?i)\b(?:stratop|strat op|strategic(?:\s*op)?|objective|timer|hull timer|armor timer|ihub|keepstar|node war)\b",
        )
        .expect("valid static regex"),
        formup: Regex::new(
            r"(?i)\b(?:formup|form up|forming|fleet up|x up|pap|doctrine|staging|forumup)\b",
        )
        .expect("valid static regex"),
        intel: Regex::new(r"(?i)\b(?:intel|hostile|cyno|spike|neutral|camp|roam)\b")
            .expect("valid static regex"),
        fc: Regex::new(
            r"(?i)(?:fc(?:\s*name)?|fleet\s*commander(?:\s*name)?|commander)\s*[:\-/]\s*([^\n\r]+)",
        )
        .expect("valid static regex"),
        doctrine: Regex::new(r"(?i)(?:doctrine|ships?|comp|bring)\s*:\s*([^\n\r]+)")
            .expect("valid static regex"),
        location: Regex::new(
            r"(?i)(?:formup(?:\s*location)?|forumup(?:\s*location)?|loc(?:ation)?|staging(?:\s*system)?|stage|dest(?:ination)?|target(?:\s*system)?|system|move\s*to)\s*[:\-/]\s*([A-Za-z0-9\- ]+)",
        )
        .expect("valid static regex"),
        pap: Regex::new(
            r"(?i)(?:pap(?:\s*type)?|fatigue|link)\s*:\s*(https?://[^\s]+|[A-Za-z0-9\- ]+)",
        )
        .expect("valid static regex"),
        mumble: Regex::new(r"(?i)(?:comms?|mumble|ts3?|voice)\s*:\s*([^\n\r]+)")
            .expect("valid static regex"),
    })
}

/// Classify the tactical urgency tier of an XMPP message body.
pub fn classify_ping_urgency(body: &str) -> PingUrgency {
    let re = ping_regexes();
    if re.stand_down.is_match(body) {
        PingUrgency::StandDown
    } else if re.cta.is_match(body) {
        PingUrgency::Cta
    } else if re.strat.is_match(body) {
        PingUrgency::StratOp
    } else if re.formup.is_match(body) {
        PingUrgency::Formup
    } else if re.intel.is_match(body) {
        PingUrgency::Intel
    } else {
        PingUrgency::Normal
    }
}

/// Extract the first capture group from `regex` in `body`, trimmed to a `String`.
fn extract_trimmed_capture(regex: &Regex, body: &str) -> String {
    regex
        .captures(body)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default()
}

/// Extract and sanitize the Fleet Commander name from a broadcast body.
fn extract_fc_name(re: &PingRegexes, body: &str) -> String {
    re.fc
        .captures(body)
        .and_then(|c| c.get(1))
        .map(|m| {
            m.as_str()
                .split(['|', '(', '[', '\n', '\r'])
                .next()
                .unwrap_or("")
                .trim()
                .to_string()
        })
        .filter(|s| {
            !s.is_empty() && !matches!(s.to_ascii_lowercase().as_str(), "unknown" | "n/a" | "none")
        })
        .unwrap_or_default()
}

/// Extract and uppercase the staging system token from a broadcast body.
fn extract_staging_system(re: &PingRegexes, body: &str) -> String {
    re.location
        .captures(body)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().split_whitespace().next())
        .map(|tok| {
            tok.trim_matches(|c| matches!(c, '(' | ')' | ',' | '.'))
                .to_ascii_uppercase()
        })
        .unwrap_or_default()
}

/// Extract the doctrine field and normalize recognized EVE hull names via the offline SDE.
fn extract_and_normalize_doctrine(re: &PingRegexes, body: &str) -> String {
    let raw_doctrine = extract_trimmed_capture(&re.doctrine, body);
    if raw_doctrine.is_empty() {
        return raw_doctrine;
    }
    let ships = crate::core::eve_data::ships_data();
    let mut normalized_hulls: Vec<String> = Vec::new();
    for part in raw_doctrine.split(['/', ',', '+', '&']) {
        let p = part.trim();
        if let Some((canon, _)) = ships.lookup_ship(p) {
            normalized_hulls.push(canon.to_string());
        } else if !p.is_empty() {
            normalized_hulls.push(p.to_string());
        }
    }
    if normalized_hulls.is_empty() {
        raw_doctrine
    } else {
        normalized_hulls.join(" / ")
    }
}

/// Single-pass urgency classification + structured New Eden alliance broadcast ping parsing.
pub fn classify_and_parse_ping(body: &str) -> (PingUrgency, Option<BroadcastPing>) {
    let re = ping_regexes();
    let urgency = classify_ping_urgency(body);
    let is_broadcast = matches!(
        urgency,
        PingUrgency::StandDown | PingUrgency::Cta | PingUrgency::StratOp | PingUrgency::Formup
    ) || re.header.is_match(body);
    if !is_broadcast {
        return (urgency, None);
    }

    let ping = BroadcastPing {
        staging_system: extract_staging_system(re, body),
        doctrine: extract_and_normalize_doctrine(re, body),
        fc_name: extract_fc_name(re, body),
        mumble_channel: extract_trimmed_capture(&re.mumble, body),
        pap_link: extract_trimmed_capture(&re.pap, body),
        urgency: Some(urgency),
    };
    (urgency, Some(ping))
}

/// Parse structured New Eden alliance broadcast pings (FC, doctrine, staging, comms, PAP).
pub fn parse_broadcast_ping(body: &str) -> Option<BroadcastPing> {
    classify_and_parse_ping(body).1
}

/// Single-pass XML text/attribute escaping.
pub fn xml_escape(s: &str) -> String {
    if !s
        .bytes()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut last = 0usize;
    for (i, b) in s.bytes().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&apos;",
            _ => continue,
        };
        out.push_str(&s[last..i]);
        out.push_str(esc);
        last = i + 1;
    }
    out.push_str(&s[last..]);
    out
}

/// Incremental UTF-8 stream decoder that buffers incomplete trailing multi-byte
/// UTF-8 sequences across TCP `read()` boundaries instead of corrupting them
/// with U+FFFD replacement characters.
#[derive(Debug, Default)]
pub struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Utf8StreamDecoder {
    /// Create a new empty incremental UTF-8 stream decoder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Decode an incoming byte chunk into `out`, buffering any trailing incomplete UTF-8 sequence.
    pub fn decode_chunk(&mut self, bytes: &[u8], out: &mut String) {
        if bytes.is_empty() && self.pending.is_empty() {
            return;
        }
        if self.pending.is_empty() {
            if self.decode_fast_path(bytes, out) {
                return;
            }
        } else {
            self.pending.extend_from_slice(bytes);
        }
        self.drain_pending(out);
        if self.pending.is_empty() && self.pending.capacity() > 4096 {
            self.pending.shrink_to(4096);
        }
    }

    /// Zero-copy fast path when no trailing partial bytes are buffered; returns `true` if fully handled.
    fn decode_fast_path(&mut self, bytes: &[u8], out: &mut String) -> bool {
        match std::str::from_utf8(bytes) {
            Ok(valid) => {
                out.push_str(valid);
                true
            }
            Err(e) => {
                let valid_up_to = e.valid_up_to();
                if valid_up_to > 0
                    && let Ok(prefix) = std::str::from_utf8(&bytes[..valid_up_to])
                {
                    out.push_str(prefix);
                }
                match e.error_len() {
                    None => {
                        self.pending.extend_from_slice(&bytes[valid_up_to..]);
                        true
                    }
                    Some(invalid_len) => {
                        out.push('\u{FFFD}');
                        self.pending
                            .extend_from_slice(&bytes[valid_up_to + invalid_len..]);
                        self.pending.is_empty()
                    }
                }
            }
        }
    }

    /// Decode and drain buffered bytes in `self.pending` until empty or an incomplete trailing sequence remains.
    fn drain_pending(&mut self, out: &mut String) {
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(e) => {
                    let valid_up_to = e.valid_up_to();
                    if valid_up_to > 0
                        && let Ok(prefix) = std::str::from_utf8(&self.pending[..valid_up_to])
                    {
                        out.push_str(prefix);
                    }
                    match e.error_len() {
                        None => {
                            // Incomplete multi-byte sequence at chunk boundary; keep trailing bytes.
                            self.pending.drain(..valid_up_to);
                            break;
                        }
                        Some(invalid_len) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..valid_up_to + invalid_len);
                        }
                    }
                }
            }
        }
    }
}

/// Reject XML stanzas containing DOCTYPE or ENTITY declarations (XXE hardening).
pub fn contains_forbidden_xml_decl(xml: &str) -> bool {
    xml_parser::contains_forbidden_dtd(xml)
}

/// Depth-counted `<message ...>...</message>` extractor backed by the hardened
/// streaming XML parser in `crate::core::xml_parser` (respects quotes, CDATA,
/// comments, namespaces, XXE rejection, and nested Carbons/MAM `<message>`).
pub fn extract_next_message_stanza(accum: &mut String) -> Option<String> {
    loop {
        match xml_parser::extract_next_stanza(accum) {
            Ok(Some(stanza)) => {
                if let Ok(elem) = xml_parser::parse_xml_element(&stanza)
                    && elem.local_name() == "message"
                {
                    return Some(stanza);
                }
            }
            Ok(None) | Err(_) => return None,
        }
    }
}

/// Extract the next earliest complete top-level XMPP stanza (`<message>`, `<presence>`, or `<iq>`)
/// using the hardened streaming XML parser in `crate::core::xml_parser`.
pub fn extract_next_stanza(accum: &mut String) -> Option<(String, String)> {
    loop {
        match xml_parser::extract_next_stanza(accum) {
            Ok(Some(stanza)) => {
                if let Ok(elem) = xml_parser::parse_xml_element(&stanza) {
                    let local = elem.local_name();
                    if matches!(local, "message" | "presence" | "iq") {
                        return Some((local.to_string(), stanza));
                    }
                }
            }
            Ok(None) | Err(_) => return None,
        }
    }
}

/// RFC 6121 §2.1.6: Validate that an incoming roster push IQ `set` comes only
/// from an empty `from` attribute or the client's own bare JID.
pub fn is_authorized_roster_push(stanza: &str, own_bare_jid: &str) -> bool {
    let Ok(elem) = xml_parser::parse_xml_element(stanza) else {
        return false;
    };
    let from = elem.attr("from").unwrap_or("").trim();
    is_authorized_roster_from(from, own_bare_jid)
}

/// Check whether a parsed `from` attribute value is authorized for an RFC 6121 roster push.
fn is_authorized_roster_from(from: &str, own_bare_jid: &str) -> bool {
    let from_bare = from.split('/').next().unwrap_or("").trim();
    from_bare.is_empty() || from_bare.eq_ignore_ascii_case(own_bare_jid.trim())
}

/// Extract inner text of `<tag>...</tag>` or `<tag attr='...'>...</tag>` using
/// the hardened DOM parser (handles CDATA, comments, namespaces, and entity unescaping).
pub fn extract_xml_tag_body(xml: &str, tag: &str) -> Option<String> {
    let root = xml_parser::parse_xml_element(xml).ok()?;
    let target = if root.local_name() == tag {
        &root
    } else {
        root.find_descendant(tag)?
    };
    let text = target.all_text();
    if text.is_empty() && target.children.is_empty() {
        return None;
    }
    Some(text)
}

/// Write all bytes to a stream and flush immediately.
fn tls_write_and_flush<W: Write>(stream: &mut W, data: &[u8]) -> std::io::Result<()> {
    stream.write_all(data)?;
    stream.flush()
}

/// Shared receive buffer and incremental UTF-8 decoder for an XMPP stream.
#[derive(Default)]
struct StreamBuffer {
    accum: String,
    utf8_dec: Utf8StreamDecoder,
}

/// Command channel and deferred-command queue used during blocking handshake steps.
struct HandshakeChannel<'a> {
    cmd_rx: &'a Receiver<XmppCommand>,
    pending_cmds: &'a mut Vec<XmppCommand>,
}

/// Drain non-disconnect commands into `pending_cmds` and abort immediately on disconnect.
fn poll_handshake_commands(ch: &mut HandshakeChannel<'_>) -> Result<(), SessionOutcome> {
    match ch.cmd_rx.try_recv() {
        Ok(XmppCommand::Disconnect) | Err(TryRecvError::Disconnected) => {
            Err(SessionOutcome::CleanDisconnect)
        }
        Ok(other) => {
            ch.pending_cmds.push(other);
            Ok(())
        }
        Err(TryRecvError::Empty) => Ok(()),
    }
}

/// Compute the byte offset immediately after a matched XML opening/self-closing/closing tag.
fn find_tag_match_end(accum: &str, pos: usize, pat: &str) -> Option<usize> {
    if pat.starts_with("</") || pat.ends_with("/>") || pat.ends_with('>') {
        return Some(pos + pat.len());
    }
    let gt = pos + accum[pos..].find('>')?;
    if accum[..=gt].ends_with("/>") {
        return Some(gt + 1);
    }
    let Some(tag_name) = pat.strip_prefix('<') else {
        return Some(gt + 1);
    };
    let close_pat = format!("</{}>", tag_name);
    if let Some(rel_close) = accum[gt + 1..].find(&close_pat) {
        return Some(gt + 1 + rel_close + close_pat.len());
    }
    if matches!(tag_name, "starttls" | "mechanisms" | "bind") {
        return Some(gt + 1);
    }
    None
}

/// Find the end byte index of the first handshake pattern present in `accum`.
fn find_handshake_match_end(accum: &str, patterns: &[&str]) -> Option<usize> {
    for &pat in patterns {
        if let Some(pos) = accum.find(pat)
            && let Some(end) = find_tag_match_end(accum, pos, pat)
        {
            return Some(end);
        }
    }
    None
}

/// Read a single chunk during XMPP stream negotiation, checking for XXE declarations and buffer caps.
fn read_handshake_chunk<R: Read>(
    stream: &mut R,
    sbuf: &mut StreamBuffer,
    buf: &mut [u8; 4096],
) -> Result<(), SessionOutcome> {
    match stream.read(buf) {
        Ok(0) => Err(SessionOutcome::TransientError(
            "Server closed connection during handshake".to_string(),
        )),
        Ok(n) => {
            let prev_len = sbuf.accum.len();
            sbuf.utf8_dec.decode_chunk(&buf[..n], &mut sbuf.accum);
            let mut check_start = prev_len.saturating_sub(9);
            while check_start > 0 && !sbuf.accum.is_char_boundary(check_start) {
                check_start -= 1;
            }
            if contains_forbidden_xml_decl(&sbuf.accum[check_start..]) {
                return Err(SessionOutcome::TransientError(
                    "Rejected XML DOCTYPE/ENTITY declaration from server".to_string(),
                ));
            }
            if sbuf.accum.len() > MAX_HANDSHAKE_BUFFER {
                return Err(SessionOutcome::TransientError(
                    "XMPP handshake buffer exceeded cap".to_string(),
                ));
            }
            Ok(())
        }
        Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(()),
        Err(e) if e.kind() == ErrorKind::WouldBlock => {
            thread::sleep(Duration::from_millis(10));
            Ok(())
        }
        Err(e) => Err(SessionOutcome::TransientError(format!(
            "Handshake read error: {}",
            e
        ))),
    }
}

/// Read from `stream` into `sbuf` until any pattern in `patterns` matches or `timeout` elapses.
fn read_until_any<R: Read>(
    stream: &mut R,
    sbuf: &mut StreamBuffer,
    ch: &mut HandshakeChannel<'_>,
    patterns: &[&str],
    timeout: Duration,
) -> Result<String, SessionOutcome> {
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 4096];

    if !sbuf.accum.is_empty() && contains_forbidden_xml_decl(&sbuf.accum) {
        return Err(SessionOutcome::TransientError(
            "Rejected XML DOCTYPE/ENTITY declaration from server".to_string(),
        ));
    }

    loop {
        poll_handshake_commands(ch)?;
        if let Some(end) = find_handshake_match_end(&sbuf.accum, patterns) {
            let matched = sbuf.accum[..end].to_string();
            sbuf.accum.drain(..end);
            return Ok(matched);
        }
        if Instant::now() >= deadline {
            break;
        }
        read_handshake_chunk(stream, sbuf, &mut buf)?;
    }

    Err(SessionOutcome::TransientError(format!(
        "XMPP handshake timed out waiting for {:?} (received: {})",
        patterns,
        sbuf.accum.chars().take(120).collect::<String>()
    )))
}

/// Determine whether a `native_tls::Error` reflects a transient network/socket failure rather than a fatal TLS error.
fn is_transient_tls_error(err: &native_tls::Error) -> bool {
    let mut source = std::error::Error::source(err);
    while let Some(src) = source {
        if let Some(io_err) = src.downcast_ref::<std::io::Error>() {
            return matches!(
                io_err.kind(),
                ErrorKind::WouldBlock
                    | ErrorKind::TimedOut
                    | ErrorKind::Interrupted
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::UnexpectedEof
                    | ErrorKind::BrokenPipe
                    | ErrorKind::NotConnected
            );
        }
        source = src.source();
    }
    let lower = err.to_string().to_ascii_lowercase();
    lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("would block")
        || lower.contains("connection reset")
        || lower.contains("unexpected eof")
        || lower.contains("broken pipe")
        || lower.contains("aborted")
}

/// Perform a `native_tls` handshake with a 10-second deadline while honoring disconnect commands.
fn tls_handshake_with_cancel(
    connector: &TlsConnector,
    domain: &str,
    tcp: std::net::TcpStream,
    ch: &mut HandshakeChannel<'_>,
    label: &str,
) -> Result<native_tls::TlsStream<std::net::TcpStream>, SessionOutcome> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut res = connector.connect(domain, tcp);
    loop {
        match res {
            Ok(tls) => return Ok(tls),
            Err(native_tls::HandshakeError::WouldBlock(mid)) => {
                poll_handshake_commands(ch)?;
                if Instant::now() >= deadline {
                    return Err(SessionOutcome::TransientError(format!(
                        "{} timed out",
                        label
                    )));
                }
                thread::sleep(Duration::from_millis(10));
                res = mid.handshake();
            }
            Err(native_tls::HandshakeError::Failure(e)) => {
                let msg = format!("{}: {}", label, e);
                log_diagnostic_error(AuraErrorCode::XmppTlsError, "xmpp_connect_and_auth", &msg);
                if is_transient_tls_error(&e) {
                    return Err(SessionOutcome::TransientError(msg));
                }
                return Err(SessionOutcome::FatalError(msg));
            }
        }
    }
}

/// Recursively check whether `elem` or any descendant carries an `xmlns` attribute equal to `ns`.
fn elem_has_xmlns(elem: &XmlElement, ns: &str) -> bool {
    if elem.attr("xmlns") == Some(ns) {
        return true;
    }
    elem.children.iter().any(|c| elem_has_xmlns(c, ns))
}

// ============================================================================
// Pure XMPP Stanza Builders
// ============================================================================

/// Resolve a room nickname, falling back to `eff_default_nick` when blank.
fn effective_nick<'a>(nick: &'a str, eff_default_nick: &'a str) -> &'a str {
    let trimmed = nick.trim();
    if trimmed.is_empty() {
        eff_default_nick
    } else {
        trimmed
    }
}

/// Build an RFC 6120 client XML stream opening header for `domain`.
fn build_stream_open(domain: &str) -> String {
    format!(
        "<?xml version='1.0'?><stream:stream to='{}' xmlns='jabber:client' xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>",
        xml_escape(domain)
    )
}

/// Build an RFC 6120 SASL PLAIN `<auth>` stanza inside a `Zeroizing` buffer so credentials are wiped on drop.
fn build_sasl_plain_stanza(user: &str, password: &Zeroizing<String>) -> Zeroizing<Vec<u8>> {
    let raw_len = 1 + user.len() + 1 + password.len();
    let mut auth_plain = Zeroizing::new(Vec::with_capacity(raw_len));
    auth_plain.push(0);
    auth_plain.extend_from_slice(user.as_bytes());
    auth_plain.push(0);
    auth_plain.extend_from_slice(password.as_bytes());

    let b64_len = base64::encoded_len(auth_plain.len(), true).unwrap_or(raw_len * 2 + 4);
    let prefix = b"<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>";
    let suffix = b"</auth>";
    let mut auth_stanza = Zeroizing::new(Vec::with_capacity(prefix.len() + b64_len + suffix.len()));
    auth_stanza.extend_from_slice(prefix);
    let start = auth_stanza.len();
    auth_stanza.resize(start + b64_len, 0);
    let written = base64::engine::general_purpose::STANDARD
        .encode_slice(&auth_plain[..], &mut auth_stanza[start..])
        .unwrap_or(0);
    auth_stanza.truncate(start + written);
    auth_stanza.extend_from_slice(suffix);
    drop(auth_plain);
    auth_stanza
}

/// Build an RFC 6120 resource-bind IQ stanza, defaulting blank resources to `"AURA-Standard"`.
fn build_bind_iq(resource: &str) -> String {
    let bind_res = if resource.trim().is_empty() {
        "AURA-Standard"
    } else {
        resource.trim()
    };
    format!(
        "<iq type='set' id='aura_bind'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>{}</resource></bind></iq>",
        xml_escape(bind_res)
    )
}

/// Build the post-bind initialization stanzas (session, presence, roster, bookmarks, MUC directory).
fn build_post_auth_init_stanzas(domain: &str) -> String {
    let muc_host = format!("conference.{}", domain);
    format!(
        "<iq type='set' id='aura_sess'><session xmlns='urn:ietf:params:xml:ns:xmpp-session'/></iq>\
         <presence><show>available</show><status>A.U.R.A. Online</status><priority>1</priority></presence>\
         <iq type='get' id='roster_init'><query xmlns='jabber:iq:roster'/></iq>\
         <iq type='get' id='bm_init'><query xmlns='jabber:iq:private'><storage xmlns='storage:bookmarks'/></query></iq>\
         <iq to='{}' type='get' id='disco_muc'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>",
        xml_escape(&muc_host)
    )
}

/// Build an XEP-0045 MUC room join presence stanza.
fn build_muc_join_stanza(room_jid: &str, nick: &str) -> String {
    format!(
        "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
        xml_escape(room_jid),
        xml_escape(nick)
    )
}

/// Build an XEP-0045 MUC room leave presence stanza.
fn build_muc_leave_stanza(room_jid: &str, nick: &str) -> String {
    format!(
        "<presence to='{}/{}' type='unavailable'/>",
        xml_escape(room_jid),
        xml_escape(nick)
    )
}

/// Build an XEP-0030 `disco#items` IQ query for a conference host.
fn build_disco_items_iq(conference_host: &str) -> String {
    format!(
        "<iq to='{}' type='get' id='disco_muc'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>",
        xml_escape(conference_host)
    )
}

/// Build a `chat` or `groupchat` `<message>` stanza.
fn build_chat_message_stanza(to: &str, body: &str, is_muc: bool) -> String {
    let mtype = if is_muc { "groupchat" } else { "chat" };
    format!(
        "<message to='{}' type='{}'><body>{}</body></message>",
        xml_escape(to),
        mtype,
        xml_escape(body)
    )
}

/// Build an XEP-0199 keepalive ping IQ stanza.
fn build_keepalive_ping_iq(domain: &str, ping_seq: u64) -> String {
    format!(
        " <iq type='get' to='{}' id='aura_ping_{}'><ping xmlns='urn:xmpp:ping'/></iq>",
        xml_escape(domain),
        ping_seq
    )
}

// ============================================================================
// XmppService
// ============================================================================

/// High-level XMPP client service managing the background worker thread, rooms, roster, and messages.
pub struct XmppService {
    /// Current connection lifecycle state.
    pub state: XmppConnectionState,
    /// Ring buffer of recent messages (newest first), capped at `MAX_XMPP_MESSAGES`.
    pub messages: VecDeque<XmppMessage>,
    /// Monotonic count of all messages received or echoed during this service's lifetime.
    pub total_messages_received: u64,
    /// Bare JIDs of MUC rooms currently joined.
    pub joined_rooms: Vec<String>,
    /// Bookmarked MUC rooms keyed by bare JID.
    pub bookmarked_rooms: BTreeMap<String, XmppMucRoom>,
    /// Server directory MUC rooms keyed by bare JID.
    pub directory_rooms: BTreeMap<String, XmppMucRoom>,
    /// Roster contacts and direct-message peers keyed by bare JID.
    pub roster: BTreeMap<String, XmppRosterContact>,
    /// Ring buffer of recent worker diagnostic logs (newest first).
    pub logs: VecDeque<String>,
    cmd_tx: Option<Sender<XmppCommand>>,
    ev_rx: Option<Receiver<XmppEvent>>,
    own_jid: String,
    own_domain: String,
    resource: String,
    default_nick: String,
    revision: u64,
    repaint_cb: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for XmppService {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for XmppService {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Connection parameters for initiating an XMPP client session.
pub struct XmppConnectParams {
    /// Full or bare Jabber ID (`user@domain`).
    pub jid: String,
    /// Account password (zeroized immediately after handoff to the worker thread).
    pub password: String,
    /// Optional explicit hostname override instead of the JID domain.
    pub host_override: String,
    /// Target TCP port (typically `5222` for STARTTLS or `5223` for Direct TLS).
    pub port: u16,
    /// Force Direct TLS instead of STARTTLS negotiation.
    pub direct_tls: bool,
    /// Allow self-signed or untrusted TLS certificates when connecting.
    pub allow_self_signed: bool,
    /// List of MUC room JIDs to join automatically upon connecting.
    pub auto_rooms: Vec<String>,
}

struct XmppSessionConfig<'a> {
    params: &'a XmppConnectParams,
    password: &'a Zeroizing<String>,
    resource: &'a str,
    default_nick: &'a str,
}

#[derive(Clone, Copy)]
struct XmppEventEmitter<'a> {
    ev_tx: &'a Sender<XmppEvent>,
    repaint_cb: Option<&'a Arc<dyn Fn() + Send + Sync>>,
}

impl XmppEventEmitter<'_> {
    /// Emit an event to the service channel and trigger the UI repaint callback if registered.
    fn emit(&self, ev: XmppEvent, critical: bool) {
        let sent = if critical {
            self.ev_tx
                .send_timeout(ev, Duration::from_millis(25))
                .is_ok()
        } else {
            self.ev_tx.try_send(ev).is_ok()
        };
        if sent && let Some(cb) = self.repaint_cb {
            cb();
        }
    }
}

struct XmppSessionCtx<'a> {
    user: &'a str,
    eff_default_nick: &'a str,
    bound_bare_jid: &'a str,
}

impl XmppService {
    /// Create a new disconnected [`XmppService`] with default identity and empty state.
    pub fn new() -> Self {
        Self {
            state: XmppConnectionState::Disconnected,
            messages: VecDeque::with_capacity(MAX_XMPP_MESSAGES),
            total_messages_received: 0,
            joined_rooms: Vec::new(),
            bookmarked_rooms: BTreeMap::new(),
            directory_rooms: BTreeMap::new(),
            roster: BTreeMap::new(),
            logs: VecDeque::with_capacity(MAX_XMPP_LOGS),
            cmd_tx: None,
            ev_rx: None,
            own_jid: String::new(),
            own_domain: String::new(),
            resource: "AURA-Standard".to_string(),
            default_nick: String::new(),
            revision: 0,
            repaint_cb: None,
        }
    }

    /// Return the monotonic state revision counter incremented on UI-visible updates.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Register a callback invoked whenever the background worker emits a new event.
    pub fn set_repaint_callback(&mut self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.repaint_cb = Some(cb);
    }

    /// Prepend a message to the bounded history buffer and bump counters.
    pub fn push_message(&mut self, msg: XmppMessage) {
        self.messages.push_front(msg);
        while self.messages.len() > MAX_XMPP_MESSAGES {
            self.messages.pop_back();
        }
        self.total_messages_received = self.total_messages_received.saturating_add(1);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Configure the XMPP resource identifier and default MUC nickname for future sessions.
    pub fn set_client_identity(&mut self, resource: &str, nickname: &str) {
        let r = resource.trim();
        self.resource = if r.is_empty() {
            "AURA-Standard".to_string()
        } else {
            r.to_string()
        };
        self.default_nick = nickname.trim().to_string();
    }

    /// Disconnect any existing session and spawn a background worker thread to connect with `params`.
    pub fn connect(&mut self, mut params: XmppConnectParams) {
        self.disconnect();
        let (cmd_tx, cmd_rx) = bounded(XMPP_CHANNEL_CAP);
        let (ev_tx, ev_rx) = bounded(XMPP_CHANNEL_CAP);
        self.cmd_tx = Some(cmd_tx);
        self.ev_rx = Some(ev_rx);
        self.own_jid = params.jid.clone();
        self.own_domain = params
            .jid
            .split_once('@')
            .map(|(_, d)| d.to_string())
            .unwrap_or_default();
        self.state = XmppConnectionState::Connecting;
        self.revision = self.revision.wrapping_add(1);

        let password = Zeroizing::new(std::mem::take(&mut params.password));
        params.password.zeroize();
        let resource = self.resource.clone();
        let default_nick = self.default_nick.clone();
        let repaint_cb = self.repaint_cb.clone();

        thread::spawn(move || {
            let emitter = XmppEventEmitter {
                ev_tx: &ev_tx,
                repaint_cb: repaint_cb.as_ref(),
            };
            let cfg = XmppSessionConfig {
                params: &params,
                password: &password,
                resource: &resource,
                default_nick: &default_nick,
            };
            let res = run_xmpp_session_loop(&cfg, &cmd_rx, emitter);
            drop(password);

            match res {
                Ok(()) => {
                    emitter.emit(
                        XmppEvent::StateChanged(XmppConnectionState::Disconnected),
                        true,
                    );
                }
                Err(e) => {
                    emitter.emit(XmppEvent::SystemLog(format!("XMPP error: {}", e)), false);
                    emitter.emit(XmppEvent::StateChanged(XmppConnectionState::Error(e)), true);
                }
            }
        });
    }

    /// Signal the worker thread to disconnect and clear transient room/roster state.
    pub fn disconnect(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.try_send(XmppCommand::Disconnect);
        }
        self.ev_rx = None;
        self.state = XmppConnectionState::Disconnected;
        self.joined_rooms.clear();
        self.bookmarked_rooms.clear();
        self.directory_rooms.clear();
        self.roster.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Queue a MUC room join command and record the room in `joined_rooms`.
    pub fn join_room(&mut self, room_jid: &str, nick: &str) {
        let r = room_jid.trim();
        if r.is_empty() {
            return;
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(XmppCommand::JoinRoom {
                room_jid: r.to_string(),
                nick: nick.to_string(),
            });
            if !self
                .joined_rooms
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(r))
                && self.joined_rooms.len() < MAX_XMPP_JOINED_ROOMS
            {
                self.joined_rooms.push(r.to_string());
                self.revision = self.revision.wrapping_add(1);
            }
        }
    }

    /// Remove a MUC room from `joined_rooms` and queue an unavailable presence command.
    pub fn leave_room(&mut self, room_jid: &str, nick: &str) {
        let r = room_jid.trim();
        let prev_len = self.joined_rooms.len();
        self.joined_rooms
            .retain(|existing| !existing.eq_ignore_ascii_case(r));
        if self.joined_rooms.len() != prev_len {
            self.revision = self.revision.wrapping_add(1);
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(XmppCommand::LeaveRoom {
                room_jid: r.to_string(),
                nick: nick.to_string(),
            });
        }
    }

    /// Request a fresh XEP-0030 MUC room directory listing from `conference.<own_domain>`.
    pub fn refresh_directory(&self) {
        if let Some(ref tx) = self.cmd_tx
            && !self.own_domain.is_empty()
        {
            let _ = tx.try_send(XmppCommand::RefreshDirectory {
                conference_host: format!("conference.{}", self.own_domain),
            });
        }
    }

    /// Send a MUC or direct chat message, echoing direct messages locally and registering the peer.
    pub fn send_message(&mut self, to: &str, body: &str, is_muc: bool) {
        let target = to.trim();
        let text = body.trim();
        if target.is_empty() || text.is_empty() {
            return;
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.try_send(XmppCommand::SendMessage {
                to: target.to_string(),
                body: text.to_string(),
                is_muc,
            });
            // Register DM peer in roster and echo DM locally (MUC servers echo groupchats)
            if !is_muc {
                self.record_outbound_dm(target, text);
            }
        }
    }

    /// Record a direct-message peer in the roster and echo the outbound DM into local history.
    fn record_outbound_dm(&mut self, target: &str, text: &str) {
        let bare = target.split('/').next().unwrap_or(target).to_string();
        if self.roster.len() < MAX_XMPP_ROSTER || self.roster.contains_key(&bare) {
            self.roster
                .entry(bare.clone())
                .or_insert_with(|| XmppRosterContact {
                    jid: bare.clone(),
                    name: bare.split('@').next().unwrap_or(&bare).to_string(),
                    group: "Direct Messages".to_string(),
                    presence: "available".to_string(),
                    is_direct_chat: true,
                });
        }
        let sender = self
            .own_jid
            .split('@')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("You")
            .to_string();
        self.push_message(XmppMessage {
            timestamp: Utc::now().format("%H:%M:%S").to_string(),
            room_or_peer: bare,
            sender,
            body: text.to_string(),
            urgency: PingUrgency::Normal,
            is_muc: false,
            is_self: true,
            broadcast: None,
        });
    }

    /// Drain all pending worker events into local service state and return newly received messages.
    pub fn poll(&mut self) -> Vec<XmppMessage> {
        let mut newly_received = Vec::new();
        let Some(rx) = self.ev_rx.take() else {
            return newly_received;
        };
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(ev) => {
                    self.revision = self.revision.wrapping_add(1);
                    self.apply_event(ev, &mut newly_received);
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
        newly_received
    }

    /// Apply a single [`XmppEvent`] from the worker thread to local service state.
    fn apply_event(&mut self, ev: XmppEvent, newly_received: &mut Vec<XmppMessage>) {
        match ev {
            XmppEvent::StateChanged(st) => {
                self.state = st;
            }
            XmppEvent::MessageReceived(msg) => {
                newly_received.push(msg.clone());
                self.push_message(msg);
            }
            XmppEvent::RoomJoined(room) => {
                if !self
                    .joined_rooms
                    .iter()
                    .any(|r| r.eq_ignore_ascii_case(&room))
                    && self.joined_rooms.len() < MAX_XMPP_JOINED_ROOMS
                {
                    self.joined_rooms.push(room);
                }
            }
            XmppEvent::RosterUpdated(contact) => {
                self.apply_roster_update(contact);
            }
            XmppEvent::PresenceUpdated { bare_jid, presence } => {
                if let Some(c) = self.roster.get_mut(&bare_jid) {
                    c.presence = presence;
                }
            }
            XmppEvent::BookmarkDiscovered(room) => {
                if self.bookmarked_rooms.len() < MAX_XMPP_BOOKMARKS
                    || self.bookmarked_rooms.contains_key(&room.jid)
                {
                    self.bookmarked_rooms.insert(room.jid.clone(), room);
                }
            }
            XmppEvent::DirectoryDiscovered(rooms) => {
                self.apply_directory_update(rooms);
            }
            XmppEvent::SystemLog(line) => {
                self.logs
                    .push_front(format!("[{}] {}", Utc::now().format("%H:%M:%S"), line));
                while self.logs.len() > MAX_XMPP_LOGS {
                    self.logs.pop_back();
                }
            }
        }
    }

    /// Merge a roster or direct-chat contact update into `self.roster` within the roster cap.
    fn apply_roster_update(&mut self, contact: XmppRosterContact) {
        if contact.is_direct_chat {
            if let Some(existing) = self.roster.get_mut(&contact.jid) {
                existing.is_direct_chat = true;
                if existing.presence == "offline" || existing.presence.is_empty() {
                    existing.presence = contact.presence;
                }
            } else if self.roster.len() < MAX_XMPP_ROSTER {
                self.roster.insert(contact.jid.clone(), contact);
            }
        } else if let Some(existing) = self.roster.get_mut(&contact.jid) {
            existing.name = contact.name;
            existing.group = contact.group;
        } else if self.roster.len() < MAX_XMPP_ROSTER {
            self.roster.insert(contact.jid.clone(), contact);
        }
    }

    /// Insert discovered MUC directory rooms up to `MAX_XMPP_DIRECTORY`.
    fn apply_directory_update(&mut self, rooms: Vec<XmppMucRoom>) {
        for r in rooms {
            if self.directory_rooms.len() >= MAX_XMPP_DIRECTORY
                && !self.directory_rooms.contains_key(&r.jid)
            {
                break;
            }
            self.directory_rooms.insert(r.jid.clone(), r);
        }
    }
}

// ============================================================================
// XMPP Worker Loop (RFC 6120 / 6121 / XEP-0045 / XEP-0048 / XEP-0030 / XEP-0199)
// ============================================================================

enum SessionOutcome {
    CleanDisconnect,
    FatalError(String),
    TransientError(String),
}

/// Insert or update a `(room_jid, nick)` entry in the worker's joined-room list.
fn upsert_session_room(session_rooms: &mut Vec<(String, String)>, room_jid: &str, nick: &str) {
    if let Some((_, existing_nick)) = session_rooms
        .iter_mut()
        .find(|(rj, _)| rj.eq_ignore_ascii_case(room_jid))
    {
        *existing_nick = nick.to_string();
    } else if session_rooms.len() < MAX_XMPP_JOINED_ROOMS {
        session_rooms.push((room_jid.to_string(), nick.to_string()));
    }
}

/// Apply join/leave commands to the worker's room membership list so reconnects rejoin active rooms.
fn apply_room_cmd_to_state(
    cmd: &XmppCommand,
    session_rooms: &mut Vec<(String, String)>,
    eff_default_nick: &str,
) {
    match cmd {
        XmppCommand::JoinRoom { room_jid, nick } => {
            let eff_nick = effective_nick(nick, eff_default_nick);
            upsert_session_room(session_rooms, room_jid, eff_nick);
        }
        XmppCommand::LeaveRoom { room_jid, .. } => {
            session_rooms.retain(|(rj, _)| !rj.eq_ignore_ascii_case(room_jid));
        }
        _ => {}
    }
}

/// Build the initial list of rooms to auto-join, always including `broadcasts@conference.<domain>`.
fn init_session_rooms(
    auto_rooms: &[String],
    domain: &str,
    eff_default_nick: &str,
) -> Vec<(String, String)> {
    let mut session_rooms = Vec::new();
    for r in auto_rooms {
        let trimmed = r.trim();
        if !trimmed.is_empty() {
            upsert_session_room(&mut session_rooms, trimmed, eff_default_nick);
        }
    }
    let default_bcast = format!("broadcasts@conference.{}", domain);
    upsert_session_room(&mut session_rooms, &default_bcast, eff_default_nick);
    session_rooms
}

/// Sleep for `backoff_secs` while processing disconnect or room-membership commands; returns `false` on disconnect.
fn wait_reconnect_backoff(
    backoff_secs: u64,
    ch: &mut HandshakeChannel<'_>,
    session_rooms: &mut Vec<(String, String)>,
    eff_default_nick: &str,
) -> bool {
    let wait_until = Instant::now() + Duration::from_secs(backoff_secs);
    while Instant::now() < wait_until {
        match ch.cmd_rx.try_recv() {
            Ok(XmppCommand::Disconnect) | Err(TryRecvError::Disconnected) => return false,
            Ok(other) => {
                apply_room_cmd_to_state(&other, session_rooms, eff_default_nick);
                if matches!(
                    other,
                    XmppCommand::JoinRoom { .. } | XmppCommand::LeaveRoom { .. }
                ) {
                    ch.pending_cmds.push(other);
                }
            }
            Err(TryRecvError::Empty) => {}
        }
        thread::sleep(Duration::from_millis(100));
    }
    true
}

/// Outer worker loop that runs XMPP sessions and retries transient drops with exponential backoff.
fn run_xmpp_session_loop(
    cfg: &XmppSessionConfig<'_>,
    cmd_rx: &Receiver<XmppCommand>,
    emitter: XmppEventEmitter<'_>,
) -> Result<(), String> {
    let Some((user, domain)) = cfg.params.jid.split_once('@') else {
        return Err("Invalid JID format (expected user@domain)".to_string());
    };
    let eff_default_nick = effective_nick(cfg.default_nick, user);
    let mut session_rooms = init_session_rooms(&cfg.params.auto_rooms, domain, eff_default_nick);
    let mut backoff_secs = 1u64;
    let mut pending_cmds = Vec::new();

    loop {
        match cmd_rx.try_recv() {
            Ok(XmppCommand::Disconnect) | Err(TryRecvError::Disconnected) => return Ok(()),
            Ok(other) => {
                apply_room_cmd_to_state(&other, &mut session_rooms, eff_default_nick);
                pending_cmds.push(other);
            }
            Err(TryRecvError::Empty) => {}
        }

        let mut was_connected = false;
        let outcome = run_xmpp_single_session(
            cfg,
            cmd_rx,
            emitter,
            &mut session_rooms,
            &mut pending_cmds,
            &mut was_connected,
        );
        match outcome {
            SessionOutcome::CleanDisconnect => return Ok(()),
            SessionOutcome::FatalError(e) => return Err(e),
            SessionOutcome::TransientError(e) => {
                if was_connected {
                    backoff_secs = 1;
                }
                emitter.emit(
                    XmppEvent::SystemLog(format!(
                        "Connection dropped ({}). Reconnecting in {}s...",
                        e, backoff_secs
                    )),
                    false,
                );
                emitter.emit(
                    XmppEvent::StateChanged(XmppConnectionState::Connecting),
                    true,
                );
                let mut ch = HandshakeChannel {
                    cmd_rx,
                    pending_cmds: &mut pending_cmds,
                };
                if !wait_reconnect_backoff(
                    backoff_secs,
                    &mut ch,
                    &mut session_rooms,
                    eff_default_nick,
                ) {
                    return Ok(());
                }
                backoff_secs = (backoff_secs * 2).min(15);
            }
        }
    }
}

struct ConnectSessionResult {
    tls: native_tls::TlsStream<std::net::TcpStream>,
    bound_bare_jid: String,
    sbuf: StreamBuffer,
}

/// Negotiate RFC 6120 STARTTLS over a plaintext TCP stream prior to TLS upgrade.
fn xmpp_negotiate_starttls(
    tcp: &mut std::net::TcpStream,
    stream_open: &str,
    ch: &mut HandshakeChannel<'_>,
) -> Result<(), SessionOutcome> {
    let mut tcp_buf = StreamBuffer::default();
    tls_write_and_flush(tcp, stream_open.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    let initial = read_until_any(
        tcp,
        &mut tcp_buf,
        ch,
        &[
            "</stream:features>",
            "</features>",
            "<stream:features/>",
            "<features/>",
            "<starttls",
        ],
        Duration::from_secs(8),
    )?;
    if !initial.contains("starttls") {
        let msg =
            "Server did not advertise STARTTLS (plaintext login refused for OPSEC)".to_string();
        log_diagnostic_error(AuraErrorCode::XmppTlsError, "xmpp_connect_and_auth", &msg);
        return Err(SessionOutcome::FatalError(msg));
    }
    tls_write_and_flush(tcp, b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>")
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    let proceed = read_until_any(
        tcp,
        &mut tcp_buf,
        ch,
        &["<proceed", "<failure"],
        Duration::from_secs(8),
    )?;
    if !proceed.contains("<proceed") {
        let msg = "STARTTLS rejected by server".to_string();
        log_diagnostic_error(AuraErrorCode::XmppTlsError, "xmpp_connect_and_auth", &msg);
        return Err(SessionOutcome::FatalError(msg));
    }
    Ok(())
}

/// Open the TCP connection and establish mandatory TLS (Direct TLS or STARTTLS).
fn xmpp_open_tls_transport(
    cfg: &XmppSessionConfig<'_>,
    domain: &str,
    stream_open: &str,
    ch: &mut HandshakeChannel<'_>,
    emitter: XmppEventEmitter<'_>,
) -> Result<native_tls::TlsStream<std::net::TcpStream>, SessionOutcome> {
    let host_override = cfg.params.host_override.trim();
    let connect_host = if host_override.is_empty() {
        domain
    } else {
        host_override
    };
    let port = cfg.params.port;
    let use_direct_tls = cfg.params.direct_tls || port == 5223;

    // OPSEC: Do not log full pilot JID
    emitter.emit(
        XmppEvent::SystemLog(format!(
            "Connecting to {}:{} ({})...",
            connect_host,
            port,
            if use_direct_tls {
                "Direct TLS"
            } else {
                "STARTTLS"
            }
        )),
        false,
    );

    let mut tcp = connect_tcp_with_timeout(connect_host, port, TCP_CONNECT_TIMEOUT)
        .map_err(SessionOutcome::TransientError)?;
    tcp.set_read_timeout(Some(HANDSHAKE_READ_SLICE)).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(10))).ok();

    let tls_connector = TlsConnector::builder()
        .danger_accept_invalid_certs(cfg.params.allow_self_signed)
        .build()
        .map_err(|e| {
            let msg = format!("TLS init failed: {}", e);
            log_diagnostic_error(AuraErrorCode::XmppTlsError, "xmpp_connect_and_auth", &msg);
            SessionOutcome::FatalError(msg)
        })?;

    if use_direct_tls {
        tls_handshake_with_cancel(
            &tls_connector,
            domain,
            tcp,
            ch,
            "Direct TLS handshake failed",
        )
    } else {
        xmpp_negotiate_starttls(&mut tcp, stream_open, ch)?;
        tls_handshake_with_cancel(&tls_connector, domain, tcp, ch, "TLS handshake failed")
    }
}

/// Re-open the XML stream over TLS and perform SASL PLAIN authentication.
fn xmpp_authenticate_sasl(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    sbuf: &mut StreamBuffer,
    ch: &mut HandshakeChannel<'_>,
    stream_open: &str,
    user: &str,
    password: &Zeroizing<String>,
) -> Result<(), SessionOutcome> {
    tls_write_and_flush(tls, stream_open.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    read_until_any(
        tls,
        sbuf,
        ch,
        &[
            "</stream:features>",
            "</features>",
            "<stream:features/>",
            "<features/>",
            "<mechanisms",
        ],
        Duration::from_secs(8),
    )?;

    let auth_stanza = build_sasl_plain_stanza(user, password);
    let write_res = tls_write_and_flush(tls, &auth_stanza);
    drop(auth_stanza);
    write_res.map_err(|e| SessionOutcome::TransientError(e.to_string()))?;

    let auth_resp = read_until_any(
        tls,
        sbuf,
        ch,
        &["<success", "<failure"],
        Duration::from_secs(10),
    )?;
    if !auth_resp.contains("<success") {
        let msg = "SASL authentication failed (credentials redacted)".to_string();
        log_diagnostic_error(AuraErrorCode::XmppAuthFailed, "xmpp_connect_and_auth", &msg);
        return Err(SessionOutcome::FatalError(msg));
    }
    Ok(())
}

/// Re-open the post-auth XML stream, bind a resource, and send initial session/presence/discovery stanzas.
fn xmpp_bind_and_init_session(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    sbuf: &mut StreamBuffer,
    ch: &mut HandshakeChannel<'_>,
    cfg: &XmppSessionConfig<'_>,
    domain: &str,
    bare_jid: String,
) -> Result<String, SessionOutcome> {
    let stream_open = build_stream_open(domain);
    tls_write_and_flush(tls, stream_open.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    read_until_any(
        tls,
        sbuf,
        ch,
        &[
            "</stream:features>",
            "</features>",
            "<stream:features/>",
            "<features/>",
            "<bind",
        ],
        Duration::from_secs(8),
    )?;

    let bind_iq = build_bind_iq(cfg.resource);
    tls_write_and_flush(tls, bind_iq.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    let bind_resp = read_until_any(tls, sbuf, ch, &["</iq>"], Duration::from_secs(8))?;
    let bound_bare_jid = extract_xml_tag_body(&bind_resp, "jid")
        .map(|j| j.split('/').next().unwrap_or(&j).to_string())
        .unwrap_or(bare_jid);

    let init_stanzas = build_post_auth_init_stanzas(domain);
    tls_write_and_flush(tls, init_stanzas.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(format!("Post-auth write failed: {}", e)))?;

    Ok(bound_bare_jid)
}

/// Join all configured/active MUC rooms on a freshly established XMPP session.
fn xmpp_join_initial_rooms(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    session_rooms: &[(String, String)],
    emitter: XmppEventEmitter<'_>,
) -> Result<(), SessionOutcome> {
    for (r, nick) in session_rooms {
        let join = build_muc_join_stanza(r, nick);
        tls_write_and_flush(tls, join.as_bytes()).map_err(|e| {
            SessionOutcome::TransientError(format!("Room join write failed: {}", e))
        })?;
        emitter.emit(XmppEvent::RoomJoined(r.clone()), false);
    }
    Ok(())
}

/// Establish TLS, authenticate via SASL PLAIN, bind a resource, and join initial MUC rooms.
fn xmpp_connect_and_auth(
    cfg: &XmppSessionConfig<'_>,
    user: &str,
    domain: &str,
    ch: &mut HandshakeChannel<'_>,
    session_rooms: &[(String, String)],
    emitter: XmppEventEmitter<'_>,
) -> Result<ConnectSessionResult, SessionOutcome> {
    let bare_jid = format!("{}@{}", user, domain);
    let stream_open = build_stream_open(domain);

    let mut tls = xmpp_open_tls_transport(cfg, domain, &stream_open, ch, emitter)?;
    // Single shared stream accumulator & UTF-8 decoder carried directly into run_xmpp_single_session
    let mut sbuf = StreamBuffer::default();

    emitter.emit(
        XmppEvent::StateChanged(XmppConnectionState::Authenticating),
        true,
    );
    xmpp_authenticate_sasl(&mut tls, &mut sbuf, ch, &stream_open, user, cfg.password)?;
    let bound_bare_jid =
        xmpp_bind_and_init_session(&mut tls, &mut sbuf, ch, cfg, domain, bare_jid)?;

    emitter.emit(
        XmppEvent::StateChanged(XmppConnectionState::Connected),
        true,
    );
    emitter.emit(
        XmppEvent::SystemLog("Connected with TLS & authenticated (RFC 6120/6121).".to_string()),
        false,
    );
    xmpp_join_initial_rooms(&mut tls, session_rooms, emitter)?;

    Ok(ConnectSessionResult {
        tls,
        bound_bare_jid,
        sbuf,
    })
}

/// Write an outbound stanza, mapping I/O failures into a `TransientError` with `context`.
fn write_stanza(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    stanza: &str,
    context: &str,
) -> Option<SessionOutcome> {
    if let Err(e) = tls_write_and_flush(tls, stanza.as_bytes()) {
        return Some(SessionOutcome::TransientError(format!(
            "{}: {}",
            context, e
        )));
    }
    None
}

/// Execute a single outbound [`XmppCommand`] on the active TLS stream.
fn xmpp_handle_outbound_cmd(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    cmd: XmppCommand,
    eff_default_nick: &str,
    session_rooms: &mut Vec<(String, String)>,
) -> Option<SessionOutcome> {
    match cmd {
        XmppCommand::Disconnect => {
            let _ = tls_write_and_flush(tls, b"</stream:stream>");
            Some(SessionOutcome::CleanDisconnect)
        }
        XmppCommand::JoinRoom { room_jid, nick } => {
            let eff_nick = effective_nick(&nick, eff_default_nick);
            upsert_session_room(session_rooms, &room_jid, eff_nick);
            let stanza = build_muc_join_stanza(&room_jid, eff_nick);
            write_stanza(tls, &stanza, "JoinRoom write failed")
        }
        XmppCommand::LeaveRoom { room_jid, nick } => {
            let eff_nick = effective_nick(&nick, eff_default_nick);
            session_rooms.retain(|(rj, _)| !rj.eq_ignore_ascii_case(&room_jid));
            let stanza = build_muc_leave_stanza(&room_jid, eff_nick);
            write_stanza(tls, &stanza, "LeaveRoom write failed")
        }
        XmppCommand::RefreshDirectory { conference_host } => {
            let stanza = build_disco_items_iq(&conference_host);
            write_stanza(tls, &stanza, "RefreshDirectory write failed")
        }
        XmppCommand::SendMessage { to, body, is_muc } => {
            let stanza = build_chat_message_stanza(&to, &body, is_muc);
            write_stanza(tls, &stanza, "Message write failed")
        }
    }
}

/// Emit [`XmppEvent::RosterUpdated`] events for every `<item>` descendant in a roster IQ stanza.
fn xmpp_emit_roster_items(elem: &XmlElement, emitter: XmppEventEmitter<'_>) {
    for item in elem.find_all_descendants("item") {
        if let Some(item_jid) = item.attr("jid") {
            let name = item
                .attr("name")
                .filter(|n| !n.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| item_jid.split('@').next().unwrap_or(item_jid).to_string());
            let group = item
                .child("group")
                .map(|g| g.all_text())
                .filter(|g| !g.is_empty())
                .unwrap_or_else(|| "Pilots".to_string());
            emitter.emit(
                XmppEvent::RosterUpdated(XmppRosterContact {
                    jid: item_jid.to_string(),
                    name,
                    group,
                    presence: "offline".to_string(),
                    is_direct_chat: false,
                }),
                false,
            );
        }
    }
}

/// Resolve `(room, nick, is_self)` for an incoming MUC groupchat message.
fn resolve_muc_sender(
    from: &str,
    ctx: &XmppSessionCtx<'_>,
    session_rooms: &[(String, String)],
) -> (String, String, bool) {
    let (room, nick) = if let Some((r, n)) = from.split_once('/') {
        (r.to_string(), n.to_string())
    } else {
        (from.to_string(), from.to_string())
    };
    let room_nick_match = session_rooms
        .iter()
        .find(|(rj, _)| rj.eq_ignore_ascii_case(&room))
        .is_some_and(|(_, rn)| nick.eq_ignore_ascii_case(rn));
    let self_match = nick.eq_ignore_ascii_case(ctx.eff_default_nick)
        || nick.eq_ignore_ascii_case(ctx.user)
        || room_nick_match;
    (room, nick, self_match)
}

/// Parse an incoming `<message>` stanza and emit a classified [`XmppEvent::MessageReceived`].
fn xmpp_handle_message(
    elem: &XmlElement,
    ctx: &XmppSessionCtx<'_>,
    session_rooms: &[(String, String)],
    emitter: XmppEventEmitter<'_>,
) {
    let Some(body_el) = elem.child("body") else {
        return;
    };
    let body = body_el.all_text();
    if body.is_empty() {
        return;
    }
    let from = elem.attr("from").unwrap_or("unknown");
    let is_muc = elem.attr("type") == Some("groupchat");
    let (room_or_peer, sender, is_self) = if is_muc {
        resolve_muc_sender(from, ctx, session_rooms)
    } else {
        let bare = from.split('/').next().unwrap_or(from).to_string();
        let nick = bare.split('@').next().unwrap_or(&bare).to_string();
        emitter.emit(
            XmppEvent::RosterUpdated(XmppRosterContact {
                jid: bare.clone(),
                name: nick.clone(),
                group: "Direct Messages".to_string(),
                presence: "available".to_string(),
                is_direct_chat: true,
            }),
            false,
        );
        let self_match = bare.eq_ignore_ascii_case(ctx.bound_bare_jid.trim())
            || nick.eq_ignore_ascii_case(ctx.user);
        (bare, nick, self_match)
    };
    let (urgency, broadcast) = classify_and_parse_ping(&body);
    emitter.emit(
        XmppEvent::MessageReceived(XmppMessage {
            timestamp: Utc::now().format("%H:%M:%S").to_string(),
            room_or_peer,
            sender,
            body,
            urgency,
            is_muc,
            is_self,
            broadcast,
        }),
        false,
    );
}

/// Metadata extracted from an incoming `<iq>` element header.
struct IqMeta<'a> {
    iq_type: &'a str,
    iq_id: &'a str,
    from: &'a str,
    to_attr: String,
}

impl<'a> IqMeta<'a> {
    /// Extract IQ header attributes from a parsed `<iq>` element.
    fn from_elem(elem: &'a XmlElement) -> Self {
        let iq_type = elem.attr("type").unwrap_or("");
        let iq_id = elem.attr("id").unwrap_or("");
        let from = elem.attr("from").unwrap_or("");
        let to_attr = if from.is_empty() {
            String::new()
        } else {
            format!(" to='{}'", xml_escape(from))
        };
        Self {
            iq_type,
            iq_id,
            from,
            to_attr,
        }
    }
}

/// Build an IQ `get` reply stanza for ping, software version, disco#info, or unsupported feature error.
fn build_iq_get_reply(elem: &XmlElement, meta: &IqMeta<'_>) -> Option<(String, &'static str)> {
    if elem_has_xmlns(elem, "urn:xmpp:ping") || elem.child("ping").is_some() {
        let pong = format!(
            "<iq{} id='{}' type='result'/>",
            meta.to_attr,
            xml_escape(meta.iq_id)
        );
        return Some((pong, "Pong write failed"));
    }
    if elem_has_xmlns(elem, "jabber:iq:version") {
        let ver = format!(
            "<iq{} id='{}' type='result'><query xmlns='jabber:iq:version'><name>A.U.R.A.</name><version>{}</version><os>{}</os></query></iq>",
            meta.to_attr,
            xml_escape(meta.iq_id),
            xml_escape(crate::core::version::APP_VERSION),
            xml_escape(std::env::consts::OS)
        );
        return Some((ver, "Version reply write failed"));
    }
    if elem_has_xmlns(elem, "http://jabber.org/protocol/disco#info") {
        let disco = format!(
            "<iq{} id='{}' type='result'><query xmlns='http://jabber.org/protocol/disco#info'><identity category='client' type='pc' name='A.U.R.A.'/><feature var='http://jabber.org/protocol/disco#info'/><feature var='http://jabber.org/protocol/muc'/><feature var='urn:xmpp:ping'/><feature var='jabber:iq:version'/></query></iq>",
            meta.to_attr,
            xml_escape(meta.iq_id)
        );
        return Some((disco, "Disco reply write failed"));
    }
    if !meta.iq_id.is_empty() {
        let err_reply = format!(
            "<iq{} id='{}' type='error'><error type='cancel'><feature-not-implemented xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
            meta.to_attr,
            xml_escape(meta.iq_id)
        );
        return Some((err_reply, "IQ error write failed"));
    }
    None
}

/// Handle an incoming `<iq type='get'>` query (ping, version, disco#info, or error fallback).
fn xmpp_handle_iq_get(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    elem: &XmlElement,
    meta: &IqMeta<'_>,
) -> Result<(), SessionOutcome> {
    if let Some((reply, err_ctx)) = build_iq_get_reply(elem, meta) {
        tls_write_and_flush(tls, reply.as_bytes())
            .map_err(|e| SessionOutcome::TransientError(format!("{}: {}", err_ctx, e)))?;
    }
    Ok(())
}

/// Handle an incoming `<iq type='set'>` (authorized RFC 6121 roster push or forbidden error).
fn xmpp_handle_iq_set(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    elem: &XmlElement,
    meta: &IqMeta<'_>,
    ctx: &XmppSessionCtx<'_>,
    emitter: XmppEventEmitter<'_>,
) -> Result<(), SessionOutcome> {
    let authorized = is_authorized_roster_from(meta.from, ctx.bound_bare_jid);
    if elem_has_xmlns(elem, "jabber:iq:roster") && authorized {
        xmpp_emit_roster_items(elem, emitter);
        let ack = format!(
            "<iq{} id='{}' type='result'/>",
            meta.to_attr,
            xml_escape(meta.iq_id)
        );
        tls_write_and_flush(tls, ack.as_bytes()).map_err(|e| {
            SessionOutcome::TransientError(format!("Roster ack write failed: {}", e))
        })?;
    } else if !meta.iq_id.is_empty() {
        let err_reply = format!(
            "<iq{} id='{}' type='error'><error type='auth'><forbidden xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
            meta.to_attr,
            xml_escape(meta.iq_id)
        );
        tls_write_and_flush(tls, err_reply.as_bytes()).map_err(|e| {
            SessionOutcome::TransientError(format!("IQ auth error write failed: {}", e))
        })?;
    }
    Ok(())
}

/// Process XEP-0048 bookmark entries from an IQ `result`, emitting discoveries and auto-joining rooms.
fn xmpp_handle_bookmarks_result(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    elem: &XmlElement,
    ctx: &XmppSessionCtx<'_>,
    session_rooms: &mut Vec<(String, String)>,
    emitter: XmppEventEmitter<'_>,
) -> Result<(), SessionOutcome> {
    for conf in elem.find_all_descendants("conference") {
        let Some(conf_jid) = conf.attr("jid") else {
            continue;
        };
        let name = conf
            .attr("name")
            .filter(|n| !n.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| conf_jid.split('@').next().unwrap_or(conf_jid).to_string());
        let autojoin = matches!(conf.attr("autojoin"), Some("1" | "true" | "TRUE"));
        emitter.emit(
            XmppEvent::BookmarkDiscovered(XmppMucRoom {
                jid: conf_jid.to_string(),
                name,
                is_bookmarked: true,
                is_directory: false,
            }),
            false,
        );
        if autojoin
            && !session_rooms
                .iter()
                .any(|(rj, _)| rj.eq_ignore_ascii_case(conf_jid))
        {
            upsert_session_room(session_rooms, conf_jid, ctx.eff_default_nick);
            let join = build_muc_join_stanza(conf_jid, ctx.eff_default_nick);
            tls_write_and_flush(tls, join.as_bytes()).map_err(|e| {
                SessionOutcome::TransientError(format!("Autojoin write failed: {}", e))
            })?;
            emitter.emit(XmppEvent::RoomJoined(conf_jid.to_string()), false);
        }
    }
    Ok(())
}

/// Parse XEP-0030 `disco#items` `<item>` entries into a list of MUC directory rooms.
fn parse_directory_rooms(elem: &XmlElement) -> Vec<XmppMucRoom> {
    let mut rooms = Vec::new();
    for item in elem.find_all_descendants("item") {
        if let Some(room_jid) = item.attr("jid")
            && room_jid.contains('@')
        {
            let name = item
                .attr("name")
                .filter(|n| !n.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| room_jid.split('@').next().unwrap_or(room_jid).to_string());
            rooms.push(XmppMucRoom {
                jid: room_jid.to_string(),
                name,
                is_bookmarked: false,
                is_directory: true,
            });
        }
    }
    rooms
}

/// Handle an incoming `<iq type='result'>` or `<iq type='error'>` stanza; returns `Ok(true)` for ping replies.
fn xmpp_handle_iq_result_or_error(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    elem: &XmlElement,
    meta: &IqMeta<'_>,
    ctx: &XmppSessionCtx<'_>,
    session_rooms: &mut Vec<(String, String)>,
    emitter: XmppEventEmitter<'_>,
) -> Result<bool, SessionOutcome> {
    if meta.iq_id.starts_with("aura_ping_") {
        return Ok(true);
    }
    if !meta.iq_type.eq_ignore_ascii_case("result") {
        return Ok(false);
    }
    if meta.iq_id == "roster_init" || elem_has_xmlns(elem, "jabber:iq:roster") {
        xmpp_emit_roster_items(elem, emitter);
    }
    if meta.iq_id == "bm_init" || elem_has_xmlns(elem, "storage:bookmarks") {
        xmpp_handle_bookmarks_result(tls, elem, ctx, session_rooms, emitter)?;
    }
    if meta.iq_id == "disco_muc" || elem_has_xmlns(elem, "http://jabber.org/protocol/disco#items") {
        let rooms = parse_directory_rooms(elem);
        if !rooms.is_empty() {
            emitter.emit(XmppEvent::DirectoryDiscovered(rooms), false);
        }
    }
    Ok(false)
}

/// Dispatch an incoming `<iq>` stanza by type (`get`, `set`, `result`, or `error`).
fn xmpp_handle_iq(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    elem: &XmlElement,
    ctx: &XmppSessionCtx<'_>,
    session_rooms: &mut Vec<(String, String)>,
    emitter: XmppEventEmitter<'_>,
) -> Result<bool, SessionOutcome> {
    let meta = IqMeta::from_elem(elem);
    if meta.iq_type.eq_ignore_ascii_case("get") {
        xmpp_handle_iq_get(tls, elem, &meta)?;
    } else if meta.iq_type.eq_ignore_ascii_case("set") {
        xmpp_handle_iq_set(tls, elem, &meta, ctx, emitter)?;
    } else if meta.iq_type.eq_ignore_ascii_case("result")
        || meta.iq_type.eq_ignore_ascii_case("error")
    {
        return xmpp_handle_iq_result_or_error(tls, elem, &meta, ctx, session_rooms, emitter);
    }
    Ok(false)
}

/// Parse an incoming `<presence>` stanza and emit [`XmppEvent::PresenceUpdated`].
fn xmpp_handle_presence(elem: &XmlElement, emitter: XmppEventEmitter<'_>) {
    let from = elem.attr("from").unwrap_or("");
    let ptype = elem.attr("type").unwrap_or("");
    if !from.is_empty() && ptype != "error" {
        let bare = from.split('/').next().unwrap_or(from).to_string();
        let presence = if ptype.eq_ignore_ascii_case("unavailable") {
            "offline".to_string()
        } else {
            elem.child("show")
                .map(|s| s.all_text())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "available".to_string())
        };
        emitter.emit(
            XmppEvent::PresenceUpdated {
                bare_jid: bare,
                presence,
            },
            false,
        );
    }
}

/// Log and map XML stanza extraction errors into an optional [`SessionOutcome`].
fn handle_stanza_extract_error(
    err: XmlError,
    accum: &mut String,
    emitter: XmppEventEmitter<'_>,
) -> Option<SessionOutcome> {
    match err {
        XmlError::ForbiddenDtd => {
            log_diagnostic_error(
                AuraErrorCode::XmppProtocolError,
                "run_xmpp_single_session",
                "Dropped XML stanza containing forbidden DOCTYPE/ENTITY declaration",
            );
            emitter.emit(
                XmppEvent::SystemLog(
                    "Dropped XML stanza containing forbidden DOCTYPE/ENTITY declaration."
                        .to_string(),
                ),
                false,
            );
            None
        }
        XmlError::StanzaTooLarge => {
            log_diagnostic_error(
                AuraErrorCode::XmppProtocolError,
                "run_xmpp_single_session",
                "XMPP stanza exceeded 256 KiB safety cap",
            );
            Some(SessionOutcome::TransientError(
                "XMPP stanza exceeded 256 KiB safety cap".to_string(),
            ))
        }
        XmlError::DepthExceeded => {
            accum.clear();
            log_diagnostic_error(
                AuraErrorCode::XmppProtocolError,
                "run_xmpp_single_session",
                "Dropped XML stanza exceeding nesting depth limit",
            );
            emitter.emit(
                XmppEvent::SystemLog(
                    "Dropped XML stanza exceeding nesting depth limit.".to_string(),
                ),
                false,
            );
            None
        }
        _ => None,
    }
}

/// Extract and dispatch all complete stanzas currently buffered in `accum`.
fn xmpp_drain_stanzas(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    accum: &mut String,
    ctx: &XmppSessionCtx<'_>,
    session_rooms: &mut Vec<(String, String)>,
    emitter: XmppEventEmitter<'_>,
    pending_ping_since: &mut Option<Instant>,
) -> Option<SessionOutcome> {
    let stanzas = match xml_parser::extract_all_stanzas(accum) {
        Ok(list) => list,
        Err(err) => return handle_stanza_extract_error(err, accum, emitter),
    };
    for raw_stanza in stanzas {
        if raw_stanza.starts_with("</stream:stream") {
            return Some(SessionOutcome::TransientError(
                "Remote server closed XML stream".to_string(),
            ));
        }
        let Ok(elem) = xml_parser::parse_xml_element(&raw_stanza) else {
            continue;
        };
        // Any valid server stanza confirms liveness; ping replies clear pending pong wait explicitly.
        *pending_ping_since = None;
        match elem.local_name() {
            "message" => xmpp_handle_message(&elem, ctx, session_rooms, emitter),
            "iq" => match xmpp_handle_iq(tls, &elem, ctx, session_rooms, emitter) {
                Ok(_is_pong) => {}
                Err(outcome) => return Some(outcome),
            },
            "presence" => xmpp_handle_presence(&elem, emitter),
            _ => {}
        }
    }
    if accum.len() <= ACCUM_SHRINK_THRESHOLD && accum.capacity() > ACCUM_SHRINK_THRESHOLD {
        accum.shrink_to(ACCUM_SHRINK_THRESHOLD);
    }
    None
}

/// Tracks XEP-0199 keepalive ping timing and liveness timeout for an active session.
struct KeepaliveState {
    last_keepalive: Instant,
    pending_ping_since: Option<Instant>,
    ping_seq: u64,
}

impl KeepaliveState {
    /// Create a fresh keepalive tracker initialized to the current instant.
    fn new() -> Self {
        Self {
            last_keepalive: Instant::now(),
            pending_ping_since: None,
            ping_seq: 1,
        }
    }

    /// Check for liveness timeout and send a periodic XEP-0199 ping when due.
    fn check_and_send(
        &mut self,
        tls: &mut native_tls::TlsStream<std::net::TcpStream>,
        domain: &str,
    ) -> Option<SessionOutcome> {
        if let Some(since) = self.pending_ping_since
            && since.elapsed() >= PING_LIVENESS_TIMEOUT
        {
            return Some(SessionOutcome::TransientError(
                "XEP-0199 keepalive ping timeout (connection lost)".to_string(),
            ));
        }
        if self.last_keepalive.elapsed() >= KEEPALIVE_INTERVAL {
            self.last_keepalive = Instant::now();
            let ping = build_keepalive_ping_iq(domain, self.ping_seq);
            self.ping_seq += 1;
            if let Err(e) = tls_write_and_flush(tls, ping.as_bytes()) {
                return Some(SessionOutcome::TransientError(format!(
                    "Keepalive write failed: {}",
                    e
                )));
            }
            if self.pending_ping_since.is_none() {
                self.pending_ping_since = Some(Instant::now());
            }
        }
        None
    }
}

/// Drain all queued outbound commands from `cmd_rx` and send them over `tls`.
fn drain_outbound_commands(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    cmd_rx: &Receiver<XmppCommand>,
    eff_default_nick: &str,
    session_rooms: &mut Vec<(String, String)>,
) -> Option<SessionOutcome> {
    loop {
        match cmd_rx.try_recv() {
            Ok(cmd) => {
                if let Some(outcome) =
                    xmpp_handle_outbound_cmd(tls, cmd, eff_default_nick, session_rooms)
                {
                    return Some(outcome);
                }
            }
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                let _ = tls_write_and_flush(tls, b"</stream:stream>");
                return Some(SessionOutcome::CleanDisconnect);
            }
        }
    }
}

/// Read the next chunk of encrypted stream bytes into `sbuf`, enforcing the 1 MiB receive cap.
fn read_stream_chunk(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    buf: &mut [u8; 4096],
    sbuf: &mut StreamBuffer,
) -> Option<SessionOutcome> {
    match tls.read(buf) {
        Ok(0) => Some(SessionOutcome::TransientError(
            "Remote server closed stream".to_string(),
        )),
        Ok(n) => {
            sbuf.utf8_dec.decode_chunk(&buf[..n], &mut sbuf.accum);
            if sbuf.accum.len() > MAX_RECV_BUFFER {
                return Some(SessionOutcome::TransientError(
                    "XMPP recv buffer exceeded 1 MiB".to_string(),
                ));
            }
            None
        }
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
            ) =>
        {
            None
        }
        Err(e) => Some(SessionOutcome::TransientError(format!(
            "Stream read error: {}",
            e
        ))),
    }
}

/// Run a single connect-authenticate-exchange XMPP session until disconnect or error.
fn run_xmpp_single_session(
    cfg: &XmppSessionConfig<'_>,
    cmd_rx: &Receiver<XmppCommand>,
    emitter: XmppEventEmitter<'_>,
    session_rooms: &mut Vec<(String, String)>,
    pending_cmds: &mut Vec<XmppCommand>,
    was_connected: &mut bool,
) -> SessionOutcome {
    let Some((user, domain)) = cfg.params.jid.split_once('@') else {
        return SessionOutcome::FatalError("Invalid JID format (expected user@domain)".to_string());
    };
    let eff_default_nick = effective_nick(cfg.default_nick, user);

    let mut ch = HandshakeChannel {
        cmd_rx,
        pending_cmds,
    };
    let ConnectSessionResult {
        mut tls,
        bound_bare_jid,
        mut sbuf,
    } = match xmpp_connect_and_auth(cfg, user, domain, &mut ch, session_rooms, emitter) {
        Ok(res) => res,
        Err(outcome) => return outcome,
    };
    *was_connected = true;

    tls.get_ref()
        .set_read_timeout(Some(Duration::from_millis(120)))
        .ok();
    let ctx = XmppSessionCtx {
        user,
        eff_default_nick,
        bound_bare_jid: &bound_bare_jid,
    };
    let mut buf = [0u8; 4096];
    let mut keepalive = KeepaliveState::new();

    for cmd in ch.pending_cmds.drain(..) {
        if let Some(outcome) =
            xmpp_handle_outbound_cmd(&mut tls, cmd, eff_default_nick, session_rooms)
        {
            return outcome;
        }
    }

    loop {
        if let Some(outcome) = keepalive.check_and_send(&mut tls, domain) {
            return outcome;
        }
        if let Some(outcome) =
            drain_outbound_commands(&mut tls, cmd_rx, eff_default_nick, session_rooms)
        {
            return outcome;
        }
        if !sbuf.accum.is_empty()
            && let Some(outcome) = xmpp_drain_stanzas(
                &mut tls,
                &mut sbuf.accum,
                &ctx,
                session_rooms,
                emitter,
                &mut keepalive.pending_ping_since,
            )
        {
            return outcome;
        }
        if let Some(outcome) = read_stream_chunk(&mut tls, &mut buf, &mut sbuf) {
            return outcome;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_handles_plain_and_special_chars() {
        assert_eq!(xml_escape("plain text 123"), "plain text 123");
        assert_eq!(
            xml_escape("<tag a=\"1\" b='2'>&</tag>"),
            "&lt;tag a=&quot;1&quot; b=&apos;2&apos;&gt;&amp;&lt;/tag&gt;"
        );
    }

    #[test]
    fn classify_ping_urgency_priority_order() {
        assert_eq!(
            classify_ping_urgency("just saying hello"),
            PingUrgency::Normal
        );
        assert_eq!(
            classify_ping_urgency("Hostile cyno in 1DQ1-A"),
            PingUrgency::Intel
        );
        assert_eq!(
            classify_ping_urgency("Formup in staging now"),
            PingUrgency::Formup
        );
        assert_eq!(
            classify_ping_urgency("Armor timer stratop"),
            PingUrgency::StratOp
        );
        assert_eq!(
            classify_ping_urgency("MAX DUDES CTA formup"),
            PingUrgency::Cta
        );
        assert_eq!(
            classify_ping_urgency("CTA cancelled - stand down"),
            PingUrgency::StandDown
        );
        assert_eq!(PingUrgency::StandDown.as_str(), "STAND DOWN");
    }

    #[test]
    fn classify_and_parse_ping_extracts_structured_fields() {
        let body = "*** ALLIANCE BROADCAST ***\n\
                    CTA! Max numbers!\n\
                    FC: Asher Elias (Main)\n\
                    Staging: 1DQ1-A (Keepstar)\n\
                    Doctrine: Ferox / Osprey\n\
                    Comms: Fleet 1\n\
                    PAP: https://pap.example.com/fleet/42";
        let (urgency, parsed) = classify_and_parse_ping(body);
        assert_eq!(urgency, PingUrgency::Cta);
        let ping = parsed.expect("broadcast ping should parse");
        assert_eq!(ping.fc_name, "Asher Elias");
        assert_eq!(ping.staging_system, "1DQ1-A");
        assert!(!ping.doctrine.is_empty());
        assert_eq!(ping.mumble_channel, "Fleet 1");
        assert_eq!(ping.pap_link, "https://pap.example.com/fleet/42");
        assert_eq!(ping.urgency, Some(PingUrgency::Cta));
    }

    #[test]
    fn classify_and_parse_ping_skips_non_broadcast_messages() {
        let (urgency, parsed) = classify_and_parse_ping("o7 anyone around for ratting?");
        assert_eq!(urgency, PingUrgency::Normal);
        assert!(parsed.is_none());
    }

    #[test]
    fn utf8_stream_decoder_preserves_split_multibyte_chars() {
        let mut dec = Utf8StreamDecoder::new();
        let mut out = String::new();
        // U+1F680 (rocket) = [0xF0, 0x9F, 0x9A, 0x80]
        let bytes = "hi 🚀!".as_bytes();
        dec.decode_chunk(&bytes[..5], &mut out);
        assert_eq!(out, "hi ");
        dec.decode_chunk(&bytes[5..], &mut out);
        assert_eq!(out, "hi 🚀!");
    }

    #[test]
    fn utf8_stream_decoder_replaces_invalid_bytes() {
        let mut dec = Utf8StreamDecoder::new();
        let mut out = String::new();
        dec.decode_chunk(&[b'a', 0xFF, b'b'], &mut out);
        assert_eq!(out, "a\u{FFFD}b");
    }

    #[test]
    fn stanza_builders_escape_xml_and_format_correctly() {
        let open = build_stream_open("alliance.example.com");
        assert!(open.contains("to='alliance.example.com'"));
        assert!(open.contains("xmlns='jabber:client'"));

        let bind_default = build_bind_iq("   ");
        assert!(bind_default.contains("<resource>AURA-Standard</resource>"));

        let bind_custom = build_bind_iq("AURA<1>");
        assert!(bind_custom.contains("<resource>AURA&lt;1&gt;</resource>"));

        let join = build_muc_join_stanza("fleet@conf.ex", "Pilot's & Nick");
        assert_eq!(
            join,
            "<presence to='fleet@conf.ex/Pilot&apos;s &amp; Nick'><x xmlns='http://jabber.org/protocol/muc'/></presence>"
        );

        let leave = build_muc_leave_stanza("fleet@conf.ex", "Pilot");
        assert_eq!(
            leave,
            "<presence to='fleet@conf.ex/Pilot' type='unavailable'/>"
        );

        let msg = build_chat_message_stanza("peer@ex", "1 < 2", false);
        assert_eq!(
            msg,
            "<message to='peer@ex' type='chat'><body>1 &lt; 2</body></message>"
        );

        let ping = build_keepalive_ping_iq("ex.com", 7);
        assert!(ping.contains("id='aura_ping_7'"));
        assert!(ping.contains("to='ex.com'"));
    }

    #[test]
    fn sasl_plain_stanza_encodes_nul_delimited_credentials() {
        let pw = Zeroizing::new("s3cr3t".to_string());
        let stanza = build_sasl_plain_stanza("pilot", &pw);
        let text = std::str::from_utf8(&stanza).expect("ASCII base64 XML");
        // base64("\0pilot\0s3cr3t") == "AHBpbG90AHMzY3IzdA=="
        assert_eq!(
            text,
            "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>AHBpbG90AHMzY3IzdA==</auth>"
        );
    }

    #[test]
    fn roster_push_authorization_enforces_rfc6121() {
        let own = "pilot@alliance.example";
        assert!(is_authorized_roster_push(
            "<iq type='set' id='1'><query xmlns='jabber:iq:roster'/></iq>",
            own
        ));
        assert!(is_authorized_roster_push(
            "<iq type='set' id='1' from='PILOT@alliance.example/res'><query xmlns='jabber:iq:roster'/></iq>",
            own
        ));
        assert!(!is_authorized_roster_push(
            "<iq type='set' id='1' from='attacker@evil.example'><query xmlns='jabber:iq:roster'/></iq>",
            own
        ));
    }

    #[test]
    fn find_handshake_match_end_handles_self_closing_and_paired_tags() {
        let s1 = "<stream:stream><stream:features><starttls/></stream:features>";
        assert_eq!(
            find_handshake_match_end(s1, &["</stream:features>"]),
            Some(s1.len())
        );

        let s2 = "<proceed xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>trailing";
        let end = find_handshake_match_end(s2, &["<proceed", "<failure"]).expect("matches proceed");
        assert_eq!(
            &s2[..end],
            "<proceed xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>"
        );

        let s3 = "<success xmlns='urn:ietf:params:xml:ns:xmpp-sasl'>abc</success>next";
        let end3 = find_handshake_match_end(s3, &["<success"]).expect("matches success");
        assert_eq!(
            &s3[..end3],
            "<success xmlns='urn:ietf:params:xml:ns:xmpp-sasl'>abc</success>"
        );
    }

    #[test]
    fn iq_get_reply_builder_dispatches_ping_version_disco_and_unknown() {
        let ping_el = xml_parser::parse_xml_element(
            "<iq from='srv.ex' id='p1' type='get'><ping xmlns='urn:xmpp:ping'/></iq>",
        )
        .expect("valid xml");
        let (reply, _) = build_iq_get_reply(&ping_el, &IqMeta::from_elem(&ping_el)).expect("pong");
        assert_eq!(reply, "<iq to='srv.ex' id='p1' type='result'/>");

        let ver_el = xml_parser::parse_xml_element(
            "<iq from='srv.ex' id='v1' type='get'><query xmlns='jabber:iq:version'/></iq>",
        )
        .expect("valid xml");
        let (ver_reply, _) =
            build_iq_get_reply(&ver_el, &IqMeta::from_elem(&ver_el)).expect("version");
        assert!(ver_reply.contains("<name>A.U.R.A.</name>"));

        let unk_el = xml_parser::parse_xml_element(
            "<iq from='srv.ex' id='u1' type='get'><query xmlns='urn:unknown'/></iq>",
        )
        .expect("valid xml");
        let (err_reply, _) =
            build_iq_get_reply(&unk_el, &IqMeta::from_elem(&unk_el)).expect("error");
        assert!(err_reply.contains("<feature-not-implemented"));
    }

    #[test]
    fn parse_directory_rooms_filters_and_falls_back_to_local_part() {
        let el = xml_parser::parse_xml_element(
            "<iq type='result' id='disco_muc'><query xmlns='http://jabber.org/protocol/disco#items'>\
                <item jid='fleet@conf.ex' name='Fleet Ops'/>\
                <item jid='intel@conf.ex'/>\
                <item jid='not-a-room-jid'/>\
            </query></iq>",
        )
        .expect("valid xml");
        let rooms = parse_directory_rooms(&el);
        assert_eq!(rooms.len(), 2);
        assert_eq!(rooms[0].jid, "fleet@conf.ex");
        assert_eq!(rooms[0].name, "Fleet Ops");
        assert!(rooms[0].is_directory);
        assert_eq!(rooms[1].jid, "intel@conf.ex");
        assert_eq!(rooms[1].name, "intel");
    }

    #[test]
    fn session_room_helpers_upsert_deduplicate_and_apply_commands() {
        let mut rooms = init_session_rooms(&["ops@conf.ex".to_string()], "ex.com", "Pilot");
        assert_eq!(rooms.len(), 2);
        assert_eq!(rooms[0], ("ops@conf.ex".to_string(), "Pilot".to_string()));
        assert_eq!(
            rooms[1],
            (
                "broadcasts@conference.ex.com".to_string(),
                "Pilot".to_string()
            )
        );

        apply_room_cmd_to_state(
            &XmppCommand::JoinRoom {
                room_jid: "OPS@conf.ex".to_string(),
                nick: "FC".to_string(),
            },
            &mut rooms,
            "Pilot",
        );
        assert_eq!(rooms.len(), 2);
        assert_eq!(rooms[0].1, "FC");

        apply_room_cmd_to_state(
            &XmppCommand::LeaveRoom {
                room_jid: "ops@conf.ex".to_string(),
                nick: String::new(),
            },
            &mut rooms,
            "Pilot",
        );
        assert_eq!(rooms.len(), 1);
    }

    #[test]
    fn resolve_muc_sender_detects_self_by_room_nick_or_default() {
        let ctx = XmppSessionCtx {
            user: "pilot",
            eff_default_nick: "MainNick",
            bound_bare_jid: "pilot@ex.com",
        };
        let rooms = vec![("fleet@conf.ex".to_string(), "CustomNick".to_string())];
        let (room, nick, is_self) = resolve_muc_sender("fleet@conf.ex/customnick", &ctx, &rooms);
        assert_eq!(room, "fleet@conf.ex");
        assert_eq!(nick, "customnick");
        assert!(is_self);

        let (_, _, other_self) = resolve_muc_sender("fleet@conf.ex/SomeoneElse", &ctx, &rooms);
        assert!(!other_self);
    }
}
