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

use std::borrow::Cow;
use std::collections::BTreeMap;

/// Maximum allowed size of an incomplete top-level XML stanza (256 KiB).
pub const MAX_INCOMPLETE_STANZA_BYTES: usize = 256 * 1024;
/// Maximum allowed XML element nesting depth.
pub const MAX_XML_DEPTH: usize = 32;

/// Errors returned by the streaming XML stanza framer and DOM parser.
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
        let mut out = String::with_capacity(self.text.len());
        self.collect_all_text(&mut out);
        out
    }

    /// Recursively append this element's text and all descendant text into `out`.
    fn collect_all_text(&self, out: &mut String) {
        out.push_str(&self.text);
        for c in &self.children {
            c.collect_all_text(out);
        }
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

    /// Recursively append matching descendants in depth-first order into `out`.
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
    let mut rest = buf;
    while let Some(pos) = rest.find("<!") {
        let tail = &rest.as_bytes()[pos..];
        if (tail.len() >= 9 && tail[..9].eq_ignore_ascii_case(b"<!DOCTYPE"))
            || (tail.len() >= 8 && tail[..8].eq_ignore_ascii_case(b"<!ENTITY"))
        {
            return true;
        }
        rest = &rest[pos + 2..];
    }
    false
}

/// Decode a single XML entity body (between `&` and `;`) into its Unicode character.
fn decode_xml_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
        }
        _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

/// Unescape standard XML entities without allocating when no `&` is present.
fn unescape_xml_cow(input: &str) -> Cow<'_, str> {
    if !input.contains('&') {
        return Cow::Borrowed(input);
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';')
            && let Some(ch) = decode_xml_entity(&after[..semi])
        {
            out.push(ch);
            rest = &after[semi + 1..];
            continue;
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Unescape standard XML entities (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`)
/// and numeric character references (`&#NNN;`, `&#xHHH;`).
pub fn unescape_xml(input: &str) -> String {
    unescape_xml_cow(input).into_owned()
}

/// Result of scanning forward for the closing `>` of an XML tag.
enum TagEndScan {
    /// Found the closing `>` at this byte index.
    Found(usize),
    /// Reached end of input while still inside a quoted attribute value.
    UnterminatedQuote,
    /// Reached end of input before encountering `>`.
    UnterminatedTag,
}

/// Scan `bytes` from `start` for the closing `>` of a tag, ignoring `>` inside quotes.
fn scan_tag_end(bytes: &[u8], start: usize) -> TagEndScan {
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return TagEndScan::Found(i);
        }
        i += 1;
    }
    if quote.is_some() {
        TagEndScan::UnterminatedQuote
    } else {
        TagEndScan::UnterminatedTag
    }
}

/// Single-step classification of a non-whitespace token in the stream preamble.
enum PreambleStep {
    /// Advance the cursor by the given byte count and keep skipping preamble tokens.
    Advance(usize),
    /// Emit a complete `</stream:stream>` stanza and advance by the given byte count.
    StreamClose(String, usize),
    /// Encountered an incomplete preamble token; stop scanning and wait for more bytes.
    Incomplete,
    /// Positioned at the start of a regular XML stanza.
    Ready,
}

/// Outcome of advancing past leading whitespace, comments, PIs, and stream headers.
enum PreambleOutcome {
    /// Ready to scan a regular XML stanza starting at this byte offset.
    Ready(usize),
    /// Encountered a complete `</stream:stream>` tag and the byte offset immediately after it.
    StreamClose(String, usize),
    /// Buffer ends in whitespace or an incomplete preamble construct; safe to drain up to this offset.
    Incomplete(usize),
}

/// Returns `true` if `rem` begins with a `<stream:stream` open-tag prefix.
fn is_stream_open_tag(rem: &str) -> bool {
    if !rem.starts_with("<stream:stream") {
        return false;
    }
    let bytes = rem.as_bytes();
    bytes.len() == 14 || bytes[14].is_ascii_whitespace() || bytes[14] == b'>' || bytes[14] == b'/'
}

/// Classify the leading non-whitespace token in `rem` for stream preamble skipping.
fn classify_preamble_token(rem: &str) -> PreambleStep {
    if rem.starts_with("<?") {
        return match rem.find("?>") {
            Some(end) => PreambleStep::Advance(end + 2),
            None => PreambleStep::Incomplete,
        };
    }
    if rem.starts_with("<!--") {
        return match rem.find("-->") {
            Some(end) => PreambleStep::Advance(end + 3),
            None => PreambleStep::Incomplete,
        };
    }
    if is_stream_open_tag(rem) {
        return match scan_tag_end(rem.as_bytes(), 14) {
            TagEndScan::Found(end_idx) => PreambleStep::Advance(end_idx + 1),
            TagEndScan::UnterminatedQuote | TagEndScan::UnterminatedTag => PreambleStep::Incomplete,
        };
    }
    if rem.starts_with("</stream:stream") {
        return match rem.find('>') {
            Some(end) => PreambleStep::StreamClose(rem[..=end].to_string(), end + 1),
            None => PreambleStep::Incomplete,
        };
    }
    if !rem.starts_with('<') {
        return match rem.find('<') {
            Some(lt) => PreambleStep::Advance(lt),
            None => PreambleStep::Advance(rem.len()),
        };
    }
    PreambleStep::Ready
}

/// Advance `cursor` past leading whitespace, PIs, comments, and `<stream:stream>` open tags.
fn skip_stream_preamble(buf: &str, mut cursor: usize) -> PreambleOutcome {
    loop {
        let rem = &buf[cursor..];
        let trimmed = rem.trim_start();
        cursor += rem.len() - trimmed.len();
        let rem = &buf[cursor..];
        if rem.is_empty() {
            return PreambleOutcome::Incomplete(cursor);
        }
        match classify_preamble_token(rem) {
            PreambleStep::Advance(delta) => cursor += delta,
            PreambleStep::StreamClose(stanza, delta) => {
                return PreambleOutcome::StreamClose(stanza, cursor + delta);
            }
            PreambleStep::Incomplete => return PreambleOutcome::Incomplete(cursor),
            PreambleStep::Ready => return PreambleOutcome::Ready(cursor),
        }
    }
}

/// Result of checking for a verbatim `<![CDATA[...]]>` or `<!--...-->` block.
enum VerbatimSkip {
    /// Input does not begin with a CDATA section or XML comment.
    NotVerbatim,
    /// Skipped a complete verbatim block of the given byte length.
    Skipped(usize),
    /// Verbatim block is incomplete and awaits more bytes.
    Incomplete,
}

/// Skip a `<![CDATA[...]]>` or `<!--...-->` block at the start of `rest` if present.
fn try_skip_verbatim_block(rest: &str) -> VerbatimSkip {
    if let Some(after) = rest.strip_prefix("<![CDATA[") {
        return match after.find("]]>") {
            Some(rel) => VerbatimSkip::Skipped(9 + rel + 3),
            None => VerbatimSkip::Incomplete,
        };
    }
    if let Some(after) = rest.strip_prefix("<!--") {
        return match after.find("-->") {
            Some(rel) => VerbatimSkip::Skipped(4 + rel + 3),
            None => VerbatimSkip::Incomplete,
        };
    }
    VerbatimSkip::NotVerbatim
}

/// Mutable depth-tracking state while scanning a single top-level stanza.
struct StanzaDepthState {
    /// Current element nesting depth.
    depth: usize,
    /// Whether the opening tag of the top-level stanza has been seen.
    started: bool,
    /// Byte offset where the current stanza begins (or safe discard boundary).
    stanza_start: usize,
}

impl StanzaDepthState {
    /// Update nesting depth for one tag token; returns `Ok(true)` if the top-level stanza closed.
    fn apply_tag(
        &mut self,
        trimmed_tag: &str,
        tag_start: usize,
        after_tag: usize,
    ) -> Result<bool, XmlError> {
        if trimmed_tag.starts_with('?') || trimmed_tag.starts_with('!') {
            return Ok(false);
        }
        let is_closing = trimmed_tag.starts_with('/');
        let is_self_closing = !is_closing && trimmed_tag.ends_with('/');
        if is_closing {
            if !self.started || self.depth == 0 {
                // Discard stray depth-0 closing tags `</foo>` cleanly instead of stalling framing.
                self.stanza_start = after_tag;
                return Ok(false);
            }
            self.depth -= 1;
        } else {
            if !self.started {
                self.stanza_start = tag_start;
                self.started = true;
            }
            if !is_self_closing {
                self.depth += 1;
                if self.depth > MAX_XML_DEPTH {
                    return Err(XmlError::DepthExceeded);
                }
            }
        }
        Ok(self.started && self.depth == 0)
    }
}

/// Outcome of scanning `buf` for one complete top-level XML stanza.
enum StanzaScanOutcome {
    /// Found a complete stanza spanning `start..=end_inclusive`.
    Complete {
        /// Byte index of the opening `<`.
        start: usize,
        /// Byte index of the closing `>`.
        end_inclusive: usize,
    },
    /// Stanza is incomplete; bytes before `discard_until` can be drained safely.
    Incomplete {
        /// Byte offset safe to drain from the front of the buffer.
        discard_until: usize,
    },
}

/// Scan `buf` starting at `start` for one complete depth-balanced top-level XML stanza.
fn scan_one_stanza(buf: &str, start: usize) -> Result<StanzaScanOutcome, XmlError> {
    let bytes = buf.as_bytes();
    let len = bytes.len();
    let mut i = start;
    let mut state = StanzaDepthState {
        depth: 0,
        started: false,
        stanza_start: start,
    };

    while i < len {
        let Some(rel_lt) = buf[i..].find('<') else {
            break;
        };
        i += rel_lt;
        match try_skip_verbatim_block(&buf[i..]) {
            VerbatimSkip::Skipped(delta) => {
                i += delta;
                continue;
            }
            VerbatimSkip::Incomplete => break,
            VerbatimSkip::NotVerbatim => {}
        }
        let tag_start = i;
        let TagEndScan::Found(end_idx) = scan_tag_end(bytes, tag_start + 1) else {
            break;
        };
        i = end_idx + 1;
        let trimmed_tag = buf[tag_start + 1..end_idx].trim();
        if state.apply_tag(trimmed_tag, tag_start, i)? {
            return Ok(StanzaScanOutcome::Complete {
                start: state.stanza_start,
                end_inclusive: end_idx,
            });
        }
    }

    Ok(StanzaScanOutcome::Incomplete {
        discard_until: state.stanza_start,
    })
}

/// Drain consumed prefix bytes and enforce `MAX_INCOMPLETE_STANZA_BYTES` on the remainder.
fn finalize_incomplete_buffer(buf: &mut String, drain_to: usize) -> Result<(), XmlError> {
    if drain_to > 0 {
        buf.drain(..drain_to);
    }
    if buf.len() > MAX_INCOMPLETE_STANZA_BYTES {
        buf.clear();
        return Err(XmlError::StanzaTooLarge);
    }
    Ok(())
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
    if buf.len() > MAX_INCOMPLETE_STANZA_BYTES {
        buf.clear();
        return Err(XmlError::StanzaTooLarge);
    }

    let cursor = match skip_stream_preamble(buf, 0) {
        PreambleOutcome::Incomplete(drain_to) => {
            finalize_incomplete_buffer(buf, drain_to)?;
            return Ok(None);
        }
        PreambleOutcome::StreamClose(stanza, next_cursor) => {
            buf.drain(..next_cursor);
            return Ok(Some(stanza));
        }
        PreambleOutcome::Ready(cursor) => cursor,
    };

    match scan_one_stanza(buf, cursor) {
        Ok(StanzaScanOutcome::Complete {
            start,
            end_inclusive,
        }) => {
            let stanza = buf[start..=end_inclusive].to_string();
            buf.drain(..=end_inclusive);
            Ok(Some(stanza))
        }
        Ok(StanzaScanOutcome::Incomplete { discard_until }) => {
            finalize_incomplete_buffer(buf, discard_until)?;
            Ok(None)
        }
        Err(err) => {
            buf.clear();
            Err(err)
        }
    }
}

/// Extract all complete top-level XML stanzas currently buffered in `buf` in a single
/// O(N) pass, draining `buf` at most once at the end.
pub fn extract_all_stanzas(buf: &mut String) -> Result<Vec<String>, XmlError> {
    if contains_forbidden_dtd(buf) {
        buf.clear();
        return Err(XmlError::ForbiddenDtd);
    }
    let mut out = Vec::new();
    let mut cursor = 0usize;

    loop {
        let start = match skip_stream_preamble(buf, cursor) {
            PreambleOutcome::Incomplete(drain_to) => {
                cursor = drain_to;
                break;
            }
            PreambleOutcome::StreamClose(stanza, next_cursor) => {
                out.push(stanza);
                cursor = next_cursor;
                continue;
            }
            PreambleOutcome::Ready(start) => start,
        };

        match scan_one_stanza(buf, start) {
            Ok(StanzaScanOutcome::Complete {
                start: stanza_start,
                end_inclusive,
            }) => {
                out.push(buf[stanza_start..=end_inclusive].to_string());
                cursor = end_inclusive + 1;
            }
            Ok(StanzaScanOutcome::Incomplete { discard_until }) => {
                cursor = discard_until;
                break;
            }
            Err(err) => {
                buf.clear();
                return Err(err);
            }
        }
    }

    finalize_incomplete_buffer(buf, cursor)?;
    Ok(out)
}

/// Incremental stack-based builder for constructing an `XmlElement` DOM tree.
struct DomBuilder {
    /// Open ancestor elements from root to current parent.
    stack: Vec<XmlElement>,
    /// Completed root element once closed.
    root: Option<XmlElement>,
}

impl DomBuilder {
    /// Create an empty DOM builder.
    fn new() -> Self {
        Self {
            stack: Vec::new(),
            root: None,
        }
    }

    /// Append raw (already literal, e.g. CDATA) text to the current open element.
    fn push_raw_text(&mut self, text: &str) {
        if let Some(top) = self.stack.last_mut() {
            top.text.push_str(text);
        }
    }

    /// Append entity-unescaped text to the current open element.
    fn push_escaped_text(&mut self, chunk: &str) {
        if !chunk.is_empty()
            && let Some(top) = self.stack.last_mut()
        {
            top.text.push_str(&unescape_xml_cow(chunk));
        }
    }

    /// Attach a completed element to its parent, or set it as the single document root.
    fn attach_completed(&mut self, elem: XmlElement) -> Result<(), XmlError> {
        if let Some(parent) = self.stack.last_mut() {
            parent.children.push(elem);
            return Ok(());
        }
        if self.root.is_some() {
            return Err(XmlError::Malformed("Multiple root elements".into()));
        }
        self.root = Some(elem);
        Ok(())
    }

    /// Close the top open element, validating that `close_name` matches.
    fn close_element(&mut self, close_name: &str) -> Result<(), XmlError> {
        let expected = close_name.trim();
        let finished = self
            .stack
            .pop()
            .ok_or_else(|| XmlError::Malformed(format!("Unexpected </{}>", expected)))?;
        if expected != finished.name {
            return Err(XmlError::Malformed(format!(
                "Mismatched closing tag </{}> for <{}>",
                expected, finished.name
            )));
        }
        self.attach_completed(finished)
    }

    /// Open a new element (or immediately attach a self-closing element).
    fn open_element(&mut self, inner: &str) -> Result<(), XmlError> {
        if self.stack.is_empty() && self.root.is_some() {
            return Err(XmlError::Malformed("Multiple root elements".into()));
        }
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
            self.attach_completed(elem)
        } else {
            if self.stack.len() >= MAX_XML_DEPTH {
                return Err(XmlError::DepthExceeded);
            }
            self.stack.push(elem);
            Ok(())
        }
    }

    /// Finalize parsing and return the single root `XmlElement`.
    fn finish(self) -> Result<XmlElement, XmlError> {
        if !self.stack.is_empty() {
            return Err(XmlError::Malformed("Unclosed XML element".into()));
        }
        self.root
            .ok_or_else(|| XmlError::Malformed("No root element found".into()))
    }
}

/// Handle `<![CDATA[...]]>`, `<!--...-->`, or `<?...?>` at `pos`, returning the next byte index.
fn try_parse_special_markup(
    xml: &str,
    pos: usize,
    builder: &mut DomBuilder,
) -> Result<Option<usize>, XmlError> {
    let rest = &xml[pos..];
    if let Some(after) = rest.strip_prefix("<![CDATA[") {
        let end = after
            .find("]]>")
            .ok_or_else(|| XmlError::Malformed("Unterminated CDATA".into()))?;
        builder.push_raw_text(&after[..end]);
        return Ok(Some(pos + 9 + end + 3));
    }
    if let Some(after) = rest.strip_prefix("<!--") {
        let end = after
            .find("-->")
            .ok_or_else(|| XmlError::Malformed("Unterminated comment".into()))?;
        return Ok(Some(pos + 4 + end + 3));
    }
    if let Some(after) = rest.strip_prefix("<?") {
        let end = after
            .find("?>")
            .ok_or_else(|| XmlError::Malformed("Unterminated PI".into()))?;
        return Ok(Some(pos + 2 + end + 2));
    }
    Ok(None)
}

/// Parse one `<...>` markup construct starting at `pos` and return the next byte index.
fn parse_markup_node(xml: &str, pos: usize, builder: &mut DomBuilder) -> Result<usize, XmlError> {
    if let Some(next_pos) = try_parse_special_markup(xml, pos, builder)? {
        return Ok(next_pos);
    }
    let tag_start = pos + 1;
    let end_idx = match scan_tag_end(xml.as_bytes(), tag_start) {
        TagEndScan::Found(idx) => idx,
        TagEndScan::UnterminatedQuote => {
            return Err(XmlError::Malformed("Unterminated attribute quote".into()));
        }
        TagEndScan::UnterminatedTag => {
            return Err(XmlError::Malformed("Unterminated tag".into()));
        }
    };
    let inner = xml[tag_start..end_idx].trim();
    if !inner.is_empty() {
        if let Some(close_name) = inner.strip_prefix('/') {
            builder.close_element(close_name)?;
        } else {
            builder.open_element(inner)?;
        }
    }
    Ok(end_idx + 1)
}

/// Parse a single complete XML element string into an `XmlElement` DOM tree.
pub fn parse_xml_element(xml: &str) -> Result<XmlElement, XmlError> {
    if contains_forbidden_dtd(xml) {
        return Err(XmlError::ForbiddenDtd);
    }
    let bytes = xml.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut builder = DomBuilder::new();

    while i < len {
        if bytes[i] == b'<' {
            i = parse_markup_node(xml, i, &mut builder)?;
        } else {
            let text_start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            builder.push_escaped_text(&xml[text_start..i]);
        }
    }

    builder.finish()
}

/// Advance `i` past any ASCII whitespace bytes in `bytes`.
fn skip_ascii_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Parse a single- or double-quoted attribute value starting at `*i` and advance `*i` past it.
fn parse_quoted_attr_value(head: &str, i: &mut usize) -> Result<String, XmlError> {
    let bytes = head.as_bytes();
    let len = bytes.len();
    if *i >= len {
        return Err(XmlError::Malformed("Missing attribute value".into()));
    }
    let quote = bytes[*i];
    if quote != b'"' && quote != b'\'' {
        return Err(XmlError::Malformed(
            "Expected quoted attribute value".into(),
        ));
    }
    *i += 1;
    let val_start = *i;
    while *i < len && bytes[*i] != quote {
        *i += 1;
    }
    if *i >= len {
        return Err(XmlError::Malformed("Unterminated attribute quote".into()));
    }
    let val = unescape_xml_cow(&head[val_start..*i]).into_owned();
    *i += 1; // skip closing quote
    Ok(val)
}

/// Parse an opening tag's name and `key="value"` attributes from its inner slice.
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
        i = skip_ascii_ws(bytes, i);
        if i >= len {
            break;
        }
        let k_start = i;
        while i < len && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key = head[k_start..i].to_string();
        i = skip_ascii_ws(bytes, i);
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i = skip_ascii_ws(bytes, i + 1);
        let val = parse_quoted_attr_value(head, &mut i)?;
        attrs.insert(key, val);
    }
    Ok((name, attrs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_xml_handles_named_numeric_and_invalid_entities() {
        assert_eq!(unescape_xml("plain text"), "plain text");
        assert_eq!(
            unescape_xml("&lt;tag attr=&quot;a&apos;b&quot;&gt;1 &amp; 2&lt;/tag&gt;"),
            "<tag attr=\"a'b\">1 & 2</tag>"
        );
        assert_eq!(unescape_xml("&#65;&#x42;&#X43;"), "ABC");
        assert_eq!(
            unescape_xml("&unknown; &amp &#x110000;"),
            "&unknown; &amp &#x110000;"
        );
    }

    #[test]
    fn contains_forbidden_dtd_detects_case_insensitive_doctype_and_entity() {
        assert!(contains_forbidden_dtd("<!DOCTYPE foo [<!ENTITY x 'y'>]>"));
        assert!(contains_forbidden_dtd("  <!doctype html>"));
        assert!(contains_forbidden_dtd("<!entity lol 'lol'>"));
        assert!(!contains_forbidden_dtd(
            "<!-- safe --><msg><![CDATA[ok]]></msg>"
        ));
    }

    #[test]
    fn extract_next_stanza_skips_preamble_and_handles_nested_and_partial() {
        let mut buf = String::from(
            "  <?xml version='1.0'?><!-- hi --><stream:stream from='srv' attr='a>b'>\
             <message id='1'><forwarded><message id='2'>inner</message></forwarded></message>\
             <iq id='3'/><incomplete",
        );

        let first = extract_next_stanza(&mut buf).expect("first stanza");
        assert_eq!(
            first.as_deref(),
            Some(
                "<message id='1'><forwarded><message id='2'>inner</message></forwarded></message>"
            )
        );

        let second = extract_next_stanza(&mut buf).expect("second stanza");
        assert_eq!(second.as_deref(), Some("<iq id='3'/>"));

        let third = extract_next_stanza(&mut buf).expect("incomplete stanza");
        assert_eq!(third, None);
        assert_eq!(buf, "<incomplete");
    }

    #[test]
    fn extract_next_stanza_handles_stream_close_and_stray_closing_tag() {
        let mut buf = String::from("</stray><ping/></stream:stream>");
        assert_eq!(
            extract_next_stanza(&mut buf).expect("ping"),
            Some("<ping/>".to_string())
        );
        assert_eq!(
            extract_next_stanza(&mut buf).expect("stream close"),
            Some("</stream:stream>".to_string())
        );
        assert!(buf.is_empty());
    }

    #[test]
    fn extract_all_stanzas_drains_complete_and_preserves_incomplete_tail() {
        let mut buf = String::from(
            "<?xml version='1.0'?><stream:stream>\
             <a/><b attr='x>y'><![CDATA[</b>]]><!-- </b> --></b>\
             </stream:stream><partial>",
        );
        let stanzas = extract_all_stanzas(&mut buf).expect("all stanzas");
        assert_eq!(
            stanzas,
            vec![
                "<a/>".to_string(),
                "<b attr='x>y'><![CDATA[</b>]]><!-- </b> --></b>".to_string(),
                "</stream:stream>".to_string(),
            ]
        );
        assert_eq!(buf, "<partial>");
    }

    #[test]
    fn extract_stanzas_enforce_security_limits() {
        let mut dtd_buf = String::from("<!DOCTYPE foo><a/>");
        assert_eq!(
            extract_next_stanza(&mut dtd_buf),
            Err(XmlError::ForbiddenDtd)
        );
        assert!(dtd_buf.is_empty());

        let mut deep_buf = format!(
            "{}{}",
            "<a>".repeat(MAX_XML_DEPTH + 1),
            "</a>".repeat(MAX_XML_DEPTH + 1)
        );
        assert_eq!(
            extract_all_stanzas(&mut deep_buf),
            Err(XmlError::DepthExceeded)
        );
        assert!(deep_buf.is_empty());

        let mut large_buf = format!("<a {}", "x".repeat(MAX_INCOMPLETE_STANZA_BYTES + 1));
        assert_eq!(
            extract_next_stanza(&mut large_buf),
            Err(XmlError::StanzaTooLarge)
        );
        assert!(large_buf.is_empty());
    }

    #[test]
    fn parse_xml_element_builds_dom_and_query_helpers() {
        let xml = r#"<stream:features xmlns:stream="http://etherx.jabber.org/streams">
            <!-- comment -->
            <mechanisms xmlns='urn:ietf:params:xml:ns:xmpp-sasl'>
                <mechanism>PLAIN &amp; <![CDATA[<RAW>]]></mechanism>
                <mechanism>SCRAM-SHA-1</mechanism>
            </mechanisms>
            <bind/>
        </stream:features>"#;

        let root = parse_xml_element(xml).expect("valid xml");
        assert_eq!(root.local_name(), "features");
        assert_eq!(
            root.attr("stream"),
            Some("http://etherx.jabber.org/streams")
        );
        assert!(root.child("bind").is_some());

        let mechs = root.child("mechanisms").expect("mechanisms child");
        assert_eq!(
            mechs.attr("xmlns"),
            Some("urn:ietf:params:xml:ns:xmpp-sasl")
        );
        let items = mechs.children_named("mechanism");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].text, "PLAIN & <RAW>");
        assert_eq!(root.find_all_descendants("mechanism").len(), 2);
        assert_eq!(
            root.find_descendant("mechanism").map(|e| e.text.as_str()),
            Some("PLAIN & <RAW>")
        );
        assert!(mechs.all_text().contains("SCRAM-SHA-1"));
    }

    #[test]
    fn parse_xml_element_rejects_malformed_and_forbidden_inputs() {
        assert_eq!(
            parse_xml_element("<!ENTITY a 'b'><x/>"),
            Err(XmlError::ForbiddenDtd)
        );
        assert!(matches!(
            parse_xml_element("<a></b>"),
            Err(XmlError::Malformed(_))
        ));
        assert!(matches!(
            parse_xml_element("<a/><b/>"),
            Err(XmlError::Malformed(_))
        ));
        assert!(matches!(
            parse_xml_element("<a>"),
            Err(XmlError::Malformed(_))
        ));
        assert!(matches!(
            parse_xml_element("<a k=unquoted/>"),
            Err(XmlError::Malformed(_))
        ));
        assert!(matches!(
            parse_xml_element("   "),
            Err(XmlError::Malformed(_))
        ));
    }
}
