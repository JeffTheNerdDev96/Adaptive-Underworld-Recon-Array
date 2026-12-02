// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Alliance XMPP / Jabber Tactical Messaging & Broadcast Ping Receiver.
// - RFC 6120 TCP + STARTTLS / Direct TLS (native-tls), SASL PLAIN, Resource Binding
// - Real-time MUC broadcast channel monitoring & direct messages
// - Ping urgency classification (CTA, STRATOP, FORMUP, INTEL, NORMAL)
// - OPSEC: Credentials exist strictly in volatile memory and are wiped on
//   disconnect. Never written to disk or config files.

use base64::Engine;
use chrono::Utc;
use crossbeam_channel::{unbounded, Receiver, Sender};
use native_tls::TlsConnector;
use regex::Regex;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingUrgency {
    Normal,
    Intel,
    Formup,
    StratOp,
    Cta,
}

impl PingUrgency {
    pub fn as_str(&self) -> &'static str {
        match self {
            PingUrgency::Normal => "NORMAL",
            PingUrgency::Intel => "INTEL",
            PingUrgency::Formup => "FORMUP",
            PingUrgency::StratOp => "STRATOP",
            PingUrgency::Cta => "CTA",
        }
    }
}

#[derive(Debug, Clone)]
pub struct XmppMessage {
    pub timestamp: String,
    pub room_or_peer: String,
    pub sender: String,
    pub body: String,
    pub urgency: PingUrgency,
    pub is_muc: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmppConnectionState {
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

pub enum XmppCommand {
    JoinRoom { room_jid: String, nick: String },
    SendMessage { to: String, body: String, is_muc: bool },
    Disconnect,
}

pub enum XmppEvent {
    StateChanged(XmppConnectionState),
    MessageReceived(XmppMessage),
    RosterItem(String),
    SystemLog(String),
}

static URGENCY_RE: OnceLock<(Regex, Regex, Regex, Regex)> = OnceLock::new();

pub fn classify_ping_urgency(body: &str) -> PingUrgency {
    let (cta, strat, formup, intel) = URGENCY_RE.get_or_init(|| {
        (
            Regex::new(r"(?i)\b(?:cta|call to arms|max dudes|all hands|red pen|emergency)\b").unwrap(),
            Regex::new(r"(?i)\b(?:stratop|strat op|strategic|timer|hull timer|armor timer|ihub|keepstar)\b").unwrap(),
            Regex::new(r"(?i)\b(?:formup|form up|forming|fleet up|x up|pap|doctrine|staging)\b").unwrap(),
            Regex::new(r"(?i)\b(?:intel|hostile|cyno|spike|neutral|camp|roam)\b").unwrap(),
        )
    });
    if cta.is_match(body) {
        PingUrgency::Cta
    } else if strat.is_match(body) {
        PingUrgency::StratOp
    } else if formup.is_match(body) {
        PingUrgency::Formup
    } else if intel.is_match(body) {
        PingUrgency::Intel
    } else {
        PingUrgency::Normal
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn extract_xml_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    for quote in ['\'', '"'] {
        let needle = format!("{}={}", attr, quote);
        if let Some(pos) = tag.find(&needle) {
            let rest = &tag[pos + needle.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(&rest[..end]);
            }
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
    let start = accum.find("<message")?;
    let bytes = accum.as_bytes();
    let mut pos = start;
    let mut depth = 0usize;

    while pos < bytes.len() {
        let rest = &accum[pos..];
        let next_open = rest.find("<message").map(|i| pos + i);
        let next_close = rest.find("</message>").map(|i| pos + i);

        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                // Verify tag boundary after "<message"
                let after = bytes.get(o + 8).copied().unwrap_or(b' ');
                if matches!(after, b' ' | b'>' | b'/' | b'\t' | b'\r' | b'\n') {
                    // Check if self-closing `<message .../>`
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
                        return None; // Incomplete open tag
                    }
                }
                pos = o + 8;
            }
            (_, Some(c)) => {
                if depth > 0 {
                    depth -= 1;
                }
                let end = c + "</message>".len();
                if depth == 0 {
                    let stanza = accum[start..end].to_string();
                    accum.drain(..end);
                    return Some(stanza);
                }
                pos = end;
            }
            _ => return None, // Wait for more bytes
        }
    }
    None
}

/// RFC 6121 §2.1.6: Validate that an incoming roster push IQ `set` comes only
/// from an empty `from` attribute or the client's own bare JID.
pub fn is_authorized_roster_push(stanza: &str, own_bare_jid: &str) -> bool {
    let from = extract_xml_attr(stanza, "from").unwrap_or("").trim();
    from.is_empty() || from.eq_ignore_ascii_case(own_bare_jid.trim())
}

fn extract_xml_tag_body(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let raw = &xml[start..end];
    Some(
        raw.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

pub struct XmppService {
    pub state: XmppConnectionState,
    pub messages: VecDeque<XmppMessage>,
    pub joined_rooms: Vec<String>,
    pub roster: Vec<String>,
    pub logs: VecDeque<String>,
    cmd_tx: Option<Sender<XmppCommand>>,
    ev_rx: Option<Receiver<XmppEvent>>,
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
            roster: Vec::new(),
            logs: VecDeque::with_capacity(200),
            cmd_tx: None,
            ev_rx: None,
        }
    }

    pub fn connect(
        &mut self,
        jid: String,
        mut password: String,
        host_override: String,
        port: u16,
        direct_tls: bool,
        auto_rooms: Vec<String>,
    ) {
        self.disconnect();
        let (cmd_tx, cmd_rx) = unbounded();
        let (ev_tx, ev_rx) = unbounded();
        self.cmd_tx = Some(cmd_tx);
        self.ev_rx = Some(ev_rx);
        self.state = XmppConnectionState::Connecting;

        thread::spawn(move || {
            let res = run_xmpp_session(
                &jid,
                &password,
                &host_override,
                port,
                direct_tls,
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
    }

    pub fn join_room(&mut self, room_jid: &str, nick: &str) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(XmppCommand::JoinRoom {
                room_jid: room_jid.to_string(),
                nick: nick.to_string(),
            });
            if !self.joined_rooms.iter().any(|r| r == room_jid) {
                self.joined_rooms.push(room_jid.to_string());
            }
        }
    }

    pub fn send_message(&self, to: &str, body: &str, is_muc: bool) {
        if let Some(ref tx) = self.cmd_tx {
            let _ = tx.send(XmppCommand::SendMessage {
                to: to.to_string(),
                body: body.to_string(),
                is_muc,
            });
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
                XmppEvent::RosterItem(jid) => {
                    if !self.roster.contains(&jid) {
                        self.roster.push(jid);
                    }
                }
                XmppEvent::SystemLog(line) => {
                    self.logs.push_front(format!("[{}] {}", Utc::now().format("%H:%M:%S"), line));
                    while self.logs.len() > 150 {
                        self.logs.pop_back();
                    }
                }
            }
        }
        newly_received
    }
}

fn run_xmpp_session(
    jid: &str,
    password: &str,
    host_override: &str,
    port: u16,
    direct_tls: bool,
    auto_rooms: &[String],
    cmd_rx: &Receiver<XmppCommand>,
    ev_tx: &Sender<XmppEvent>,
) -> Result<(), String> {
    let (user, domain) = jid
        .split_once('@')
        .ok_or_else(|| "Invalid JID format (expected user@domain)".to_string())?;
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
        if direct_tls { "Direct TLS" } else { "STARTTLS" }
    )));

    let mut tcp = TcpStream::connect((connect_host, port))
        .map_err(|e| format!("TCP connect failed: {}", e))?;
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();

    let stream_open = format!(
        "<?xml version='1.0'?><stream:stream to='{}' xmlns='jabber:client' xmlns:stream='http://etherx.jabber.org/streams' version='1.0'>",
        xml_escape(domain)
    );
    let mut buf = [0u8; 4096];

    // 1 & 2. Establish mandatory TLS (Direct TLS or STARTTLS) before SASL PLAIN
    let mut tls = if direct_tls || port == 5223 {
        let connector = TlsConnector::new().map_err(|e| format!("TLS init failed: {}", e))?;
        connector
            .connect(domain, tcp)
            .map_err(|e| format!("Direct TLS handshake failed: {}", e))?
    } else {
        tcp.write_all(stream_open.as_bytes()).map_err(|e| e.to_string())?;
        let n = tcp.read(&mut buf).map_err(|e| format!("Read stream features failed: {}", e))?;
        let initial = String::from_utf8_lossy(&buf[..n]);
        if contains_forbidden_xml_decl(&initial) {
            return Err("Rejected XML DOCTYPE/ENTITY declaration from server".to_string());
        }
        if !initial.contains("starttls") {
            return Err("Server did not advertise STARTTLS (plaintext login refused for OPSEC)".to_string());
        }
        tcp.write_all(b"<starttls xmlns='urn:ietf:params:xml:ns:xmpp-tls'/>")
            .map_err(|e| e.to_string())?;
        let n = tcp.read(&mut buf).map_err(|e| e.to_string())?;
        let proceed = String::from_utf8_lossy(&buf[..n]);
        if !proceed.contains("proceed") {
            return Err("STARTTLS rejected by server".to_string());
        }
        let connector = TlsConnector::new().map_err(|e| format!("TLS init failed: {}", e))?;
        connector
            .connect(domain, tcp)
            .map_err(|e| format!("TLS handshake failed: {}", e))?
    };

    // 3. Re-open stream over TLS & SASL PLAIN auth (only ever over active TLS stream)
    tls.write_all(stream_open.as_bytes()).map_err(|e| e.to_string())?;
    let _ = tls.read(&mut buf).map_err(|e| e.to_string())?;

    let auth_plain = format!("\0{}\0{}", user, password);
    let b64 = base64::engine::general_purpose::STANDARD.encode(auth_plain.as_bytes());
    let auth_stanza = format!(
        "<auth xmlns='urn:ietf:params:xml:ns:xmpp-sasl' mechanism='PLAIN'>{}</auth>",
        b64
    );
    tls.write_all(auth_stanza.as_bytes()).map_err(|e| e.to_string())?;
    let n = tls.read(&mut buf).map_err(|e| e.to_string())?;
    let auth_resp = String::from_utf8_lossy(&buf[..n]);
    if !auth_resp.contains("success") {
        // OPSEC: Redact JID from auth failure error
        return Err("SASL authentication failed (credentials redacted)".to_string());
    }

    // 4. Re-open stream, bind resource, request roster, send initial presence
    tls.write_all(stream_open.as_bytes()).map_err(|e| e.to_string())?;
    let _ = tls.read(&mut buf).ok();
    tls.write_all(b"<iq type='set' id='aura_bind'><bind xmlns='urn:ietf:params:xml:ns:xmpp-bind'><resource>AURA-Standard</resource></bind></iq>")
        .map_err(|e| e.to_string())?;
    let _ = tls.read(&mut buf).ok();
    tls.write_all(b"<iq type='get' id='aura_roster'><query xmlns='jabber:iq:roster'/></iq>")
        .map_err(|e| e.to_string())?;
    tls.write_all(b"<presence/>").map_err(|e| e.to_string())?;

    let _ = ev_tx.send(XmppEvent::StateChanged(XmppConnectionState::Connected));
    let _ = ev_tx.send(XmppEvent::SystemLog("Connected with TLS & authenticated.".to_string()));

    // Auto-join configured MUC rooms
    for room in auto_rooms {
        let r = room.trim();
        if !r.is_empty() {
            let join = format!(
                "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
                xml_escape(r),
                xml_escape(user)
            );
            let _ = tls.write_all(join.as_bytes());
        }
    }

    tls.get_ref()
        .set_read_timeout(Some(Duration::from_millis(120)))
        .ok();
    let mut accum = String::new();

    loop {
        // Handle outbound commands
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                XmppCommand::Disconnect => {
                    let _ = tls.write_all(b"</stream:stream>");
                    return Ok(());
                }
                XmppCommand::JoinRoom { room_jid, nick } => {
                    let stanza = format!(
                        "<presence to='{}/{}'><x xmlns='http://jabber.org/protocol/muc'/></presence>",
                        xml_escape(&room_jid),
                        xml_escape(&nick)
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
                    let _ = tls.write_all(stanza.as_bytes());
                }
            }
        }

        // Read inbound XML stanzas
        match tls.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                let chunk = String::from_utf8_lossy(&buf[..n]);
                if contains_forbidden_xml_decl(&chunk) {
                    let _ = ev_tx.send(XmppEvent::SystemLog(
                        "Dropped XML stanza containing forbidden DOCTYPE/ENTITY declaration.".to_string(),
                    ));
                    continue;
                }
                accum.push_str(&chunk);

                // RFC 6121 §2.1.6: Reject unauthorized roster push IQs
                if accum.contains("jabber:iq:roster") && accum.contains("type='set'") {
                    if let (Some(s), Some(e_rel)) = (accum.find("<iq"), accum.find("</iq>")) {
                        let end = e_rel + "</iq>".len();
                        if end > s {
                            let iq_stanza = accum[s..end].to_string();
                            if !is_authorized_roster_push(&iq_stanza, &bare_jid) {
                                if let Some(id) = extract_xml_attr(&iq_stanza, "id") {
                                    let err_reply = format!(
                                        "<iq type='error' id='{}'><error type='auth'><forbidden xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>",
                                        xml_escape(id)
                                    );
                                    let _ = tls.write_all(err_reply.as_bytes());
                                }
                                accum.drain(..end);
                            }
                        }
                    }
                }

                // Depth-counted <message> extraction (preserves nested Carbons/MAM)
                while let Some(stanza) = extract_next_message_stanza(&mut accum) {
                    if let Some(body) = extract_xml_tag_body(&stanza, "body") {
                        let from = extract_xml_attr(&stanza, "from").unwrap_or("unknown");
                        let is_muc = extract_xml_attr(&stanza, "type") == Some("groupchat");
                        let (room_or_peer, sender) = if let Some((r, n)) = from.split_once('/') {
                            (r.to_string(), n.to_string())
                        } else {
                            (from.to_string(), from.to_string())
                        };
                        let urgency = classify_ping_urgency(&body);
                        let _ = ev_tx.send(XmppEvent::MessageReceived(XmppMessage {
                            timestamp: Utc::now().format("%H:%M:%S").to_string(),
                            room_or_peer,
                            sender,
                            body,
                            urgency,
                            is_muc,
                        }));
                    }
                }
                if accum.len() > 65_536 {
                    accum.clear();
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => return Err(format!("Stream read error: {}", e)),
        }
    }
}
