// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Custom 100% Pure-Rust Streaming XML Lexer & Lightweight DOM for RFC 6120 XMPP:
// - Zero external XML crates.
// - Security hardening: hard-rejects `<!DOCTYPE` and `<!ENTITY` (XXE & Billion
//   Laughs prevention), enforces a 256 KiB incomplete-stanza cap and max depth 32.
// - Handles XML comments (`<!-- ... -->`), processing instructions (`<?...?>`),
//   `<![CDATA[...]]>`, namespace prefixes (`local_name()`), single & double
//   quoted attributes, self-closing tags `<ping/>`, and full entity unescaping
//   (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&#NNN;`, `&#xHHH;`).
// - Depth-counted stanza framing cleanly handles nested `<message>` elements
//   inside XEP-0280 Carbons / XEP-0297 `<forwarded>` envelopes.

//! Zero-dependency streaming XML lexer and lightweight DOM for RFC 6120 XMPP with strict XXE/DTD and nesting-depth protection.

use std::collections::BTreeMap;

/// Maximum allowed size of an incomplete top-level XML stanza (256 KiB).
pub const MAX_INCOMPLETE_STANZA_BYTES: usize = 256 * 1024;
/// Maximum allowed XML element nesting depth.
pub const MAX_XML_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlError {
    /// Rejects `<!DOCTYPE` or `<!ENTITY` to prevent XXE / entity-expansion attacks.
    ForbiddenDtd,
    /// Incomplete stanza exceeded `MAX_INCOMPLETE_STANZA_BYTES`.
    StanzaTooLarge,
    /// Element nesting exceeded `MAX_XML_DEPTH`.
    DepthExceeded,
    /// Malformed XML syntax.
    Malformed(String),
}

/// Lightweight immutable XML element node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlElement {
    /// Raw tag name (may include namespace prefix, e.g. `stream:features`).
    pub name: String,
    /// Attributes map (`key -> unescaped value`).
    pub attrs: BTreeMap<String, String>,
    /// Direct text content concatenated across text & CDATA nodes.
    pub text: String,
    /// Direct child elements in document order.
    pub children: Vec<XmlElement>,
}

impl XmlElement {
    /// Tag name stripped of any XML namespace prefix (`stream:features` -> `features`).
    pub fn local_name(&self) -> &str {
        self.name
            .rsplit_once(':')
            .map(|(_, local)| local)
            .unwrap_or(&self.name)
    }

    /// Look up an attribute value by exact name or local name.
    pub fn attr(&self, key: &str) -> Option<&str> {
        if let Some(v) = self.attrs.get(key) {
            return Some(v.as_str());
        }
        self.attrs
            .iter()
            .find(|(k, _)| k.rsplit_once(':').map(|(_, l)| l).unwrap_or(k) == key)
            .map(|(_, v)| v.as_str())
    }

    /// Find the first direct child whose `local_name()` matches `local`.
    pub fn child(&self, local: &str) -> Option<&XmlElement> {
        self.children.iter().find(|c| c.local_name() == local)
    }

    /// Return all direct children whose `local_name()` matches `local`.
    pub fn children_named<'a>(&'a self, local: &'a str) -> Vec<&'a XmlElement> {
        self.children
            .iter()
            .filter(|c| c.local_name() == local)
            .collect()
    }

    /// Recursively collect all text inside this element (including descendant text).
    pub fn all_text(&self) -> String {
        let mut out = self.text.clone();
        for c in &self.children {
            out.push_str(&c.all_text());
        }
        out
    }

    /// Find the first descendant (depth-first) whose `local_name()` matches `local`.
    pub fn find_descendant(&self, local: &str) -> Option<&XmlElement> {
        for c in &self.children {
            if c.local_name() == local {
                return Some(c);
            }
            if let Some(found) = c.find_descendant(local) {
                return Some(found);
            }
        }
        None
    }

    /// Find all descendants (depth-first) whose `local_name()` matches `local`.
    pub fn find_all_descendants<'a>(&'a self, local: &str) -> Vec<&'a XmlElement> {
        let mut out = Vec::new();
        self.collect_descendants(local, &mut out);
        out
    }

    fn collect_descendants<'a>(&'a self, local: &str, out: &mut Vec<&'a XmlElement>) {
        for c in &self.children {
            if c.local_name() == local {
                out.push(c);
            }
            c.collect_descendants(local, out);
        }
    }
}

/// Returns `true` if `buf` contains forbidden DTD / entity declarations (`<!DOCTYPE` or `<!ENTITY`).
pub fn contains_forbidden_dtd(buf: &str) -> bool {
    let up = buf.to_ascii_uppercase();
    up.contains("<!DOCTYPE") || up.contains("<!ENTITY")
}

/// Unescape standard XML entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`)
/// and numeric character references (`&#NNN;`, `&#xHHH;`).
pub fn unescape_xml(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            let decoded: Option<char> = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Extract the next complete top-level XML stanza (`<message>`, `<presence>`, `<iq>`,
/// `<stream:error>`, `<features>`, etc.) from a rolling stream buffer.
/// Skips leading whitespace, XML comments, and processing instructions (`<?xml ...?>`).
/// Enforces XXE rejection and `MAX_INCOMPLETE_STANZA_BYTES`.
pub fn extract_next_stanza(buf: &mut String) -> Result<Option<String>, XmlError> {
    if contains_forbidden_dtd(buf) {
        buf.clear();
        return Err(XmlError::ForbiddenDtd);
    }

    // Trim leading whitespace, XML declarations, comments, and `<stream:stream ...>` open tags
    loop {
        let trimmed_len = buf.len() - buf.trim_start().len();
        if trimmed_len > 0 {
            buf.drain(..trimmed_len);
        }
        if buf.is_empty() {
            return Ok(None);
        }
        if buf.starts_with("<?") {
            if let Some(end) = buf.find("?>") {
                buf.drain(..end + 2);
                continue;
            }
            return Ok(None);
        }
        if buf.starts_with("<!--") {
            if let Some(end) = buf.find("-->") {
                buf.drain(..end + 3);
                continue;
            }
            return Ok(None);
        }
        if buf.starts_with("<stream:stream") {
            let bytes = buf.as_bytes();
            let mut idx = 14usize;
            let mut quote: Option<u8> = None;
            let mut end = None;
            while idx < bytes.len() {
                let b = bytes[idx];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    end = Some(idx);
                    break;
                }
                idx += 1;
            }
            if let Some(end_idx) = end {
                buf.drain(..=end_idx);
                continue;
            }
            return Ok(None);
        }
        if buf.starts_with("</stream:stream") {
            if let Some(end) = buf.find('>') {
                let s = buf.drain(..=end).collect();
                return Ok(Some(s));
            }
            return Ok(None);
        }
        if !buf.starts_with('<') {
            if let Some(lt) = buf.find('<') {
                buf.drain(..lt);
                continue;
            }
            buf.clear();
            return Ok(None);
        }
        break;
    }

    // Walk tag tokens tracking depth, respecting quotes, comments, and CDATA
    let bytes = buf.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut started = false;

    while i < len {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        // Skip CDATA blocks verbatim
        if buf[i..].starts_with("<![CDATA[") {
            if let Some(rel) = buf[i + 9..].find("]]>") {
                i += 9 + rel + 3;
                continue;
            }
            break; // Incomplete CDATA
        }
        // Skip XML comments
        if buf[i..].starts_with("<!--") {
            if let Some(rel) = buf[i + 4..].find("-->") {
                i += 4 + rel + 3;
                continue;
            }
            break; // Incomplete comment
        }
        // Scan to matching '>' respecting quoted attribute values
        let tag_start = i;
        i += 1;
        let mut quote: Option<u8> = None;
        let mut tag_end: Option<usize> = None;
        while i < len {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                tag_end = Some(i);
                i += 1;
                break;
            }
            i += 1;
        }
        let Some(end_idx) = tag_end else {
            break; // Incomplete tag
        };
        let tag_slice = &buf[tag_start + 1..end_idx];
        let trimmed_tag = tag_slice.trim();
        if trimmed_tag.starts_with('?') || trimmed_tag.starts_with('!') {
            continue;
        }
        let is_closing = trimmed_tag.starts_with('/');
        let is_self_closing = trimmed_tag.ends_with('/');

        if is_closing {
            depth = depth.saturating_sub(1);
        } else {
            started = true;
            if !is_self_closing {
                depth += 1;
                if depth > MAX_XML_DEPTH {
                    return Err(XmlError::DepthExceeded);
                }
            }
        }

        if started && depth == 0 {
            let stanza: String = buf.drain(..=end_idx).collect();
            return Ok(Some(stanza));
        }
    }

    if buf.len() > MAX_INCOMPLETE_STANZA_BYTES {
        buf.clear();
        return Err(XmlError::StanzaTooLarge);
    }

    Ok(None)
}

/// Parse a single complete XML element string into an `XmlElement` DOM tree.
pub fn parse_xml_element(xml: &str) -> Result<XmlElement, XmlError> {
    if contains_forbidden_dtd(xml) {
        return Err(XmlError::ForbiddenDtd);
    }
    let bytes = xml.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;

    while i < len {
        if bytes[i] == b'<' {
            // CDATA
            if xml[i..].starts_with("<![CDATA[") {
                let end = xml[i + 9..]
                    .find("]]>")
                    .ok_or_else(|| XmlError::Malformed("Unterminated CDATA".into()))?;
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&xml[i + 9..i + 9 + end]);
                }
                i += 9 + end + 3;
                continue;
            }
            // Comment
            if xml[i..].starts_with("<!--") {
                let end = xml[i + 4..]
                    .find("-->")
                    .ok_or_else(|| XmlError::Malformed("Unterminated comment".into()))?;
                i += 4 + end + 3;
                continue;
            }
            // Processing instruction
            if xml[i..].starts_with("<?") {
                let end = xml[i + 2..]
                    .find("?>")
                    .ok_or_else(|| XmlError::Malformed("Unterminated PI".into()))?;
                i += 2 + end + 2;
                continue;
            }

            let tag_start = i + 1;
            i += 1;
            let mut quote: Option<u8> = None;
            let mut tag_end = None;
            while i < len {
                let b = bytes[i];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    tag_end = Some(i);
                    i += 1;
                    break;
                }
                i += 1;
            }
            let end_idx = tag_end.ok_or_else(|| XmlError::Malformed("Unterminated tag".into()))?;
            let inner = xml[tag_start..end_idx].trim();
            if inner.is_empty() {
                continue;
            }
            if let Some(close_name) = inner.strip_prefix('/') {
                let expected = close_name.trim();
                let finished = stack
                    .pop()
                    .ok_or_else(|| XmlError::Malformed(format!("Unexpected </{}>", expected)))?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(finished);
                } else {
                    root = Some(finished);
                }
            } else {
                let self_closing = inner.ends_with('/');
                let body = if self_closing {
                    inner[..inner.len() - 1].trim()
                } else {
                    inner
                };
                let (name, attrs) = parse_tag_head(body)?;
                let elem = XmlElement {
                    name,
                    attrs,
                    text: String::new(),
                    children: Vec::new(),
                };
                if self_closing {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(elem);
                    } else {
                        root = Some(elem);
                    }
                } else {
                    if stack.len() >= MAX_XML_DEPTH {
                        return Err(XmlError::DepthExceeded);
                    }
                    stack.push(elem);
                }
            }
        } else {
            let text_start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            if let Some(top) = stack.last_mut() {
                let chunk = &xml[text_start..i];
                if !chunk.is_empty() {
                    top.text.push_str(&unescape_xml(chunk));
                }
            }
        }
    }

    root.ok_or_else(|| XmlError::Malformed("No root element found".into()))
}

fn parse_tag_head(head: &str) -> Result<(String, BTreeMap<String, String>), XmlError> {
    let bytes = head.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let name = head[..i].to_string();
    if name.is_empty() {
        return Err(XmlError::Malformed("Empty tag name".into()));
    }
    let mut attrs = BTreeMap::new();
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let k_start = i;
        while i < len && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = head[k_start..i].to_string();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let q = bytes[i];
        if q == b'"' || q == b'\'' {
            i += 1;
            let v_start = i;
            while i < len && bytes[i] != q {
                i += 1;
            }
            let val = unescape_xml(&head[v_start..i]);
            if i < len {
                i += 1; // skip closing quote
            }
            attrs.insert(key, val);
        }
    }
    Ok((name, attrs))
}
