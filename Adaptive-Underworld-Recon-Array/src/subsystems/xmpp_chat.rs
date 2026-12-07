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

use crate::core::error_handler::{log_diagnostic_error, AuraErrorCode};
use crate::core::xml_parser::{self, XmlElement, XmlError};
use crate::subsystems::voip_mumble::connect_tcp_with_timeout;
use base64::Engine;
use chrono::Utc;
use crossbeam_channel::{unbounded, Receiver, Sender};
use native_tls::TlsConnector;
use regex::Regex;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

const MAX_HANDSHAKE_BUFFER: usize = 256 * 1024;
const MAX_RECV_BUFFER: usize = 1024 * 1024;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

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
    JoinRoom { room_jid: String, nick: String },
    LeaveRoom { room_jid: String, nick: String },
    RefreshDirectory { conference_host: String },
    SendMessage { to: String, body: String, is_muc: bool },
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
        )
        .unwrap(),
        stand_down: Regex::new(r"(?i)\b(?:stand\s*down|standdown|cancelled|disperse|op\s*over)\b").unwrap(),
        cta: Regex::new(r"(?i)\b(?:cta|call to arms|max dudes|max numbers|all hands|red pen|red alert|emergency)\b").unwrap(),
        strat: Regex::new(r"(?i)\b(?:stratop|strat op|strategic(?:\s*op)?|objective|timer|hull timer|armor timer|ihub|keepstar|node war)\b").unwrap(),
        formup: Regex::new(r"(?i)\b(?:formup|form up|forming|fleet up|x up|pap|doctrine|staging|forumup)\b").unwrap(),
        intel: Regex::new(r"(?i)\b(?:intel|hostile|cyno|spike|neutral|camp|roam)\b").unwrap(),
        fc: Regex::new(r"(?i)(?:fc(?:\s*name)?|fleet\s*commander(?:\s*name)?|commander)\s*[:\-/]\s*([^\n\r]+)").unwrap(),
        doctrine: Regex::new(r"(?i)(?:doctrine|ships?|comp|bring)\s*:\s*([^\n\r]+)").unwrap(),
        location: Regex::new(
            r"(?i)(?:formup(?:\s*location)?|forumup(?:\s*location)?|loc(?:ation)?|staging(?:\s*system)?|stage|dest(?:ination)?|target(?:\s*system)?|system|move\s*to)\s*[:\-/]\s*([A-Za-z0-9\- ]+)",
        )
        .unwrap(),
        pap: Regex::new(r"(?i)(?:pap(?:\s*type)?|fatigue|link)\s*:\s*(https?://[^\s]+|[A-Za-z0-9\- ]+)").unwrap(),
        mumble: Regex::new(r"(?i)(?:comms?|mumble|ts3?|voice)\s*:\s*([^\n\r]+)").unwrap(),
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

/// Parse structured New Eden alliance broadcast pings (FC, doctrine, staging, comms, PAP).
pub fn parse_broadcast_ping(body: &str) -> Option<BroadcastPing> {
    let re = ping_regexes();
    let is_broadcast = re.header.is_match(body)
        || re.stand_down.is_match(body)
        || re.cta.is_match(body)
        || re.strat.is_match(body)
        || re.formup.is_match(body);
    if !is_broadcast {
        return None;
    }

    let urgency = classify_ping_urgency(body);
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
        .filter(|s| !s.is_empty() && !matches!(s.to_ascii_lowercase().as_str(), "unknown" | "n/a" | "none"))
        .unwrap_or_default();

    let staging_system = re
        .location
        .captures(body)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().split_whitespace().next())
        .map(|tok| tok.trim_matches(|c| matches!(c, '(' | ')' | ',' | '.')).to_ascii_uppercase())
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
        let data = crate::core::eve_data::eve_data();
        let mut normalized_hulls: Vec<String> = Vec::new();
        for part in raw_doctrine.split(['/', ',', '+', '&']) {
            let p = part.trim();
            if let Some((canon, _)) = data.lookup_ship(p) {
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

    Some(BroadcastPing {
        staging_system,
        doctrine,
        fc_name,
        mumble_channel,
        pap_link,
        urgency: Some(urgency),
    })
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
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
        self.pending.extend_from_slice(bytes);
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(e) => {
                    let valid_up_to = e.valid_up_to();
                    if valid_up_to > 0 {
                        // SAFETY: `std::str::from_utf8` verified `..valid_up_to` is valid UTF-8.
                        let prefix =
                            unsafe { std::str::from_utf8_unchecked(&self.pending[..valid_up_to]) };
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
                if let Ok(elem) = xml_parser::parse_xml_element(&stanza) {
                    if elem.local_name() == "message" {
                        return Some(stanza);
                    }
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

fn read_until_any<R: Read>(
    stream: &mut R,
    patterns: &[&str],
    timeout: Duration,
) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    let mut accum = String::new();
    let mut utf8_dec = Utf8StreamDecoder::new();
    let mut buf = [0u8; 4096];

    while Instant::now() < deadline {
        match stream.read(&mut buf) {
            Ok(0) => return Err("Server closed connection during handshake".to_string()),
            Ok(n) => {
                let prev_len = accum.len();
                utf8_dec.decode_chunk(&buf[..n], &mut accum);
                if contains_forbidden_xml_decl(&accum[prev_len..])
                    || contains_forbidden_xml_decl(&accum)
                {
                    return Err("Rejected XML DOCTYPE/ENTITY declaration from server".to_string());
                }
                if accum.len() > MAX_HANDSHAKE_BUFFER {
                    return Err("XMPP handshake buffer exceeded cap".to_string());
                }
                if patterns.iter().any(|p| accum.contains(p)) {
                    return Ok(accum);
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("Handshake read error: {}", e)),
        }
    }
    Err(format!(
        "XMPP handshake timed out waiting for {:?} (received: {})",
        patterns,
        accum.chars().take(120).collect::<String>()
    ))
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
}

impl Default for XmppService {
    fn default() -> Self {
        Self::new()
    }
}

impl XmppService {
    pub fn new() -> Self {
        Self {
            state: XmppConnectionState::Disconnected,
            messages: VecDeque::with_capacity(500),
            joined_rooms: Vec::new(),
            bookmarked_rooms: BTreeMap::new(),
            directory_rooms: BTreeMap::new(),
            roster: BTreeMap::new(),
            logs: VecDeque::with_capacity(200),
            cmd_tx: None,
            ev_rx: None,
            own_jid: String::new(),
            own_domain: String::new(),
            resource: "AURA-Standard".to_string(),
            default_nick: String::new(),
        }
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

    #[allow(clippy::too_many_arguments)]
    pub fn connect(
        &mut self,
        jid: String,
        mut password: String,
        host_override: String,
        port: u16,
        direct_tls: bool,
        allow_self_signed: bool,
        auto_rooms: Vec<String>,
    ) {
        self.disconnect();
        let (cmd_tx, cmd_rx) = unbounded();
        let (ev_tx, ev_rx) = unbounded();
        self.cmd_tx = Some(cmd_tx);
        self.ev_rx = Some(ev_rx);
        self.own_jid = jid.clone();
        self.own_domain = jid.split_once('@').map(|(_, d)| d.to_string()).unwrap_or_default();
        self.state = XmppConnectionState::Connecting;

        let resource = self.resource.clone();
        let default_nick = self.default_nick.clone();
        thread::spawn(move || {
            let res = run_xmpp_session_loop(
                &jid,
                &password,
                &host_override,
                port,
                direct_tls,
                allow_self_signed,
                &auto_rooms,
                &resource,
                &default_nick,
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
                    let _ = ev_tx.send(XmppEvent::StateChanged(XmppConnectionState::Disconnected));
                }
                Err(e) => {
                    let _ = ev_tx.send(XmppEvent::SystemLog(format!("XMPP error: {}", e)));
                    let _ = ev_tx.send(XmppEvent::StateChanged(XmppConnectionState::Error(e)));
                }
            }
        });
    }

    pub fn disconnect(&mut self) {
        if let Some(tx) = self.cmd_tx.take() {
            let _ = tx.send(XmppCommand::Disconnect);
        }
        self.state = XmppConnectionState::Disconnected;
        self.joined_rooms.clear();
        self.bookmarked_rooms.clear();
        self.directory_rooms.clear();
        self.roster.clear();
    }

    pub fn join_room(&mut self, room_jid: &str, nick: &str) {
        let r = room_jid.trim();
        if r.is_empty() {
            return;
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(XmppCommand::JoinRoom {
                room_jid: r.to_string(),
                nick: nick.to_string(),
            });
            if !self.joined_rooms.iter().any(|existing| existing.eq_ignore_ascii_case(r)) {
                self.joined_rooms.push(r.to_string());
            }
        }
    }

    pub fn leave_room(&mut self, room_jid: &str, nick: &str) {
        let r = room_jid.trim();
        self.joined_rooms.retain(|existing| !existing.eq_ignore_ascii_case(r));
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(XmppCommand::LeaveRoom {
                room_jid: r.to_string(),
                nick: nick.to_string(),
            });
        }
    }

    pub fn refresh_directory(&self) {
        if let Some(ref tx) = self.cmd_tx {
            if !self.own_domain.is_empty() {
                let _ = tx.send(XmppCommand::RefreshDirectory {
                    conference_host: format!("conference.{}", self.own_domain),
                });
            }
        }
    }

    pub fn send_message(&mut self, to: &str, body: &str, is_muc: bool) {
        let target = to.trim();
        let text = body.trim();
        if target.is_empty() || text.is_empty() {
            return;
        }
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(XmppCommand::SendMessage {
                to: target.to_string(),
                body: text.to_string(),
                is_muc,
            });
            // Register DM peer in roster and echo DM locally (MUC servers echo groupchats)
            if !is_muc {
                let bare = target.split('/').next().unwrap_or(target).to_string();
                self.roster.entry(bare.clone()).or_insert_with(|| XmppRosterContact {
                    jid: bare.clone(),
                    name: bare.split('@').next().unwrap_or(&bare).to_string(),
                    group: "Direct Messages".to_string(),
                    presence: "available".to_string(),
                    is_direct_chat: true,
                });
                let sender = self
                    .own_jid
                    .split('@')
                    .next()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("You")
                    .to_string();
                let urgency = classify_ping_urgency(text);
                let broadcast = parse_broadcast_ping(text);
                self.messages.push_front(XmppMessage {
                    timestamp: Utc::now().format("%H:%M:%S").to_string(),
                    room_or_peer: bare,
                    sender,
                    body: text.to_string(),
                    urgency,
                    is_muc: false,
                    is_self: true,
                    broadcast,
                });
                while self.messages.len() > 500 {
                    self.messages.pop_back();
                }
            }
        }
    }

    pub fn poll(&mut self) -> Vec<XmppMessage> {
        let mut newly_received = Vec::new();
        let Some(ref rx) = self.ev_rx else {
            return newly_received;
        };
        while let Ok(ev) = rx.try_recv() {
            match ev {
                XmppEvent::StateChanged(st) => {
                    self.state = st;
                }
                XmppEvent::MessageReceived(msg) => {
                    newly_received.push(msg.clone());
                    self.messages.push_front(msg);
                    while self.messages.len() > 500 {
                        self.messages.pop_back();
                    }
                }
                XmppEvent::RoomJoined(room) => {
                    if !self.joined_rooms.iter().any(|r| r.eq_ignore_ascii_case(&room)) {
                        self.joined_rooms.push(room);
                    }
                }
                XmppEvent::RosterUpdated(contact) => {
                    self.roster.insert(contact.jid.clone(), contact);
                }
                XmppEvent::PresenceUpdated { bare_jid, presence } => {
                    if let Some(c) = self.roster.get_mut(&bare_jid) {
                        c.presence = presence;
                    }
                }
                XmppEvent::BookmarkDiscovered(room) => {
                    self.bookmarked_rooms.insert(room.jid.clone(), room);
                }
                XmppEvent::DirectoryDiscovered(rooms) => {
                    for r in rooms {
                        if self.directory_rooms.len() >= 500 && !self.directory_rooms.contains_key(&r.jid) {
                            break;
                        }
                        self.directory_rooms.insert(r.jid.clone(), r);
                    }
                }
                XmppEvent::SystemLog(line) => {
                    self.logs
                        .push_front(format!("[{}] {}", Utc::now().format("%H:%M:%S"), line));
                    while self.logs.len() > 150 {
                        self.logs.pop_back();
                    }
                }
            }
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

#[allow(clippy::too_many_arguments)]
fn run_xmpp_session_loop(
    jid: &str,
    password: &str,
    host_override: &str,
    port: u16,
    direct_tls: bool,
    allow_self_signed: bool,
    auto_rooms: &[String],
    resource: &str,
    default_nick: &str,
    cmd_rx: &Receiver<XmppCommand>,
    ev_tx: &Sender<XmppEvent>,
) -> Result<(), String> {
    let mut backoff_secs = 1u64;
    loop {
        match run_xmpp_single_session(
            jid,
            password,
            host_override,
            port,
            direct_tls,
            allow_self_signed,
            auto_rooms,
            resource,
            default_nick,
            cmd_rx,
            ev_tx,
        ) {
            SessionOutcome::CleanDisconnect => return Ok(()),
            SessionOutcome::FatalError(e) => return Err(e),
            SessionOutcome::TransientError(e) => {
                let _ = ev_tx.send(XmppEvent::SystemLog(format!(
                    "Connection dropped ({}). Reconnecting in {}s...",
                    e, backoff_secs
                )));
                let _ = ev_tx.send(XmppEvent::StateChanged(XmppConnectionState::Connecting));
                let wait_until = Instant::now() + Duration::from_secs(backoff_secs);
                while Instant::now() < wait_until {
                    if let Ok(XmppCommand::Disconnect) = cmd_rx.try_recv() {
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                backoff_secs = (backoff_secs * 2).min(15);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_xmpp_single_session(
    jid: &str,
    password: &str,
    host_override: &str,
    port: u16,
    direct_tls: bool,
    allow_self_signed: bool,
    auto_rooms: &[String],
    resource: &str,
    default_nick: &str,
    cmd_rx: &Receiver<XmppCommand>,
    ev_tx: &Sender<XmppEvent>,
) -> SessionOutcome {
    let Some((user, domain)) = jid.split_once('@') else {
        return SessionOutcome::FatalError("Invalid JID format (expected user@domain)".to_string());
    };
    let bare_jid = format!("{}@{}", user, domain);
    let connect_host = if host_override.trim().is_empty() {
        domain
    } else {
        host_override.trim()
    };

    // OPSEC: Do not log full pilot JID
    let _ = ev_tx.send(XmppEvent::SystemLog(format!(
        "Connecting to {}:{} ({})...",
        connect_host,
        port,
        if direct_tls || port == 5223 { "Direct TLS" } else { "STARTTLS" }
    )));

    let mut tcp = match connect_tcp_with_timeout(connect_host, port, TCP_CONNECT_TIMEOUT) {
        Ok(s) => s,
        Err(e) => return SessionOutcome::TransientError(e),
    };
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(10))).ok();

    let stream_open = format!(
        "<?xml version='1.0'?><stream:stream to='{}' xmlns='jabber:client' xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>",
        xml_escape(domain)
    );

    let tls_connector = match TlsConnector::builder()
        .danger_accept_invalid_certs(allow_self_signed)
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("TLS init failed: {}", e);
            log_diagnostic_error(AuraErrorCode::XmppTlsError, "run_xmpp_single_session", &msg);
            return SessionOutcome::FatalError(msg);
        }
    };

    // 1 & 2. Establish mandatory TLS (Direct TLS or STARTTLS) before SASL PLAIN
    let mut tls = if direct_tls || port == 5223 {
        match tls_connector.connect(domain, tcp) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("Direct TLS handshake failed: {}", e);
                log_diagnostic_error(AuraErrorCode::XmppTlsError, "run_xmpp_single_session", &msg);
                return SessionOutcome::FatalError(msg);
            }
        }
    } else {
        if let Err(e) = tcp.write_all(stream_open.as_bytes()) {
            return SessionOutcome::TransientError(e.to_string());
        }
        let initial = match read_until_any(
            &mut tcp,
            &["</stream:features>", "</features>", "<starttls"],
            Duration::from_secs(8),
        ) {
            Ok(s) => s,
            Err(e) => return SessionOutcome::TransientError(e),
        };
        if !initial.contains("starttls") {
            let msg = "Server did not advertise STARTTLS (plaintext login refused for OPSEC)".to_string();
            log_diagnostic_error(AuraErrorCode::XmppTlsError, "run_xmpp_single_session", &msg);
            return SessionOutcome::FatalError(msg);
        }
        if let Err(e) = tcp.write_all(b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>") {
            return SessionOutcome::TransientError(e.to_string());
        }
        let proceed = match read_until_any(&mut tcp, &["<proceed", "<failure"], Duration::from_secs(8)) {
            Ok(s) => s,
            Err(e) => return SessionOutcome::TransientError(e),
        };
        if !proceed.contains("<proceed") {
            let msg = "STARTTLS rejected by server".to_string();
            log_diagnostic_error(AuraErrorCode::XmppTlsError, "run_xmpp_single_session", &msg);
            return SessionOutcome::FatalError(msg);
        }
        match tls_connector.connect(domain, tcp) {
            Ok(s) => s,
            Err(e) => {
                let msg = format!("TLS handshake failed: {}", e);
                log_diagnostic_error(AuraErrorCode::XmppTlsError, "run_xmpp_single_session", &msg);
                return SessionOutcome::FatalError(msg);
            }
        }
    };

    // 3. Re-open stream over TLS & SASL PLAIN auth (only ever over active TLS stream)
    let _ = ev_tx.send(XmppEvent::StateChanged(XmppConnectionState::Authenticating));
    if let Err(e) = tls.write_all(stream_open.as_bytes()) {
        return SessionOutcome::TransientError(e.to_string());
    }
    if let Err(e) = read_until_any(
        &mut tls,
        &["</stream:features>", "</features>", "<mechanisms"],
        Duration::from_secs(8),
    ) {
        return SessionOutcome::TransientError(e);
    }

    let auth_plain = format!("\0{}\0{}", user, password);
    let b64 = base64::engine::general_purpose::STANDARD.encode(auth_plain.as_bytes());
    let auth_stanza = format!(
        "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{}</auth>",
        b64
    );
    if let Err(e) = tls.write_all(auth_stanza.as_bytes()) {
        return SessionOutcome::TransientError(e.to_string());
    }
    let auth_resp = match read_until_any(&mut tls, &["<success", "<failure"], Duration::from_secs(10)) {
        Ok(s) => s,
        Err(e) => return SessionOutcome::TransientError(e),
    };
    if !auth_resp.contains("<success") {
        // OPSEC: Redact JID from auth failure error; do not auto-reconnect on bad credentials
        let msg = "SASL authentication failed (credentials redacted)".to_string();
        log_diagnostic_error(AuraErrorCode::XmppAuthFailed, "run_xmpp_single_session", &msg);
        return SessionOutcome::FatalError(msg);
    }

    // 4. Re-open stream, bind resource, establish session, request roster/bookmarks/directory, send presence
    if let Err(e) = tls.write_all(stream_open.as_bytes()) {
        return SessionOutcome::TransientError(e.to_string());
    }
    let _ = read_until_any(&mut tls, &["</stream:features>", "</features>", "<bind"], Duration::from_secs(8));

    let bind_res = if resource.trim().is_empty() {
        "AURA-Standard"
    } else {
        resource.trim()
    };
    let bind_iq = format!(
        "<iq type='set' id='aura_bind'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>{}</resource></bind></iq>",
        xml_escape(bind_res)
    );
    if let Err(e) = tls.write_all(bind_iq.as_bytes()) {
        return SessionOutcome::TransientError(e.to_string());
    }
    let bind_resp = read_until_any(&mut tls, &["</iq>"], Duration::from_secs(8)).unwrap_or_default();
    let bound_bare_jid = extract_xml_tag_body(&bind_resp, "jid")
        .map(|j| j.split('/').next().unwrap_or(&j).to_string())
        .unwrap_or_else(|| bare_jid.clone());

    let _ = tls.write_all(
        b"<iq type='set' id='aura_sess'><session xmlns='urn:ietf:params:xml:ns:xmpp-session'/></iq>",
    );
    let _ = tls.write_all(
        b"<presence><show>available</show><status>A.U.R.A. Online</status><priority>1</priority></presence>",
    );

    // Discovery: Roster (RFC 6121), Bookmarks (XEP-0048), MUC Directory (XEP-0030)
    let _ = tls.write_all(b"<iq type='get' id='roster_init'><query xmlns='jabber:iq:roster'/></iq>");
    let _ = tls.write_all(
        b"<iq type='get' id='bm_init'><query xmlns='jabber:iq:private'><storage xmlns='storage:bookmarks'/></query></iq>",
    );
    let muc_host = format!("conference.{}", domain);
    let disco_muc = format!(
        "<iq to='{}' type='get' id='disco_muc'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>",
        xml_escape(&muc_host)
    );
    let _ = tls.write_all(disco_muc.as_bytes());

    let _ = ev_tx.send(XmppEvent::StateChanged(XmppConnectionState::Connected));
    let _ = ev_tx.send(XmppEvent::SystemLog(
        "Connected with TLS & authenticated (RFC 6120/6121).".to_string(),
    ));

    // Auto-join configured rooms + default alliance broadcasts room
    let mut initial_rooms: Vec<String> = auto_rooms
        .iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect();
    let default_bcast = format!("broadcasts@{}", muc_host);
    if !initial_rooms.iter().any(|r| r.eq_ignore_ascii_case(&default_bcast)) {
        initial_rooms.push(default_bcast);
    }
    let eff_default_nick = if default_nick.trim().is_empty() {
        user
    } else {
        default_nick.trim()
    };
    for r in &initial_rooms {
        let join = format!(
            "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
            xml_escape(r),
            xml_escape(eff_default_nick)
        );
        let _ = tls.write_all(join.as_bytes());
        let _ = ev_tx.send(XmppEvent::RoomJoined(r.clone()));
    }

    tls.get_ref()
        .set_read_timeout(Some(Duration::from_millis(120)))
        .ok();
    let mut buf = [0u8; 4096];
    let mut accum = String::new();
    let mut utf8_dec = Utf8StreamDecoder::new();
    let mut last_keepalive = Instant::now();
    let mut ping_seq: u64 = 1;

    loop {
        // Proactive keepalive ping every 15 seconds (whitespace + XEP-0199)
        if last_keepalive.elapsed() >= KEEPALIVE_INTERVAL {
            last_keepalive = Instant::now();
            let ping = format!(
                " <iq type='get' to='{}' id='aura_ping_{}'><ping xmlns='urn:xmpp:ping'/></iq>",
                xml_escape(domain),
                ping_seq
            );
            ping_seq += 1;
            if let Err(e) = tls.write_all(ping.as_bytes()) {
                return SessionOutcome::TransientError(format!("Keepalive write failed: {}", e));
            }
        }

        // Handle outbound commands
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                XmppCommand::Disconnect => {
                    let _ = tls.write_all(b"</stream:stream>");
                    return SessionOutcome::CleanDisconnect;
                }
                XmppCommand::JoinRoom { room_jid, nick } => {
                    let eff_nick = if nick.trim().is_empty() { user } else { nick.trim() };
                    let stanza = format!(
                        "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
                        xml_escape(&room_jid),
                        xml_escape(eff_nick)
                    );
                    let _ = tls.write_all(stanza.as_bytes());
                }
                XmppCommand::LeaveRoom { room_jid, nick } => {
                    let eff_nick = if nick.trim().is_empty() { user } else { nick.trim() };
                    let stanza = format!(
                        "<presence to='{}/{}' type='unavailable'/>",
                        xml_escape(&room_jid),
                        xml_escape(eff_nick)
                    );
                    let _ = tls.write_all(stanza.as_bytes());
                }
                XmppCommand::RefreshDirectory { conference_host } => {
                    let stanza = format!(
                        "<iq to='{}' type='get' id='disco_muc'><query xmlns='http://jabber.org/protocol/disco#items'/></iq>",
                        xml_escape(&conference_host)
                    );
                    let _ = tls.write_all(stanza.as_bytes());
                }
                XmppCommand::SendMessage { to, body, is_muc } => {
                    let mtype = if is_muc { "groupchat" } else { "chat" };
                    let stanza = format!(
                        "<message to='{}' type='{}'><body>{}</body></message>",
                        xml_escape(&to),
                        mtype,
                        xml_escape(&body)
                    );
                    if let Err(e) = tls.write_all(stanza.as_bytes()) {
                        return SessionOutcome::TransientError(format!("Message write failed: {}", e));
                    }
                }
            }
        }

        // Read inbound XML stanzas
        match tls.read(&mut buf) {
            Ok(0) => return SessionOutcome::TransientError("Remote server closed stream".to_string()),
            Ok(n) => {
                let prev_len = accum.len();
                utf8_dec.decode_chunk(&buf[..n], &mut accum);
                if contains_forbidden_xml_decl(&accum[prev_len..])
                    || contains_forbidden_xml_decl(&accum)
                {
                    accum.clear();
                    let _ = ev_tx.send(XmppEvent::SystemLog(
                        "Dropped XML chunk containing forbidden DOCTYPE/ENTITY declaration.".to_string(),
                    ));
                    continue;
                }
                if accum.len() > MAX_RECV_BUFFER {
                    return SessionOutcome::TransientError("XMPP recv buffer exceeded 1 MiB".to_string());
                }

                // Extract and dispatch all complete <message>, <presence>, and <iq> stanzas via xml_parser
                loop {
                    let raw_stanza = match xml_parser::extract_next_stanza(&mut accum) {
                        Ok(Some(s)) => s,
                        Ok(None) => break,
                        Err(XmlError::ForbiddenDtd) => {
                            log_diagnostic_error(
                                AuraErrorCode::XmppProtocolError,
                                "run_xmpp_single_session",
                                "Dropped XML stanza containing forbidden DOCTYPE/ENTITY declaration",
                            );
                            let _ = ev_tx.send(XmppEvent::SystemLog(
                                "Dropped XML stanza containing forbidden DOCTYPE/ENTITY declaration.".to_string(),
                            ));
                            break;
                        }
                        Err(XmlError::StanzaTooLarge) => {
                            log_diagnostic_error(
                                AuraErrorCode::XmppProtocolError,
                                "run_xmpp_single_session",
                                "XMPP stanza exceeded 256 KiB safety cap",
                            );
                            return SessionOutcome::TransientError(
                                "XMPP stanza exceeded 256 KiB safety cap".to_string(),
                            );
                        }
                        Err(XmlError::DepthExceeded) => {
                            accum.clear();
                            log_diagnostic_error(
                                AuraErrorCode::XmppProtocolError,
                                "run_xmpp_single_session",
                                "Dropped XML stanza exceeding nesting depth limit",
                            );
                            let _ = ev_tx.send(XmppEvent::SystemLog(
                                "Dropped XML stanza exceeding nesting depth limit.".to_string(),
                            ));
                            break;
                        }
                        Err(_) => break,
                    };
                    if raw_stanza.starts_with("</stream:stream") {
                        return SessionOutcome::TransientError(
                            "Remote server closed XML stream".to_string(),
                        );
                    }
                    let Ok(elem) = xml_parser::parse_xml_element(&raw_stanza) else {
                        continue;
                    };
                    match elem.local_name() {
                        "message" => {
                            if let Some(body_el) = elem.child("body") {
                                let body = body_el.all_text();
                                if body.is_empty() {
                                    continue;
                                }
                                let from = elem.attr("from").unwrap_or("unknown");
                                let is_muc = elem.attr("type") == Some("groupchat");
                                let (room_or_peer, sender) = if is_muc {
                                    if let Some((r, n)) = from.split_once('/') {
                                        (r.to_string(), n.to_string())
                                    } else {
                                        (from.to_string(), from.to_string())
                                    }
                                } else {
                                    let bare = from.split('/').next().unwrap_or(from).to_string();
                                    let nick = bare.split('@').next().unwrap_or(&bare).to_string();
                                    let _ = ev_tx.send(XmppEvent::RosterUpdated(XmppRosterContact {
                                        jid: bare.clone(),
                                        name: nick.clone(),
                                        group: "Direct Messages".to_string(),
                                        presence: "available".to_string(),
                                        is_direct_chat: true,
                                    }));
                                    (bare, nick)
                                };
                                let urgency = classify_ping_urgency(&body);
                                let broadcast = parse_broadcast_ping(&body);
                                let is_self = sender.eq_ignore_ascii_case(user);
                                let _ = ev_tx.send(XmppEvent::MessageReceived(XmppMessage {
                                    timestamp: Utc::now().format("%H:%M:%S").to_string(),
                                    room_or_peer,
                                    sender,
                                    body,
                                    urgency,
                                    is_muc,
                                    is_self,
                                    broadcast,
                                }));
                            }
                        }
                        "iq" => {
                            let iq_type = elem.attr("type").unwrap_or("");
                            let iq_id = elem.attr("id").unwrap_or("");
                            let from = elem.attr("from").unwrap_or("");
                            let to_attr = if from.is_empty() {
                                String::new()
                            } else {
                                format!(" to='{}'", xml_escape(from))
                            };

                            if iq_type.eq_ignore_ascii_case("get") {
                                if elem_has_xmlns(&elem, "urn:xmpp:ping")
                                    || elem.child("ping").is_some()
                                {
                                    let pong = format!("<iq{} id='{}' type='result'/>", to_attr, xml_escape(iq_id));
                                    let _ = tls.write_all(pong.as_bytes());
                                } else if elem_has_xmlns(&elem, "jabber:iq:version") {
                                    let ver = format!(
                                        "<iq{} id='{}' type='result'><query xmlns='jabber:iq:version'><name>A.U.R.A.</name><version>1.0.0-beta</version><os>{}</os></query></iq>",
                                        to_attr,
                                        xml_escape(iq_id),
                                        xml_escape(std::env::consts::OS)
                                    );
                                    let _ = tls.write_all(ver.as_bytes());
                                } else if elem_has_xmlns(&elem, "http://jabber.org/protocol/disco#info") {
                                    let disco = format!(
                                        "<iq{} id='{}' type='result'><query xmlns='http://jabber.org/protocol/disco#info'><identity category='client' type='pc' name='A.U.R.A.'/><feature var='http://jabber.org/protocol/disco#info'/><feature var='http://jabber.org/protocol/muc'/><feature var='urn:xmpp:ping'/><feature var='jabber:iq:version'/></query></iq>",
                                        to_attr,
                                        xml_escape(iq_id)
                                    );
                                    let _ = tls.write_all(disco.as_bytes());
                                } else if !iq_id.is_empty() {
                                    let err_reply = format!(
                                        "<iq{} id='{}' type='error'><error type='cancel'><feature-not-implemented xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
                                        to_attr,
                                        xml_escape(iq_id)
                                    );
                                    let _ = tls.write_all(err_reply.as_bytes());
                                }
                            } else if iq_type.eq_ignore_ascii_case("set") {
                                let from_bare = from.split('/').next().unwrap_or("").trim();
                                let authorized = from_bare.is_empty()
                                    || from_bare.eq_ignore_ascii_case(bound_bare_jid.trim());
                                if elem_has_xmlns(&elem, "jabber:iq:roster") && authorized {
                                    for item in elem.find_all_descendants("item") {
                                        if let Some(item_jid) = item.attr("jid") {
                                            let name = item
                                                .attr("name")
                                                .filter(|n| !n.is_empty())
                                                .map(|s| s.to_string())
                                                .unwrap_or_else(|| {
                                                    item_jid.split('@').next().unwrap_or(item_jid).to_string()
                                                });
                                            let group = item
                                                .child("group")
                                                .map(|g| g.all_text())
                                                .filter(|g| !g.is_empty())
                                                .unwrap_or_else(|| "Pilots".to_string());
                                            let _ = ev_tx.send(XmppEvent::RosterUpdated(XmppRosterContact {
                                                jid: item_jid.to_string(),
                                                name,
                                                group,
                                                presence: "offline".to_string(),
                                                is_direct_chat: false,
                                            }));
                                        }
                                    }
                                    let ack = format!("<iq{} id='{}' type='result'/>", to_attr, xml_escape(iq_id));
                                    let _ = tls.write_all(ack.as_bytes());
                                } else if !iq_id.is_empty() {
                                    let err_reply = format!(
                                        "<iq{} id='{}' type='error'><error type='auth'><forbidden xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
                                        to_attr,
                                        xml_escape(iq_id)
                                    );
                                    let _ = tls.write_all(err_reply.as_bytes());
                                }
                            } else if iq_type.eq_ignore_ascii_case("result") {
                                // Roster results (RFC 6121)
                                if iq_id == "roster_init" || elem_has_xmlns(&elem, "jabber:iq:roster") {
                                    for item in elem.find_all_descendants("item") {
                                        if let Some(item_jid) = item.attr("jid") {
                                            let name = item
                                                .attr("name")
                                                .filter(|n| !n.is_empty())
                                                .map(|s| s.to_string())
                                                .unwrap_or_else(|| {
                                                    item_jid.split('@').next().unwrap_or(item_jid).to_string()
                                                });
                                            let group = item
                                                .child("group")
                                                .map(|g| g.all_text())
                                                .filter(|g| !g.is_empty())
                                                .unwrap_or_else(|| "Pilots".to_string());
                                            let _ = ev_tx.send(XmppEvent::RosterUpdated(XmppRosterContact {
                                                jid: item_jid.to_string(),
                                                name,
                                                group,
                                                presence: "offline".to_string(),
                                                is_direct_chat: false,
                                            }));
                                        }
                                    }
                                }
                                // Bookmarks (XEP-0048)
                                if iq_id == "bm_init" || elem_has_xmlns(&elem, "storage:bookmarks") {
                                    for conf in elem.find_all_descendants("conference") {
                                        if let Some(conf_jid) = conf.attr("jid") {
                                            let name = conf
                                                .attr("name")
                                                .filter(|n| !n.is_empty())
                                                .map(|s| s.to_string())
                                                .unwrap_or_else(|| {
                                                    conf_jid.split('@').next().unwrap_or(conf_jid).to_string()
                                                });
                                            let autojoin = matches!(
                                                conf.attr("autojoin"),
                                                Some("1") | Some("true") | Some("TRUE")
                                            );
                                            let _ = ev_tx.send(XmppEvent::BookmarkDiscovered(XmppMucRoom {
                                                jid: conf_jid.to_string(),
                                                name,
                                                is_bookmarked: true,
                                                is_directory: false,
                                            }));
                                            if autojoin {
                                                let join = format!(
                                                    "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
                                                    xml_escape(conf_jid),
                                                    xml_escape(user)
                                                );
                                                let _ = tls.write_all(join.as_bytes());
                                                let _ = ev_tx.send(XmppEvent::RoomJoined(conf_jid.to_string()));
                                            }
                                        }
                                    }
                                }
                                // MUC Directory Discovery (XEP-0030 disco#items)
                                if iq_id == "disco_muc"
                                    || elem_has_xmlns(&elem, "http://jabber.org/protocol/disco#items")
                                {
                                    let mut rooms = Vec::new();
                                    for item in elem.find_all_descendants("item") {
                                        if let Some(room_jid) = item.attr("jid") {
                                            if room_jid.contains('@') {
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
                                    }
                                    if !rooms.is_empty() {
                                        let _ = ev_tx.send(XmppEvent::DirectoryDiscovered(rooms));
                                    }
                                }
                            }
                        }
                        "presence" => {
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
                                let _ = ev_tx.send(XmppEvent::PresenceUpdated {
                                    bare_jid: bare,
                                    presence,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => return SessionOutcome::TransientError(format!("Stream read error: {}", e)),
        }
    }
}
