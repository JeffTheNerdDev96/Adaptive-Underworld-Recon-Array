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

use base64::Engine;
use chrono::Utc;
use crossbeam_channel::{unbounded, Receiver, Sender};
use native_tls::TlsConnector;
use regex::Regex;
use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

const MAX_HANDSHAKE_BUFFER: usize = 256 * 1024;
const MAX_RECV_BUFFER: usize = 1024 * 1024;
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);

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

fn xml_unescape(s: &str) -> String {
    crate::core::xml_parser::unescape_xml(s)
}

fn extract_xml_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    // Restrict search to the opening tag `<...>` so nested child attributes don't shadow root attrs.
    let scope = tag.find('>').map(|i| &tag[..=i]).unwrap_or(tag);
    for quote in ['\'', '"'] {
        let needle = format!("{}={}", attr, quote);
        let mut search_from = 0usize;
        while let Some(rel) = scope[search_from..].find(&needle) {
            let pos = search_from + rel;
            // Ensure attribute boundary (preceded by whitespace)
            let prev = scope.as_bytes().get(pos.wrapping_sub(1)).copied().unwrap_or(b' ');
            if pos == 0 || prev.is_ascii_whitespace() {
                let rest = &scope[pos + needle.len()..];
                if let Some(end) = rest.find(quote) {
                    return Some(&rest[..end]);
                }
            }
            search_from = pos + needle.len();
        }
    }
    None
}

/// Reject XML stanzas containing DOCTYPE or ENTITY declarations (XXE hardening).
pub fn contains_forbidden_xml_decl(xml: &str) -> bool {
    let upper = xml.to_ascii_uppercase();
    upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY")
}

/// Depth-counted `<message ...>...</message>` extractor so nested `<message>`
/// stanzas (XEP-0280 Message Carbons / XEP-0313 MAM) are never split at an inner tag.
pub fn extract_next_message_stanza(accum: &mut String) -> Option<String> {
    extract_next_named_stanza(accum, "message")
}

fn extract_next_named_stanza(accum: &mut String, tag: &str) -> Option<String> {
    let open_pat = format!("<{}", tag);
    let close_pat = format!("</{}>", tag);
    let start = accum.find(&open_pat)?;
    let bytes = accum.as_bytes();
    let mut pos = start;
    let mut depth = 0usize;

    while pos < bytes.len() {
        let rest = &accum[pos..];
        let next_open = rest.find(&open_pat).map(|i| pos + i);
        let next_close = rest.find(&close_pat).map(|i| pos + i);

        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                let after = bytes.get(o + open_pat.len()).copied().unwrap_or(b' ');
                if matches!(after, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n') {
                    if let Some(gt_rel) = accum[o..].find('>') {
                        let gt = o + gt_rel;
                        let is_self_close = gt > o && bytes[gt - 1] == b'/';
                        if !is_self_close {
                            depth += 1;
                        } else if depth == 0 {
                            let stanza = accum[start..=gt].to_string();
                            accum.drain(..=gt);
                            return Some(stanza);
                        }
                        pos = gt + 1;
                        continue;
                    } else {
                        return None;
                    }
                }
                pos = o + open_pat.len();
            }
            (_, Some(c)) => {
                if depth > 0 {
                    depth -= 1;
                }
                let end = c + close_pat.len();
                if depth == 0 {
                    let stanza = accum[start..end].to_string();
                    accum.drain(..end);
                    return Some(stanza);
                }
                pos = end;
            }
            (Some(o), None) => {
                // Handle self-closing root tag when no closing tag exists anywhere in buffer
                let after = bytes.get(o + open_pat.len()).copied().unwrap_or(b' ');
                if matches!(after, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n') {
                    if let Some(gt_rel) = accum[o..].find('>') {
                        let gt = o + gt_rel;
                        if gt > o && bytes[gt - 1] == b'/' && depth == 0 {
                            let stanza = accum[start..=gt].to_string();
                            accum.drain(..=gt);
                            return Some(stanza);
                        }
                        if depth == 0 {
                            depth += 1;
                        }
                        pos = gt + 1;
                        continue;
                    }
                }
                return None;
            }
            (None, None) => return None,
        }
    }
    None
}

/// Extract the next earliest complete top-level XMPP stanza (`<message>`, `<presence>`, or `<iq>`).
pub fn extract_next_stanza(accum: &mut String) -> Option<(String, String)> {
    // Find the earliest valid stanza opening tag
    let mut best: Option<(usize, &'static str)> = None;
    let bytes = accum.as_bytes();
    for tag in ["message", "presence", "iq"] {
        let pat = format!("<{}", tag);
        let mut search = 0usize;
        while let Some(rel) = accum[search..].find(&pat) {
            let pos = search + rel;
            let after = bytes.get(pos + pat.len()).copied().unwrap_or(b' ');
            if matches!(after, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n') {
                if best.map(|(bpos, _)| pos < bpos).unwrap_or(true) {
                    best = Some((pos, tag));
                }
                break;
            }
            search = pos + pat.len();
        }
    }
    let (start, tag) = best?;
    if start > 0 {
        // Drop leading whitespace / stream framing noise before the earliest stanza
        accum.drain(..start);
    }
    let stanza = extract_next_named_stanza(accum, tag)?;
    Some((tag.to_string(), stanza))
}

/// RFC 6121 §2.1.6: Validate that an incoming roster push IQ `set` comes only
/// from an empty `from` attribute or the client's own bare JID.
pub fn is_authorized_roster_push(stanza: &str, own_bare_jid: &str) -> bool {
    let from = extract_xml_attr(stanza, "from").unwrap_or("").trim();
    let from_bare = from.split('/').next().unwrap_or("").trim();
    from_bare.is_empty() || from_bare.eq_ignore_ascii_case(own_bare_jid.trim())
}

/// Extract inner text of `<tag>...</tag>` or `<tag attr='...'>...</tag>`.
pub fn extract_xml_tag_body(xml: &str, tag: &str) -> Option<String> {
    let open_prefix = format!("<{}", tag);
    let close = format!("</{}>", tag);
    let bytes = xml.as_bytes();
    let mut search = 0usize;
    while let Some(rel) = xml[search..].find(&open_prefix) {
        let pos = search + rel;
        let after = bytes.get(pos + open_prefix.len()).copied().unwrap_or(b' ');
        if matches!(after, b'>' | b' ' | b'\t' | b'\r' | b'\n') {
            let gt = xml[pos..].find('>')? + pos;
            if gt > pos && bytes[gt - 1] == b'/' {
                return None; // self-closing empty tag
            }
            let start = gt + 1;
            let end = xml[start..].find(&close)? + start;
            return Some(xml_unescape(&xml[start..end]));
        }
        search = pos + open_prefix.len();
    }
    None
}

/// Extract all occurrences of `<tag ...>` (including self-closing or paired) inside an XML stanza.
fn extract_child_elements(xml: &str, tag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let pat = format!("<{}", tag);
    let close = format!("</{}>", tag);
    let bytes = xml.as_bytes();
    let mut search = 0usize;
    while let Some(rel) = xml[search..].find(&pat) {
        let pos = search + rel;
        let after = bytes.get(pos + pat.len()).copied().unwrap_or(b' ');
        if matches!(after, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n') {
            if let Some(gt_rel) = xml[pos..].find('>') {
                let gt = pos + gt_rel;
                if gt > pos && bytes[gt - 1] == b'/' {
                    out.push(xml[pos..=gt].to_string());
                    search = gt + 1;
                    continue;
                }
                if let Some(c_rel) = xml[gt + 1..].find(&close) {
                    let end = gt + 1 + c_rel + close.len();
                    out.push(xml[pos..end].to_string());
                    search = end;
                    continue;
                }
            }
        }
        search = pos + pat.len();
    }
    out
}

fn read_until_any<R: Read>(
    stream: &mut R,
    patterns: &[&str],
    timeout: Duration,
) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    let mut accum = String::new();
    let mut buf = [0u8; 4096];

    while Instant::now() < deadline {
        match stream.read(&mut buf) {
            Ok(0) => return Err("Server closed connection during handshake".to_string()),
            Ok(n) => {
                let chunk = String::from_utf8_lossy(&buf[..n]);
                if contains_forbidden_xml_decl(&chunk) {
                    return Err("Rejected XML DOCTYPE/ENTITY declaration from server".to_string());
                }
                accum.push_str(&chunk);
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
        }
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

        thread::spawn(move || {
            let res = run_xmpp_session_loop(
                &jid,
                &password,
                &host_override,
                port,
                direct_tls,
                allow_self_signed,
                &auto_rooms,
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

    let mut tcp = match TcpStream::connect((connect_host, port)) {
        Ok(s) => s,
        Err(e) => return SessionOutcome::TransientError(format!("TCP connect failed: {}", e)),
    };
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();

    let stream_open = format!(
        "<?xml version='1.0'?><stream:stream to='{}' xmlns='jabber:client' xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>",
        xml_escape(domain)
    );

    let tls_connector = match TlsConnector::builder()
        .danger_accept_invalid_certs(allow_self_signed)
        .build()
    {
        Ok(c) => c,
        Err(e) => return SessionOutcome::FatalError(format!("TLS init failed: {}", e)),
    };

    // 1 & 2. Establish mandatory TLS (Direct TLS or STARTTLS) before SASL PLAIN
    let mut tls = if direct_tls || port == 5223 {
        match tls_connector.connect(domain, tcp) {
            Ok(s) => s,
            Err(e) => return SessionOutcome::FatalError(format!("Direct TLS handshake failed: {}", e)),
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
            return SessionOutcome::FatalError(
                "Server did not advertise STARTTLS (plaintext login refused for OPSEC)".to_string(),
            );
        }
        if let Err(e) = tcp.write_all(b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>") {
            return SessionOutcome::TransientError(e.to_string());
        }
        let proceed = match read_until_any(&mut tcp, &["<proceed", "<failure"], Duration::from_secs(8)) {
            Ok(s) => s,
            Err(e) => return SessionOutcome::TransientError(e),
        };
        if !proceed.contains("<proceed") {
            return SessionOutcome::FatalError("STARTTLS rejected by server".to_string());
        }
        match tls_connector.connect(domain, tcp) {
            Ok(s) => s,
            Err(e) => return SessionOutcome::FatalError(format!("TLS handshake failed: {}", e)),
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
        return SessionOutcome::FatalError("SASL authentication failed (credentials redacted)".to_string());
    }

    // 4. Re-open stream, bind resource, establish session, request roster/bookmarks/directory, send presence
    if let Err(e) = tls.write_all(stream_open.as_bytes()) {
        return SessionOutcome::TransientError(e.to_string());
    }
    let _ = read_until_any(&mut tls, &["</stream:features>", "</features>", "<bind"], Duration::from_secs(8));

    if let Err(e) = tls.write_all(
        b"<iq type='set' id='aura_bind'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>AURA-Standard</resource></bind></iq>",
    ) {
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
    for r in &initial_rooms {
        let join = format!(
            "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
            xml_escape(r),
            xml_escape(user)
        );
        let _ = tls.write_all(join.as_bytes());
        let _ = ev_tx.send(XmppEvent::RoomJoined(r.clone()));
    }

    tls.get_ref()
        .set_read_timeout(Some(Duration::from_millis(120)))
        .ok();
    let mut buf = [0u8; 4096];
    let mut accum = String::new();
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
                let chunk = String::from_utf8_lossy(&buf[..n]);
                if contains_forbidden_xml_decl(&chunk) {
                    let _ = ev_tx.send(XmppEvent::SystemLog(
                        "Dropped XML chunk containing forbidden DOCTYPE/ENTITY declaration.".to_string(),
                    ));
                    continue;
                }
                accum.push_str(&chunk);
                if accum.len() > MAX_RECV_BUFFER {
                    return SessionOutcome::TransientError("XMPP recv buffer exceeded 1 MiB".to_string());
                }

                // Extract and dispatch all complete <message>, <presence>, and <iq> stanzas
                while let Some((tag, stanza)) = extract_next_stanza(&mut accum) {
                    if contains_forbidden_xml_decl(&stanza) {
                        continue;
                    }
                    match tag.as_str() {
                        "message" => {
                            if let Some(body) = extract_xml_tag_body(&stanza, "body") {
                                let from = extract_xml_attr(&stanza, "from").unwrap_or("unknown");
                                let is_muc = extract_xml_attr(&stanza, "type") == Some("groupchat");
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
                            let iq_type = extract_xml_attr(&stanza, "type").unwrap_or("");
                            let iq_id = extract_xml_attr(&stanza, "id").unwrap_or("");
                            let from = extract_xml_attr(&stanza, "from").unwrap_or("");
                            let to_attr = if from.is_empty() {
                                String::new()
                            } else {
                                format!(" to='{}'", xml_escape(from))
                            };

                            if iq_type.eq_ignore_ascii_case("get") {
                                if stanza.contains("urn:xmpp:ping") || stanza.contains("<ping") {
                                    let pong = format!("<iq{} id='{}' type='result'/>", to_attr, xml_escape(iq_id));
                                    let _ = tls.write_all(pong.as_bytes());
                                } else if stanza.contains("jabber:iq:version") {
                                    let ver = format!(
                                        "<iq{} id='{}' type='result'><query xmlns='jabber:iq:version'><name>A.U.R.A.</name><version>1.0.0</version><os>{}</os></query></iq>",
                                        to_attr,
                                        xml_escape(iq_id),
                                        xml_escape(std::env::consts::OS)
                                    );
                                    let _ = tls.write_all(ver.as_bytes());
                                } else if stanza.contains("http://jabber.org/protocol/disco#info") {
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
                                if stanza.contains("jabber:iq:roster") && is_authorized_roster_push(&stanza, &bound_bare_jid) {
                                    for item in extract_child_elements(&stanza, "item") {
                                        if let Some(item_jid) = extract_xml_attr(&item, "jid") {
                                            let name = extract_xml_attr(&item, "name")
                                                .filter(|n| !n.is_empty())
                                                .map(|s| s.to_string())
                                                .unwrap_or_else(|| item_jid.split('@').next().unwrap_or(item_jid).to_string());
                                            let group = extract_xml_tag_body(&item, "group").unwrap_or_else(|| "Pilots".to_string());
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
                                if iq_id == "roster_init" || stanza.contains("jabber:iq:roster") {
                                    for item in extract_child_elements(&stanza, "item") {
                                        if let Some(item_jid) = extract_xml_attr(&item, "jid") {
                                            let name = extract_xml_attr(&item, "name")
                                                .filter(|n| !n.is_empty())
                                                .map(|s| s.to_string())
                                                .unwrap_or_else(|| item_jid.split('@').next().unwrap_or(item_jid).to_string());
                                            let group = extract_xml_tag_body(&item, "group").unwrap_or_else(|| "Pilots".to_string());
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
                                if iq_id == "bm_init" || stanza.contains("storage:bookmarks") {
                                    for conf in extract_child_elements(&stanza, "conference") {
                                        if let Some(conf_jid) = extract_xml_attr(&conf, "jid") {
                                            let name = extract_xml_attr(&conf, "name")
                                                .filter(|n| !n.is_empty())
                                                .map(|s| s.to_string())
                                                .unwrap_or_else(|| conf_jid.split('@').next().unwrap_or(conf_jid).to_string());
                                            let autojoin = matches!(
                                                extract_xml_attr(&conf, "autojoin"),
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
                                if iq_id == "disco_muc" || stanza.contains("disco#items") {
                                    let mut rooms = Vec::new();
                                    for item in extract_child_elements(&stanza, "item") {
                                        if let Some(room_jid) = extract_xml_attr(&item, "jid") {
                                            if room_jid.contains('@') {
                                                let name = extract_xml_attr(&item, "name")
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
                                    }
                                    if !rooms.is_empty() {
                                        let _ = ev_tx.send(XmppEvent::DirectoryDiscovered(rooms));
                                    }
                                }
                            }
                        }
                        "presence" => {
                            let from = extract_xml_attr(&stanza, "from").unwrap_or("");
                            let ptype = extract_xml_attr(&stanza, "type").unwrap_or("");
                            if !from.is_empty() && ptype != "error" {
                                let bare = from.split('/').next().unwrap_or(from).to_string();
                                let presence = if ptype.eq_ignore_ascii_case("unavailable") {
                                    "offline".to_string()
                                } else {
                                    extract_xml_tag_body(&stanza, "show").unwrap_or_else(|| "available".to_string())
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
