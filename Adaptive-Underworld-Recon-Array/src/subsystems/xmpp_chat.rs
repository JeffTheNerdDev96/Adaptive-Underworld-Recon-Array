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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingUrgency {
    Normal,
    Intel,
    Formup,
    StratOp,
    Cta,
    StandDown,
}

impl PingUrgency {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BroadcastPing {
    pub staging_system: String,
    pub doctrine: String,
    pub fc_name: String,
    pub mumble_channel: String,
    pub pap_link: String,
    pub urgency: Option<PingUrgency>,
}

#[derive(Debug, Clone)]
pub struct XmppMessage {
    pub timestamp: String,
    pub room_or_peer: String,
    pub sender: String,
    pub body: String,
    pub urgency: PingUrgency,
    pub is_muc: bool,
    pub is_self: bool,
    pub broadcast: Option<BroadcastPing>,
}

#[derive(Debug, Clone)]
pub struct XmppRosterContact {
    pub jid: String,
    pub name: String,
    pub group: String,
    pub presence: String,
    pub is_direct_chat: bool,
}

#[derive(Debug, Clone)]
pub struct XmppMucRoom {
    pub jid: String,
    pub name: String,
    pub is_bookmarked: bool,
    pub is_directory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmppConnectionState {
    Disconnected,
    Connecting,
    Authenticating,
    Connected,
    Error(String),
}

pub enum XmppCommand {
    JoinRoom {
        room_jid: String,
        nick: String,
    },
    LeaveRoom {
        room_jid: String,
        nick: String,
    },
    RefreshDirectory {
        conference_host: String,
    },
    SendMessage {
        to: String,
        body: String,
        is_muc: bool,
    },
    Disconnect,
}

pub enum XmppEvent {
    StateChanged(XmppConnectionState),
    MessageReceived(XmppMessage),
    RoomJoined(String),
    RosterUpdated(XmppRosterContact),
    PresenceUpdated { bare_jid: String, presence: String },
    BookmarkDiscovered(XmppMucRoom),
    DirectoryDiscovered(Vec<XmppMucRoom>),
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

fn ping_regexes() -> &'static PingRegexes {
    PING_RE.get_or_init(|| PingRegexes {
        header: Regex::new(
            r"(?i)(?:\*\*\*+\s*(?:alliance|coalition|corp|fleet)\s*(?:broadcast|ping)\s*\*\*\*+|^\s*(?:alliance|corp|fleet)\s*ping:|~~~+\s*(?:this was a\s*)?(?:coord\s*)?broadcast\b)",
        ).expect("valid static regex"),
        stand_down: Regex::new(r"(?i)\b(?:stand\s*down|standdown|cancelled|disperse|op\s*over)\b").expect("valid static regex"),
        cta: Regex::new(r"(?i)\b(?:cta|call to arms|max dudes|max numbers|all hands|red pen|red alert|emergency)\b").expect("valid static regex"),
        strat: Regex::new(r"(?i)\b(?:stratop|strat op|strategic(?:\s*op)?|objective|timer|hull timer|armor timer|ihub|keepstar|node war)\b").expect("valid static regex"),
        formup: Regex::new(r"(?i)\b(?:formup|form up|forming|fleet up|x up|pap|doctrine|staging|forumup)\b").expect("valid static regex"),
        intel: Regex::new(r"(?i)\b(?:intel|hostile|cyno|spike|neutral|camp|roam)\b").expect("valid static regex"),
        fc: Regex::new(r"(?i)(?:fc(?:\s*name)?|fleet\s*commander(?:\s*name)?|commander)\s*[:\-/]\s*([^\n\r]+)").expect("valid static regex"),
        doctrine: Regex::new(r"(?i)(?:doctrine|ships?|comp|bring)\s*:\s*([^\n\r]+)").expect("valid static regex"),
        location: Regex::new(
            r"(?i)(?:formup(?:\s*location)?|forumup(?:\s*location)?|loc(?:ation)?|staging(?:\s*system)?|stage|dest(?:ination)?|target(?:\s*system)?|system|move\s*to)\s*[:\-/]\s*([A-Za-z0-9\- ]+)",
        ).expect("valid static regex"),
        pap: Regex::new(r"(?i)(?:pap(?:\s*type)?|fatigue|link)\s*:\s*(https?://[^\s]+|[A-Za-z0-9\- ]+)").expect("valid static regex"),
        mumble: Regex::new(r"(?i)(?:comms?|mumble|ts3?|voice)\s*:\s*([^\n\r]+)").expect("valid static regex"),
    })
}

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

/// Single-pass urgency classification + structured New Eden alliance broadcast ping parsing.
pub fn classify_and_parse_ping(body: &str) -> (PingUrgency, Option<BroadcastPing>) {
    let re = ping_regexes();
    let urgency = if re.stand_down.is_match(body) {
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
    };

    let is_broadcast = matches!(
        urgency,
        PingUrgency::StandDown | PingUrgency::Cta | PingUrgency::StratOp | PingUrgency::Formup
    ) || re.header.is_match(body);
    if !is_broadcast {
        return (urgency, None);
    }

    let fc_name = re
        .fc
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
        .unwrap_or_default();

    let staging_system = re
        .location
        .captures(body)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().split_whitespace().next())
        .map(|tok| {
            tok.trim_matches(|c| matches!(c, '(' | ')' | ',' | '.'))
                .to_ascii_uppercase()
        })
        .unwrap_or_default();

    let raw_doctrine = re
        .doctrine
        .captures(body)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();
    // Normalize known EVE hull names inside the doctrine string via offline SDE
    let doctrine = if raw_doctrine.is_empty() {
        raw_doctrine
    } else {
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
    };

    let mumble_channel = re
        .mumble
        .captures(body)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();

    let pap_link = re
        .pap
        .captures(body)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();

    (
        urgency,
        Some(BroadcastPing {
            staging_system,
            doctrine,
            fc_name,
            mumble_channel,
            pap_link,
            urgency: Some(urgency),
        }),
    )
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
    pub fn new() -> Self {
        Self::default()
    }

    pub fn decode_chunk(&mut self, bytes: &[u8], out: &mut String) {
        if bytes.is_empty() && self.pending.is_empty() {
            return;
        }
        // Zero-copy fast path when no trailing partial bytes are buffered.
        if self.pending.is_empty() {
            match std::str::from_utf8(bytes) {
                Ok(valid) => {
                    out.push_str(valid);
                    return;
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
                            return;
                        }
                        Some(invalid_len) => {
                            out.push('\u{FFFD}');
                            self.pending
                                .extend_from_slice(&bytes[valid_up_to + invalid_len..]);
                            if self.pending.is_empty() {
                                return;
                            }
                        }
                    }
                }
            }
        } else {
            self.pending.extend_from_slice(bytes);
        }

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
        if self.pending.is_empty() && self.pending.capacity() > 4096 {
            self.pending.shrink_to(4096);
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
            Ok(None) => return None,
            Err(_) => return None,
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
            Ok(None) => return None,
            Err(_) => return None,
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

fn tls_write_and_flush<W: Write>(stream: &mut W, data: &[u8]) -> std::io::Result<()> {
    stream.write_all(data)?;
    stream.flush()
}

fn find_handshake_match_end(accum: &str, patterns: &[&str]) -> Option<usize> {
    for &pat in patterns {
        if let Some(pos) = accum.find(pat) {
            if pat.starts_with("</") || pat.ends_with("/>") || pat.ends_with('>') {
                return Some(pos + pat.len());
            }
            if let Some(rel_gt) = accum[pos..].find('>') {
                let gt = pos + rel_gt;
                if accum[..=gt].ends_with("/>") {
                    return Some(gt + 1);
                }
                if let Some(tag_name) = pat.strip_prefix('<') {
                    let close_pat = format!("</{}>", tag_name);
                    if let Some(rel_close) = accum[gt + 1..].find(&close_pat) {
                        return Some(gt + 1 + rel_close + close_pat.len());
                    }
                    if matches!(tag_name, "starttls" | "mechanisms" | "bind") {
                        return Some(gt + 1);
                    }
                    continue;
                }
                return Some(gt + 1);
            }
        }
    }
    None
}

fn read_until_any<R: Read>(
    stream: &mut R,
    accum: &mut String,
    utf8_dec: &mut Utf8StreamDecoder,
    cmd_rx: &Receiver<XmppCommand>,
    pending_cmds: &mut Vec<XmppCommand>,
    patterns: &[&str],
    timeout: Duration,
) -> Result<String, SessionOutcome> {
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 4096];

    if !accum.is_empty() && contains_forbidden_xml_decl(accum) {
        return Err(SessionOutcome::TransientError(
            "Rejected XML DOCTYPE/ENTITY declaration from server".to_string(),
        ));
    }

    loop {
        match cmd_rx.try_recv() {
            Ok(XmppCommand::Disconnect) | Err(TryRecvError::Disconnected) => {
                return Err(SessionOutcome::CleanDisconnect);
            }
            Ok(other) => pending_cmds.push(other),
            Err(TryRecvError::Empty) => {}
        }

        if let Some(end) = find_handshake_match_end(accum, patterns) {
            let matched = accum[..end].to_string();
            accum.drain(..end);
            return Ok(matched);
        }
        if Instant::now() >= deadline {
            break;
        }

        match stream.read(&mut buf) {
            Ok(0) => {
                return Err(SessionOutcome::TransientError(
                    "Server closed connection during handshake".to_string(),
                ));
            }
            Ok(n) => {
                let prev_len = accum.len();
                utf8_dec.decode_chunk(&buf[..n], accum);
                let mut check_start = prev_len.saturating_sub(9);
                while check_start > 0 && !accum.is_char_boundary(check_start) {
                    check_start -= 1;
                }
                if contains_forbidden_xml_decl(&accum[check_start..]) {
                    return Err(SessionOutcome::TransientError(
                        "Rejected XML DOCTYPE/ENTITY declaration from server".to_string(),
                    ));
                }
                if accum.len() > MAX_HANDSHAKE_BUFFER {
                    return Err(SessionOutcome::TransientError(
                        "XMPP handshake buffer exceeded cap".to_string(),
                    ));
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                return Err(SessionOutcome::TransientError(format!(
                    "Handshake read error: {}",
                    e
                )));
            }
        }
    }

    Err(SessionOutcome::TransientError(format!(
        "XMPP handshake timed out waiting for {:?} (received: {})",
        patterns,
        accum.chars().take(120).collect::<String>()
    )))
}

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

fn tls_handshake_with_cancel(
    connector: &TlsConnector,
    domain: &str,
    tcp: std::net::TcpStream,
    cmd_rx: &Receiver<XmppCommand>,
    pending_cmds: &mut Vec<XmppCommand>,
    label: &str,
) -> Result<native_tls::TlsStream<std::net::TcpStream>, SessionOutcome> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut res = connector.connect(domain, tcp);
    loop {
        match res {
            Ok(tls) => return Ok(tls),
            Err(native_tls::HandshakeError::WouldBlock(mid)) => {
                match cmd_rx.try_recv() {
                    Ok(XmppCommand::Disconnect) | Err(TryRecvError::Disconnected) => {
                        return Err(SessionOutcome::CleanDisconnect);
                    }
                    Ok(other) => pending_cmds.push(other),
                    Err(TryRecvError::Empty) => {}
                }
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

fn elem_has_xmlns(elem: &XmlElement, ns: &str) -> bool {
    if elem.attr("xmlns") == Some(ns) {
        return true;
    }
    elem.children.iter().any(|c| elem_has_xmlns(c, ns))
}

// ============================================================================
// XmppService
// ============================================================================

pub struct XmppService {
    pub state: XmppConnectionState,
    pub messages: VecDeque<XmppMessage>,
    pub total_messages_received: u64,
    pub joined_rooms: Vec<String>,
    pub bookmarked_rooms: BTreeMap<String, XmppMucRoom>,
    pub directory_rooms: BTreeMap<String, XmppMucRoom>,
    pub roster: BTreeMap<String, XmppRosterContact>,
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
    pub jid: String,
    pub password: String,
    pub host_override: String,
    pub port: u16,
    pub direct_tls: bool,
    pub allow_self_signed: bool,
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

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn set_repaint_callback(&mut self, cb: Arc<dyn Fn() + Send + Sync>) {
        self.repaint_cb = Some(cb);
    }

    pub fn push_message(&mut self, msg: XmppMessage) {
        self.messages.push_front(msg);
        while self.messages.len() > MAX_XMPP_MESSAGES {
            self.messages.pop_back();
        }
        self.total_messages_received = self.total_messages_received.saturating_add(1);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn set_client_identity(&mut self, resource: &str, nickname: &str) {
        let r = resource.trim();
        self.resource = if r.is_empty() {
            "AURA-Standard".to_string()
        } else {
            r.to_string()
        };
        self.default_nick = nickname.trim().to_string();
    }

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

    pub fn refresh_directory(&self) {
        if let Some(ref tx) = self.cmd_tx
            && !self.own_domain.is_empty()
        {
            let _ = tx.try_send(XmppCommand::RefreshDirectory {
                conference_host: format!("conference.{}", self.own_domain),
            });
        }
    }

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
        }
    }

    pub fn poll(&mut self) -> Vec<XmppMessage> {
        let mut newly_received = Vec::new();
        let Some(rx) = self.ev_rx.take() else {
            return newly_received;
        };
        let mut disconnected = false;
        loop {
            let ev = match rx.try_recv() {
                Ok(ev) => ev,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            };
            self.revision = self.revision.wrapping_add(1);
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
                    for r in rooms {
                        if self.directory_rooms.len() >= MAX_XMPP_DIRECTORY
                            && !self.directory_rooms.contains_key(&r.jid)
                        {
                            break;
                        }
                        self.directory_rooms.insert(r.jid.clone(), r);
                    }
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
        if !disconnected {
            self.ev_rx = Some(rx);
        }
        newly_received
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

fn apply_room_cmd_to_state(
    cmd: &XmppCommand,
    session_rooms: &mut Vec<(String, String)>,
    eff_default_nick: &str,
) {
    match cmd {
        XmppCommand::JoinRoom { room_jid, nick } => {
            let eff_nick = if nick.trim().is_empty() {
                eff_default_nick
            } else {
                nick.trim()
            };
            upsert_session_room(session_rooms, room_jid, eff_nick);
        }
        XmppCommand::LeaveRoom { room_jid, .. } => {
            session_rooms.retain(|(rj, _)| !rj.eq_ignore_ascii_case(room_jid));
        }
        _ => {}
    }
}

fn run_xmpp_session_loop(
    cfg: &XmppSessionConfig<'_>,
    cmd_rx: &Receiver<XmppCommand>,
    emitter: XmppEventEmitter<'_>,
) -> Result<(), String> {
    let Some((user, domain)) = cfg.params.jid.split_once('@') else {
        return Err("Invalid JID format (expected user@domain)".to_string());
    };
    let eff_default_nick = if cfg.default_nick.trim().is_empty() {
        user
    } else {
        cfg.default_nick.trim()
    };

    let mut session_rooms: Vec<(String, String)> = Vec::new();
    for r in &cfg.params.auto_rooms {
        let trimmed = r.trim();
        if !trimmed.is_empty() {
            upsert_session_room(&mut session_rooms, trimmed, eff_default_nick);
        }
    }
    let default_bcast = format!("broadcasts@conference.{}", domain);
    upsert_session_room(&mut session_rooms, &default_bcast, eff_default_nick);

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
        match run_xmpp_single_session(
            cfg,
            cmd_rx,
            emitter,
            &mut session_rooms,
            &mut pending_cmds,
            &mut was_connected,
        ) {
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
                let wait_until = Instant::now() + Duration::from_secs(backoff_secs);
                while Instant::now() < wait_until {
                    match cmd_rx.try_recv() {
                        Ok(XmppCommand::Disconnect) | Err(TryRecvError::Disconnected) => {
                            return Ok(());
                        }
                        Ok(other) => {
                            apply_room_cmd_to_state(&other, &mut session_rooms, eff_default_nick);
                            if matches!(
                                other,
                                XmppCommand::JoinRoom { .. } | XmppCommand::LeaveRoom { .. }
                            ) {
                                pending_cmds.push(other);
                            }
                        }
                        Err(TryRecvError::Empty) => {}
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                backoff_secs = (backoff_secs * 2).min(15);
            }
        }
    }
}

struct ConnectSessionResult {
    tls: native_tls::TlsStream<std::net::TcpStream>,
    bound_bare_jid: String,
    accum: String,
    utf8_dec: Utf8StreamDecoder,
}

fn xmpp_connect_and_auth(
    cfg: &XmppSessionConfig<'_>,
    user: &str,
    domain: &str,
    cmd_rx: &Receiver<XmppCommand>,
    session_rooms: &[(String, String)],
    pending_cmds: &mut Vec<XmppCommand>,
    emitter: XmppEventEmitter<'_>,
) -> Result<ConnectSessionResult, SessionOutcome> {
    let bare_jid = format!("{}@{}", user, domain);
    let host_override = cfg.params.host_override.trim();
    let connect_host = if host_override.is_empty() {
        domain
    } else {
        host_override
    };
    let port = cfg.params.port;
    let direct_tls = cfg.params.direct_tls;

    // OPSEC: Do not log full pilot JID
    emitter.emit(
        XmppEvent::SystemLog(format!(
            "Connecting to {}:{} ({})...",
            connect_host,
            port,
            if direct_tls || port == 5223 {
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

    let stream_open = format!(
        "<?xml version='1.0'?><stream:stream to='{}' xmlns='jabber:client' xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>",
        xml_escape(domain)
    );

    let tls_connector = TlsConnector::builder()
        .danger_accept_invalid_certs(cfg.params.allow_self_signed)
        .build()
        .map_err(|e| {
            let msg = format!("TLS init failed: {}", e);
            log_diagnostic_error(AuraErrorCode::XmppTlsError, "xmpp_connect_and_auth", &msg);
            SessionOutcome::FatalError(msg)
        })?;

    // 1 & 2. Establish mandatory TLS (Direct TLS or STARTTLS) before SASL PLAIN
    let mut tls = if direct_tls || port == 5223 {
        tls_handshake_with_cancel(
            &tls_connector,
            domain,
            tcp,
            cmd_rx,
            pending_cmds,
            "Direct TLS handshake failed",
        )?
    } else {
        let mut tcp_accum = String::new();
        let mut tcp_dec = Utf8StreamDecoder::new();
        tls_write_and_flush(&mut tcp, stream_open.as_bytes())
            .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
        let initial = read_until_any(
            &mut tcp,
            &mut tcp_accum,
            &mut tcp_dec,
            cmd_rx,
            pending_cmds,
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
        tls_write_and_flush(
            &mut tcp,
            b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>",
        )
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
        let proceed = read_until_any(
            &mut tcp,
            &mut tcp_accum,
            &mut tcp_dec,
            cmd_rx,
            pending_cmds,
            &["<proceed", "<failure"],
            Duration::from_secs(8),
        )?;
        if !proceed.contains("<proceed") {
            let msg = "STARTTLS rejected by server".to_string();
            log_diagnostic_error(AuraErrorCode::XmppTlsError, "xmpp_connect_and_auth", &msg);
            return Err(SessionOutcome::FatalError(msg));
        }
        tls_handshake_with_cancel(
            &tls_connector,
            domain,
            tcp,
            cmd_rx,
            pending_cmds,
            "TLS handshake failed",
        )?
    };

    // Single shared stream accumulator & UTF-8 decoder carried directly into run_xmpp_single_session
    let mut accum = String::new();
    let mut utf8_dec = Utf8StreamDecoder::new();

    // 3. Re-open stream over TLS & SASL PLAIN auth (only ever over active TLS stream)
    emitter.emit(
        XmppEvent::StateChanged(XmppConnectionState::Authenticating),
        true,
    );
    tls_write_and_flush(&mut tls, stream_open.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    read_until_any(
        &mut tls,
        &mut accum,
        &mut utf8_dec,
        cmd_rx,
        pending_cmds,
        &[
            "</stream:features>",
            "</features>",
            "<stream:features/>",
            "<features/>",
            "<mechanisms",
        ],
        Duration::from_secs(8),
    )?;

    {
        let raw_len = 1 + user.len() + 1 + cfg.password.len();
        let mut auth_plain = Zeroizing::new(Vec::with_capacity(raw_len));
        auth_plain.push(0);
        auth_plain.extend_from_slice(user.as_bytes());
        auth_plain.push(0);
        auth_plain.extend_from_slice(cfg.password.as_bytes());

        let b64_len = base64::encoded_len(auth_plain.len(), true).unwrap_or(raw_len * 2 + 4);
        let prefix = b"<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>";
        let suffix = b"</auth>";
        let mut auth_stanza =
            Zeroizing::new(Vec::with_capacity(prefix.len() + b64_len + suffix.len()));
        auth_stanza.extend_from_slice(prefix);
        let start = auth_stanza.len();
        auth_stanza.resize(start + b64_len, 0);
        let written = base64::engine::general_purpose::STANDARD
            .encode_slice(&auth_plain[..], &mut auth_stanza[start..])
            .unwrap_or(0);
        auth_stanza.truncate(start + written);
        auth_stanza.extend_from_slice(suffix);

        let write_res = tls_write_and_flush(&mut tls, &auth_stanza);
        drop(auth_plain);
        drop(auth_stanza);
        write_res.map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    }

    let auth_resp = read_until_any(
        &mut tls,
        &mut accum,
        &mut utf8_dec,
        cmd_rx,
        pending_cmds,
        &["<success", "<failure"],
        Duration::from_secs(10),
    )?;
    if !auth_resp.contains("<success") {
        let msg = "SASL authentication failed (credentials redacted)".to_string();
        log_diagnostic_error(AuraErrorCode::XmppAuthFailed, "xmpp_connect_and_auth", &msg);
        return Err(SessionOutcome::FatalError(msg));
    }

    // 4. Re-open stream, bind resource, establish session, request roster/bookmarks/directory
    tls_write_and_flush(&mut tls, stream_open.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    read_until_any(
        &mut tls,
        &mut accum,
        &mut utf8_dec,
        cmd_rx,
        pending_cmds,
        &[
            "</stream:features>",
            "</features>",
            "<stream:features/>",
            "<features/>",
            "<bind",
        ],
        Duration::from_secs(8),
    )?;

    let bind_res = if cfg.resource.trim().is_empty() {
        "AURA-Standard"
    } else {
        cfg.resource.trim()
    };
    let bind_iq = format!(
        "<iq type='set' id='aura_bind'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>{}</resource></bind></iq>",
        xml_escape(bind_res)
    );
    tls_write_and_flush(&mut tls, bind_iq.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(e.to_string()))?;
    let bind_resp = read_until_any(
        &mut tls,
        &mut accum,
        &mut utf8_dec,
        cmd_rx,
        pending_cmds,
        &["</iq>"],
        Duration::from_secs(8),
    )?;
    let bound_bare_jid = extract_xml_tag_body(&bind_resp, "jid")
        .map(|j| j.split('/').next().unwrap_or(&j).to_string())
        .unwrap_or(bare_jid);

    let muc_host = format!("conference.{}", domain);
    let init_stanzas = format!(
        "<iq type='set' id='aura_sess'><session xmlns='urn:ietf:params:xml:ns:xmpp-session'/></iq>\
         <presence><show>available</show><status>A.U.R.A. Online</status><priority>1</priority></presence>\
         <iq type='get' id='roster_init'><query xmlns='jabber:iq:roster'/></iq>\
         <iq type='get' id='bm_init'><query xmlns='jabber:iq:private'><storage xmlns='storage:bookmarks'/></query></iq>\
         <iq to='{}' type='get' id='disco_muc'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>",
        xml_escape(&muc_host)
    );
    tls_write_and_flush(&mut tls, init_stanzas.as_bytes())
        .map_err(|e| SessionOutcome::TransientError(format!("Post-auth write failed: {}", e)))?;

    emitter.emit(
        XmppEvent::StateChanged(XmppConnectionState::Connected),
        true,
    );
    emitter.emit(
        XmppEvent::SystemLog("Connected with TLS & authenticated (RFC 6120/6121).".to_string()),
        false,
    );

    for (r, nick) in session_rooms {
        let join = format!(
            "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
            xml_escape(r),
            xml_escape(nick)
        );
        tls_write_and_flush(&mut tls, join.as_bytes()).map_err(|e| {
            SessionOutcome::TransientError(format!("Room join write failed: {}", e))
        })?;
        emitter.emit(XmppEvent::RoomJoined(r.clone()), false);
    }

    Ok(ConnectSessionResult {
        tls,
        bound_bare_jid,
        accum,
        utf8_dec,
    })
}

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
            let eff_nick = if nick.trim().is_empty() {
                eff_default_nick
            } else {
                nick.trim()
            };
            upsert_session_room(session_rooms, &room_jid, eff_nick);
            let stanza = format!(
                "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
                xml_escape(&room_jid),
                xml_escape(eff_nick)
            );
            if let Err(e) = tls_write_and_flush(tls, stanza.as_bytes()) {
                return Some(SessionOutcome::TransientError(format!(
                    "JoinRoom write failed: {}",
                    e
                )));
            }
            None
        }
        XmppCommand::LeaveRoom { room_jid, nick } => {
            let eff_nick = if nick.trim().is_empty() {
                eff_default_nick
            } else {
                nick.trim()
            };
            session_rooms.retain(|(rj, _)| !rj.eq_ignore_ascii_case(&room_jid));
            let stanza = format!(
                "<presence to='{}/{}' type='unavailable'/>",
                xml_escape(&room_jid),
                xml_escape(eff_nick)
            );
            if let Err(e) = tls_write_and_flush(tls, stanza.as_bytes()) {
                return Some(SessionOutcome::TransientError(format!(
                    "LeaveRoom write failed: {}",
                    e
                )));
            }
            None
        }
        XmppCommand::RefreshDirectory { conference_host } => {
            let stanza = format!(
                "<iq to='{}' type='get' id='disco_muc'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>",
                xml_escape(&conference_host)
            );
            if let Err(e) = tls_write_and_flush(tls, stanza.as_bytes()) {
                return Some(SessionOutcome::TransientError(format!(
                    "RefreshDirectory write failed: {}",
                    e
                )));
            }
            None
        }
        XmppCommand::SendMessage { to, body, is_muc } => {
            let mtype = if is_muc { "groupchat" } else { "chat" };
            let stanza = format!(
                "<message to='{}' type='{}'><body>{}</body></message>",
                xml_escape(&to),
                mtype,
                xml_escape(&body)
            );
            if let Err(e) = tls_write_and_flush(tls, stanza.as_bytes()) {
                return Some(SessionOutcome::TransientError(format!(
                    "Message write failed: {}",
                    e
                )));
            }
            None
        }
    }
}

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

fn xmpp_handle_iq(
    tls: &mut native_tls::TlsStream<std::net::TcpStream>,
    elem: &XmlElement,
    ctx: &XmppSessionCtx<'_>,
    session_rooms: &mut Vec<(String, String)>,
    emitter: XmppEventEmitter<'_>,
) -> Result<bool, SessionOutcome> {
    let iq_type = elem.attr("type").unwrap_or("");
    let iq_id = elem.attr("id").unwrap_or("");
    let from = elem.attr("from").unwrap_or("");
    let to_attr = if from.is_empty() {
        String::new()
    } else {
        format!(" to='{}'", xml_escape(from))
    };

    if iq_type.eq_ignore_ascii_case("get") {
        if elem_has_xmlns(elem, "urn:xmpp:ping") || elem.child("ping").is_some() {
            let pong = format!("<iq{} id='{}' type='result'/>", to_attr, xml_escape(iq_id));
            tls_write_and_flush(tls, pong.as_bytes())
                .map_err(|e| SessionOutcome::TransientError(format!("Pong write failed: {}", e)))?;
        } else if elem_has_xmlns(elem, "jabber:iq:version") {
            let ver = format!(
                "<iq{} id='{}' type='result'><query xmlns='jabber:iq:version'><name>A.U.R.A.</name><version>{}</version><os>{}</os></query></iq>",
                to_attr,
                xml_escape(iq_id),
                xml_escape(crate::core::version::APP_VERSION),
                xml_escape(std::env::consts::OS)
            );
            tls_write_and_flush(tls, ver.as_bytes()).map_err(|e| {
                SessionOutcome::TransientError(format!("Version reply write failed: {}", e))
            })?;
        } else if elem_has_xmlns(elem, "http://jabber.org/protocol/disco#info") {
            let disco = format!(
                "<iq{} id='{}' type='result'><query xmlns='http://jabber.org/protocol/disco#info'><identity category='client' type='pc' name='A.U.R.A.'/><feature var='http://jabber.org/protocol/disco#info'/><feature var='http://jabber.org/protocol/muc'/><feature var='urn:xmpp:ping'/><feature var='jabber:iq:version'/></query></iq>",
                to_attr,
                xml_escape(iq_id)
            );
            tls_write_and_flush(tls, disco.as_bytes()).map_err(|e| {
                SessionOutcome::TransientError(format!("Disco reply write failed: {}", e))
            })?;
        } else if !iq_id.is_empty() {
            let err_reply = format!(
                "<iq{} id='{}' type='error'><error type='cancel'><feature-not-implemented xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
                to_attr,
                xml_escape(iq_id)
            );
            tls_write_and_flush(tls, err_reply.as_bytes()).map_err(|e| {
                SessionOutcome::TransientError(format!("IQ error write failed: {}", e))
            })?;
        }
    } else if iq_type.eq_ignore_ascii_case("set") {
        let from_bare = from.split('/').next().unwrap_or("").trim();
        let authorized =
            from_bare.is_empty() || from_bare.eq_ignore_ascii_case(ctx.bound_bare_jid.trim());
        if elem_has_xmlns(elem, "jabber:iq:roster") && authorized {
            xmpp_emit_roster_items(elem, emitter);
            let ack = format!("<iq{} id='{}' type='result'/>", to_attr, xml_escape(iq_id));
            tls_write_and_flush(tls, ack.as_bytes()).map_err(|e| {
                SessionOutcome::TransientError(format!("Roster ack write failed: {}", e))
            })?;
        } else if !iq_id.is_empty() {
            let err_reply = format!(
                "<iq{} id='{}' type='error'><error type='auth'><forbidden xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
                to_attr,
                xml_escape(iq_id)
            );
            tls_write_and_flush(tls, err_reply.as_bytes()).map_err(|e| {
                SessionOutcome::TransientError(format!("IQ auth error write failed: {}", e))
            })?;
        }
    } else if iq_type.eq_ignore_ascii_case("result") || iq_type.eq_ignore_ascii_case("error") {
        if iq_id.starts_with("aura_ping_") {
            return Ok(true);
        }
        if iq_type.eq_ignore_ascii_case("result") {
            if iq_id == "roster_init" || elem_has_xmlns(elem, "jabber:iq:roster") {
                xmpp_emit_roster_items(elem, emitter);
            }
            if iq_id == "bm_init" || elem_has_xmlns(elem, "storage:bookmarks") {
                for conf in elem.find_all_descendants("conference") {
                    if let Some(conf_jid) = conf.attr("jid") {
                        let name = conf
                            .attr("name")
                            .filter(|n| !n.is_empty())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| {
                                conf_jid.split('@').next().unwrap_or(conf_jid).to_string()
                            });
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
                        if autojoin {
                            let already_joined = session_rooms
                                .iter()
                                .any(|(rj, _)| rj.eq_ignore_ascii_case(conf_jid));
                            if !already_joined {
                                upsert_session_room(session_rooms, conf_jid, ctx.eff_default_nick);
                                let join = format!(
                                    "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
                                    xml_escape(conf_jid),
                                    xml_escape(ctx.eff_default_nick)
                                );
                                tls_write_and_flush(tls, join.as_bytes()).map_err(|e| {
                                    SessionOutcome::TransientError(format!(
                                        "Autojoin write failed: {}",
                                        e
                                    ))
                                })?;
                                emitter.emit(XmppEvent::RoomJoined(conf_jid.to_string()), false);
                            }
                        }
                    }
                }
            }
            if iq_id == "disco_muc"
                || elem_has_xmlns(elem, "http://jabber.org/protocol/disco#items")
            {
                let mut rooms = Vec::new();
                for item in elem.find_all_descendants("item") {
                    if let Some(room_jid) = item.attr("jid")
                        && room_jid.contains('@')
                    {
                        let name = item
                            .attr("name")
                            .filter(|n| !n.is_empty())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| {
                                room_jid.split('@').next().unwrap_or(room_jid).to_string()
                            });
                        rooms.push(XmppMucRoom {
                            jid: room_jid.to_string(),
                            name,
                            is_bookmarked: false,
                            is_directory: true,
                        });
                    }
                }
                if !rooms.is_empty() {
                    emitter.emit(XmppEvent::DirectoryDiscovered(rooms), false);
                }
            }
        }
    }
    Ok(false)
}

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
        Err(XmlError::ForbiddenDtd) => {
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
            return None;
        }
        Err(XmlError::StanzaTooLarge) => {
            log_diagnostic_error(
                AuraErrorCode::XmppProtocolError,
                "run_xmpp_single_session",
                "XMPP stanza exceeded 256 KiB safety cap",
            );
            return Some(SessionOutcome::TransientError(
                "XMPP stanza exceeded 256 KiB safety cap".to_string(),
            ));
        }
        Err(XmlError::DepthExceeded) => {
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
            return None;
        }
        Err(_) => return None,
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
    let eff_default_nick = if cfg.default_nick.trim().is_empty() {
        user
    } else {
        cfg.default_nick.trim()
    };

    let ConnectSessionResult {
        mut tls,
        bound_bare_jid,
        mut accum,
        mut utf8_dec,
    } = match xmpp_connect_and_auth(
        cfg,
        user,
        domain,
        cmd_rx,
        session_rooms,
        pending_cmds,
        emitter,
    ) {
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
    let mut last_keepalive = Instant::now();
    let mut pending_ping_since: Option<Instant> = None;
    let mut ping_seq: u64 = 1;

    for cmd in pending_cmds.drain(..) {
        if let Some(outcome) =
            xmpp_handle_outbound_cmd(&mut tls, cmd, eff_default_nick, session_rooms)
        {
            return outcome;
        }
    }

    loop {
        if let Some(since) = pending_ping_since
            && since.elapsed() >= PING_LIVENESS_TIMEOUT
        {
            return SessionOutcome::TransientError(
                "XEP-0199 keepalive ping timeout (connection lost)".to_string(),
            );
        }

        if last_keepalive.elapsed() >= KEEPALIVE_INTERVAL {
            last_keepalive = Instant::now();
            let ping = format!(
                " <iq type='get' to='{}' id='aura_ping_{}'><ping xmlns='urn:xmpp:ping'/></iq>",
                xml_escape(domain),
                ping_seq
            );
            ping_seq += 1;
            if let Err(e) = tls_write_and_flush(&mut tls, ping.as_bytes()) {
                return SessionOutcome::TransientError(format!("Keepalive write failed: {}", e));
            }
            if pending_ping_since.is_none() {
                pending_ping_since = Some(Instant::now());
            }
        }

        loop {
            match cmd_rx.try_recv() {
                Ok(cmd) => {
                    if let Some(outcome) =
                        xmpp_handle_outbound_cmd(&mut tls, cmd, eff_default_nick, session_rooms)
                    {
                        return outcome;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = tls_write_and_flush(&mut tls, b"</stream:stream>");
                    return SessionOutcome::CleanDisconnect;
                }
            }
        }

        if !accum.is_empty()
            && let Some(outcome) = xmpp_drain_stanzas(
                &mut tls,
                &mut accum,
                &ctx,
                session_rooms,
                emitter,
                &mut pending_ping_since,
            )
        {
            return outcome;
        }

        match tls.read(&mut buf) {
            Ok(0) => {
                return SessionOutcome::TransientError("Remote server closed stream".to_string());
            }
            Ok(n) => {
                utf8_dec.decode_chunk(&buf[..n], &mut accum);
                if accum.len() > MAX_RECV_BUFFER {
                    return SessionOutcome::TransientError(
                        "XMPP recv buffer exceeded 1 MiB".to_string(),
                    );
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(e) => return SessionOutcome::TransientError(format!("Stream read error: {}", e)),
        }
    }
}
