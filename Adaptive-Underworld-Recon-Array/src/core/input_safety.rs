// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Input sanitization, safe numeric parsing, and stateful incremental UTF-8 /
// UTF-16LE / UTF-16BE log stream decoding.

//! Path containment, symlink rejection, bounded numeric parsing, and incremental UTF-16/UTF-8 log decoding.

/// Maximum number of incomplete line/pending bytes retained in memory (64 KiB).
const MAX_PARTIAL_BYTES: usize = 65_536;

/// Character encoding detected or configured for an EVE Online log stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogEncoding {
    /// Encoding has not yet been determined from the stream.
    Unknown,
    /// UTF-8 encoded text stream.
    Utf8,
    /// Little-endian UTF-16 encoded text stream.
    Utf16Le,
    /// Big-endian UTF-16 encoded text stream.
    Utf16Be,
}

/// Stateful incremental decoder for EVE Online Chatlogs and Gamelogs.
/// Handles BOM detection, odd-byte UTF-16 boundary alignment, NUL stripping,
/// and torn/partial line buffering across reads.
#[derive(Debug, Clone)]
pub struct IncrementalLogDecoder {
    encoding: LogEncoding,
    pending_bytes: Vec<u8>,
    partial_line: String,
}

impl Default for IncrementalLogDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl IncrementalLogDecoder {
    /// Create a new decoder with `LogEncoding::Unknown` and empty internal buffers.
    pub fn new() -> Self {
        Self {
            encoding: LogEncoding::Unknown,
            pending_bytes: Vec::new(),
            partial_line: String::new(),
        }
    }

    /// Return the currently active or detected `LogEncoding`.
    pub fn encoding(&self) -> LogEncoding {
        self.encoding
    }

    /// Pre-configure the decoder's encoding (e.g. after inspecting a file's header BOM).
    pub fn set_encoding(&mut self, encoding: LogEncoding) {
        self.encoding = encoding;
    }

    /// Reset buffered partial bytes/lines (used on log truncation or rotation).
    pub fn reset(&mut self) {
        self.encoding = LogEncoding::Unknown;
        if self.pending_bytes.capacity() > MAX_PARTIAL_BYTES {
            self.pending_bytes = Vec::new();
        } else {
            self.pending_bytes.clear();
        }
        if self.partial_line.capacity() > MAX_PARTIAL_BYTES {
            self.partial_line = String::new();
        } else {
            self.partial_line.clear();
        }
    }

    /// Feed a newly read chunk of bytes and return all complete decoded lines.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        if chunk.is_empty() {
            return Vec::new();
        }
        self.pending_bytes.extend_from_slice(chunk);

        if self.encoding == LogEncoding::Unknown && !self.detect_pending_encoding() {
            return Vec::new();
        }

        let prev_len = self.partial_line.len();
        self.decode_pending_bytes();
        self.shrink_pending_if_oversized();

        if self.partial_line.len() == prev_len {
            return Vec::new();
        }

        let lines = self.extract_complete_lines();
        self.enforce_partial_line_limit();
        lines
    }

    /// Flush any remaining partial line at EOF (for batch/file reads).
    pub fn flush(&mut self) -> Option<String> {
        if !self.pending_bytes.is_empty() {
            match self.encoding {
                LogEncoding::Utf16Le | LogEncoding::Utf16Be => {
                    let little_endian = self.encoding == LogEncoding::Utf16Le;
                    decode_utf16_bytes(&self.pending_bytes, little_endian, &mut self.partial_line);
                    if self.pending_bytes.len() & 1 == 1 {
                        self.partial_line.push('\u{FFFD}');
                    }
                }
                LogEncoding::Utf8 | LogEncoding::Unknown => {
                    append_sanitized_utf8(&self.pending_bytes, &mut self.partial_line);
                }
            }
            self.pending_bytes.clear();
        }

        if self.partial_line.is_empty() {
            None
        } else {
            let mut line = std::mem::take(&mut self.partial_line);
            let trimmed_len = line.trim_end_matches(['\r', '\n']).len();
            line.truncate(trimmed_len);
            Some(line)
        }
    }

    /// Detect stream encoding from `self.pending_bytes`, stripping any leading BOM.
    /// Returns `false` if more bytes are needed before deciding.
    fn detect_pending_encoding(&mut self) -> bool {
        let (encoding, bom_len) = detect_encoding_and_bom(&self.pending_bytes);
        if encoding == LogEncoding::Unknown {
            return false;
        }
        self.encoding = encoding;
        if bom_len > 0 {
            self.pending_bytes.drain(0..bom_len);
        }
        true
    }

    /// Decode all complete code units from `self.pending_bytes` into `self.partial_line`.
    fn decode_pending_bytes(&mut self) {
        match self.encoding {
            LogEncoding::Utf16Le => self.decode_pending_utf16(true),
            LogEncoding::Utf16Be => self.decode_pending_utf16(false),
            LogEncoding::Utf8 | LogEncoding::Unknown => self.decode_pending_utf8(),
        }
    }

    /// Decode all complete 2-byte UTF-16 code units from `self.pending_bytes`.
    fn decode_pending_utf16(&mut self, little_endian: bool) {
        let even_len = self.pending_bytes.len() & !1;
        if even_len > 0 {
            decode_utf16_bytes(
                &self.pending_bytes[..even_len],
                little_endian,
                &mut self.partial_line,
            );
            self.pending_bytes.drain(0..even_len);
        }
    }

    /// Decode the longest complete UTF-8 prefix from `self.pending_bytes`.
    fn decode_pending_utf8(&mut self) {
        let complete_len = complete_utf8_prefix_len(&self.pending_bytes);
        if complete_len > 0 {
            append_sanitized_utf8(&self.pending_bytes[..complete_len], &mut self.partial_line);
            self.pending_bytes.drain(0..complete_len);
        }
    }

    /// Reclaim oversized `pending_bytes` capacity once drained.
    fn shrink_pending_if_oversized(&mut self) {
        if self.pending_bytes.is_empty() && self.pending_bytes.capacity() > MAX_PARTIAL_BYTES {
            self.pending_bytes = Vec::new();
        }
    }

    /// Extract all `\n`-terminated lines from `self.partial_line`, stripping trailing `\r` bytes.
    fn extract_complete_lines(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        let mut start = 0usize;
        {
            let bytes = self.partial_line.as_bytes();
            while let Some(rel) = bytes[start..].iter().position(|&b| b == b'\n') {
                let nl = start + rel;
                let mut end = nl;
                while end > start && bytes[end - 1] == b'\r' {
                    end -= 1;
                }
                lines.push(self.partial_line[start..end].to_string());
                start = nl + 1;
            }
        }
        if start > 0 {
            self.partial_line.drain(..start);
        }
        lines
    }

    /// Cap the incomplete tail in `self.partial_line` at `MAX_PARTIAL_BYTES` on a UTF-8 boundary.
    fn enforce_partial_line_limit(&mut self) {
        if self.partial_line.len() > MAX_PARTIAL_BYTES {
            let mut safe_cut = self.partial_line.len() - MAX_PARTIAL_BYTES;
            while safe_cut < self.partial_line.len()
                && !self.partial_line.is_char_boundary(safe_cut)
            {
                safe_cut += 1;
            }
            self.partial_line.drain(..safe_cut);
        }

        if self.partial_line.is_empty() && self.partial_line.capacity() > MAX_PARTIAL_BYTES {
            self.partial_line = String::new();
        }
    }
}

/// Detect log encoding and leading BOM length (in bytes) from a prefix slice.
fn detect_encoding_and_bom(bytes: &[u8]) -> (LogEncoding, usize) {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        (LogEncoding::Utf16Le, 2)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        (LogEncoding::Utf16Be, 2)
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (LogEncoding::Utf8, 3)
    } else if bytes.len() >= 4 {
        (detect_bomless_encoding(bytes), 0)
    } else {
        (LogEncoding::Unknown, 0)
    }
}

/// Heuristically classify a BOM-less byte slice as UTF-16LE, UTF-16BE, or UTF-8
/// by inspecting NUL-byte distribution across even and odd byte positions.
fn detect_bomless_encoding(bytes: &[u8]) -> LogEncoding {
    let odd_nulls = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    let even_nulls = bytes.iter().step_by(2).filter(|&&b| b == 0).count();
    let pairs = bytes.len() / 2;
    if pairs > 0 && odd_nulls * 2 >= pairs && even_nulls == 0 {
        LogEncoding::Utf16Le
    } else if pairs > 0 && even_nulls * 2 >= pairs && odd_nulls == 0 {
        LogEncoding::Utf16Be
    } else {
        LogEncoding::Utf8
    }
}

/// Align a target seek offset to the encoding's code-unit boundary and skip any leading BOM.
fn align_seek_offset(encoding: LogEncoding, target_offset: u64, bom_len: usize) -> u64 {
    match encoding {
        LogEncoding::Utf16Le | LogEncoding::Utf16Be => {
            let even = target_offset & !1;
            if even < 2 && bom_len == 2 { 2 } else { even }
        }
        LogEncoding::Utf8 => {
            if target_offset < 3 && bom_len == 3 {
                3
            } else {
                target_offset
            }
        }
        LogEncoding::Unknown => target_offset,
    }
}

/// Decode complete 2-byte UTF-16 code units from `bytes` into `out`, stripping NUL and BOM characters.
fn decode_utf16_bytes(bytes: &[u8], little_endian: bool, out: &mut String) {
    let even_len = bytes.len() & !1;
    if even_len == 0 {
        return;
    }
    out.reserve(even_len / 2);
    let units = bytes[..even_len].as_chunks::<2>().0.iter().map(|&pair| {
        if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        }
    });
    for res in char::decode_utf16(units) {
        let ch = res.unwrap_or('\u{FFFD}');
        if ch != '\0' && ch != '\u{feff}' {
            out.push(ch);
        }
    }
}

/// Lossily decode UTF-8 `bytes` into `out`, stripping NUL (`\0`) and BOM (`\u{feff}`) characters.
fn append_sanitized_utf8(bytes: &[u8], out: &mut String) {
    let cow = String::from_utf8_lossy(bytes);
    if cow.as_bytes().contains(&0) || cow.contains('\u{feff}') {
        out.reserve(cow.len());
        for ch in cow.chars() {
            if ch != '\0' && ch != '\u{feff}' {
                out.push(ch);
            }
        }
    } else {
        out.push_str(&cow);
    }
}

/// Truncate `text` to at most `max_chars` Unicode scalar values.
pub fn clamp_text(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => text[..byte_idx].to_string(),
        None => text.to_string(),
    }
}

/// Remove Unicode control characters from `text`, preserving tabs (`\t`) and newlines (`\n`).
pub fn strip_control_chars(text: &str) -> String {
    text.chars()
        .filter(|&c| !c.is_control() || c == '\t' || c == '\n')
        .collect()
}

/// Determine whether `,` acts as the decimal separator in a whitespace-stripped numeric string.
fn is_comma_decimal(s: &str) -> bool {
    let mut comma_count = 0usize;
    let mut dot_count = 0usize;
    let mut last_comma = None;
    let mut last_dot = None;

    for (i, b) in s.bytes().enumerate() {
        if b == b',' {
            comma_count += 1;
            last_comma = Some(i);
        } else if b == b'.' {
            dot_count += 1;
            last_dot = Some(i);
        }
    }

    // Decide whether ',' or '.' acts as the decimal separator:
    // - Both present: whichever separator appears last is the decimal separator.
    // - Only ',' present: if single comma and NOT 3 trailing digits -> decimal comma;
    //   otherwise commas are thousands separators (e.g. "42,000" or "1,234,567").
    if comma_count > 0 && dot_count > 0 {
        last_comma > last_dot
    } else if comma_count == 1 {
        let idx = last_comma.unwrap_or(0);
        s.len().saturating_sub(idx + 1) != 3
    } else {
        false
    }
}

/// Normalize an ASCII numeric string into `buf` with `.` as the sole decimal separator.
fn normalize_numeric_str_to_ascii(s: &str, buf: &mut [u8; 64]) -> Option<usize> {
    let comma_is_decimal = is_comma_decimal(s);
    let mut len = 0usize;

    for b in s.bytes() {
        let out_byte = match b {
            b',' if comma_is_decimal => b'.',
            b',' => continue,
            b'.' if comma_is_decimal => continue,
            other => other,
        };
        if len >= buf.len() {
            return None;
        }
        buf[len] = out_byte;
        len += 1;
    }
    Some(len)
}

/// Copy `raw` into a 64-byte ASCII stack buffer while stripping ASCII whitespace, NBSP,
/// and narrow NBSP. Returns `None` if non-ASCII bytes remain or the buffer overflows.
fn strip_ws_into_stack(raw: &str, out: &mut [u8; 64]) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut len = 0usize;
    while i < bytes.len() {
        let rest = &bytes[i..];
        if matches!(rest[0], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        } else if rest.starts_with(&[0xC2, 0xA0]) {
            i += 2;
        } else if rest.starts_with(&[0xE2, 0x80, 0xAF]) {
            i += 3;
        } else if rest[0] >= 0x80 || len >= out.len() {
            return None;
        } else {
            out[len] = rest[0];
            len += 1;
            i += 1;
        }
    }
    Some(len)
}

/// Strip ASCII whitespace, NBSP (`U+00A0`), and narrow NBSP (`U+202F`) into an owned `String`.
fn strip_ws_to_string(raw: &str) -> String {
    raw.chars()
        .filter(|c| !matches!(c, ' ' | '\u{00a0}' | '\u{202f}' | '\t' | '\r' | '\n'))
        .collect()
}

/// Heap-allocated fallback parser for locale-formatted floating-point numbers.
fn parse_float_heap(raw: &str) -> Option<f64> {
    let cleaned = strip_ws_to_string(raw);
    if cleaned.is_empty() {
        return None;
    }
    let comma_is_decimal = is_comma_decimal(&cleaned);
    let normalized = if comma_is_decimal {
        let mut s = String::with_capacity(cleaned.len());
        for ch in cleaned.chars() {
            if ch == ',' {
                s.push('.');
            } else if ch != '.' {
                s.push(ch);
            }
        }
        s
    } else {
        cleaned.replace(',', "")
    };
    normalized.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Safely parse locale-formatted numbers (commas, spaces, NBSP, narrow NBSP).
pub fn parse_float_safe(raw: &str) -> Option<f64> {
    let mut clean_stack = [0u8; 64];
    if let Some(clean_len) = strip_ws_into_stack(raw, &mut clean_stack) {
        if clean_len == 0 {
            return None;
        }
        // SAFETY-equivalent pure safe slice: `strip_ws_into_stack` only writes ASCII bytes (< 0x80).
        if let Ok(cleaned) = std::str::from_utf8(&clean_stack[..clean_len]) {
            let mut norm_stack = [0u8; 64];
            if let Some(norm_len) = normalize_numeric_str_to_ascii(cleaned, &mut norm_stack)
                && let Ok(norm) = std::str::from_utf8(&norm_stack[..norm_len])
            {
                return norm.parse::<f64>().ok().filter(|v| v.is_finite());
            }
        }
    }

    parse_float_heap(raw)
}

/// Return the expected UTF-8 byte length for a leading byte.
fn utf8_char_width(lead: u8) -> usize {
    if lead < 0x80 {
        1
    } else if (lead & 0b1110_0000) == 0b1100_0000 {
        2
    } else if (lead & 0b1111_0000) == 0b1110_0000 {
        3
    } else if (lead & 0b1111_1000) == 0b1111_0000 {
        4
    } else {
        1
    }
}

/// Inspect the last up to 3 bytes of `bytes` for a truncated multi-byte UTF-8 sequence,
/// returning the index where the incomplete tail begins (or `bytes.len()` if none).
fn incomplete_utf8_tail_start(bytes: &[u8]) -> usize {
    let end = bytes.len();
    let start = end.saturating_sub(3);
    for i in (start..end).rev() {
        let b = bytes[i];
        if (b & 0b1100_0000) != 0b1000_0000 {
            if bytes.len() - i < utf8_char_width(b) {
                return i;
            }
            break;
        }
    }
    end
}

/// Compute the longest prefix length of `bytes` that does not end mid-UTF-8 character.
fn complete_utf8_prefix_len(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => incomplete_utf8_tail_start(bytes),
    }
}

/// Maximum EVE log file size accepted for passive tailing (256 MiB).
pub const MAX_SAFE_LOG_BYTES: u64 = 256 * 1024 * 1024;

/// Verify that `path` resolves inside `base_dir` after canonicalization (blocks `..` & symlink escape).
pub fn is_path_under(path: &std::path::Path, base_dir: &std::path::Path) -> bool {
    let Ok(canon_base) = std::fs::canonicalize(base_dir) else {
        return false;
    };
    let Ok(canon_path) = std::fs::canonicalize(path) else {
        return false;
    };
    canon_path.starts_with(&canon_base)
}

/// Reject symlinks, non-regular files, and oversized files before reading EVE log files.
pub fn is_safe_log_file(path: &std::path::Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= MAX_SAFE_LOG_BYTES
        }
        Err(_) => false,
    }
}

/// Reject symlinks, non-regular files, oversized files, and paths outside `allowed_root`.
pub fn is_safe_log_file_under(path: &std::path::Path, allowed_root: &std::path::Path) -> bool {
    is_safe_log_file(path) && is_path_under(path, allowed_root)
}

/// Reject symlinks, non-regular files, oversized files, and paths outside a pre-canonicalized `canonical_root`.
pub fn is_safe_log_file_under_canonical(
    path: &std::path::Path,
    canonical_root: &std::path::Path,
) -> bool {
    if !is_safe_log_file(path) {
        return false;
    }
    let Ok(canon_path) = std::fs::canonicalize(path) else {
        return false;
    };
    canon_path.starts_with(canonical_root)
}

/// Inspect the beginning of an open EVE log file to detect its encoding (UTF-16LE/BE or UTF-8)
/// and align a desired seek offset to an even byte boundary when the file is UTF-16.
pub fn detect_file_encoding_and_align(
    file: &mut std::fs::File,
    target_offset: u64,
) -> (LogEncoding, u64) {
    use std::io::{Read, Seek, SeekFrom};

    let mut hdr = [0u8; 64];
    if file.seek(SeekFrom::Start(0)).is_err() {
        return (LogEncoding::Unknown, target_offset);
    }
    let n = file.read(&mut hdr).unwrap_or(0);
    let (enc, bom_len) = detect_encoding_and_bom(&hdr[..n]);
    let aligned = align_seek_offset(enc, target_offset, bom_len);
    let _ = file.seek(SeekFrom::Start(aligned));
    (enc, aligned)
}

/// Safely parse a non-negative locale-formatted number into a `u64`, rounding to the nearest integer.
pub fn parse_u64_safe(raw: &str) -> Option<u64> {
    let v = parse_float_safe(raw)?;
    if !v.is_finite() || v < 0.0 || v > (u64::MAX as f64) {
        return None;
    }
    Some(v.round() as u64)
}

/// Return `true` if `s` consists of a non-empty ASCII digit prefix followed by one or more
/// dot-separated 3-digit ASCII groups (e.g. `1.200` or `1.234.567`).
fn is_eu_dotted_groups(s: &[u8]) -> bool {
    if !s.contains(&b'.') || s.contains(&b',') {
        return false;
    }
    let mut iter = s.split(|&b| b == b'.');
    let Some(first) = iter.next() else {
        return false;
    };
    if first.is_empty() || !first.iter().all(u8::is_ascii_digit) {
        return false;
    }
    let mut group_count = 0usize;
    for part in iter {
        if part.len() != 3 || !part.iter().all(u8::is_ascii_digit) {
            return false;
        }
        group_count += 1;
    }
    group_count > 0
}

/// Accumulate ASCII digits in a validated dot-grouped integer slice into a `u64`.
fn accumulate_dotted_u64(s: &[u8]) -> Option<u64> {
    let mut acc: u64 = 0;
    for &b in s {
        if b != b'.' {
            acc = acc.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
        }
    }
    Some(acc)
}

/// Parse whole-integer quantities where dots followed by 3-digit groups
/// (e.g. European locale "1.200" or "1.234.567") are thousands separators.
pub fn parse_int_eu_safe(raw: &str) -> Option<u64> {
    let mut stack = [0u8; 64];
    if let Some(len) = strip_ws_into_stack(raw, &mut stack) {
        if len == 0 {
            return None;
        }
        let s = &stack[..len];
        if is_eu_dotted_groups(s) {
            return accumulate_dotted_u64(s);
        }
        if let Ok(cleaned) = std::str::from_utf8(s) {
            return parse_u64_safe(cleaned);
        }
    }

    let cleaned = strip_ws_to_string(raw);
    if cleaned.is_empty() {
        return None;
    }
    if is_eu_dotted_groups(cleaned.as_bytes()) {
        return accumulate_dotted_u64(cleaned.as_bytes());
    }
    parse_u64_safe(&cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn encode_utf16_le(s: &str, with_bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if with_bom {
            out.extend_from_slice(&[0xFF, 0xFE]);
        }
        for unit in s.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    fn encode_utf16_be(s: &str, with_bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if with_bom {
            out.extend_from_slice(&[0xFE, 0xFF]);
        }
        for unit in s.encode_utf16() {
            out.extend_from_slice(&unit.to_be_bytes());
        }
        out
    }

    #[test]
    fn decoder_utf8_with_bom_crlf_and_flush() {
        let mut dec = IncrementalLogDecoder::new();
        let mut input = vec![0xEF, 0xBB, 0xBF];
        input.extend_from_slice(b"line one\r\nline\0 two\npartial tail");

        let lines = dec.feed(&input);
        assert_eq!(dec.encoding(), LogEncoding::Utf8);
        assert_eq!(lines, vec!["line one", "line two"]);
        assert_eq!(dec.flush().as_deref(), Some("partial tail"));
        assert_eq!(dec.flush(), None);
    }

    #[test]
    fn decoder_utf16_le_with_bom() {
        let mut dec = IncrementalLogDecoder::new();
        let bytes = encode_utf16_le("Hello EVE\r\nSecond line\ntail", true);

        let lines = dec.feed(&bytes);
        assert_eq!(dec.encoding(), LogEncoding::Utf16Le);
        assert_eq!(lines, vec!["Hello EVE", "Second line"]);
        assert_eq!(dec.flush().as_deref(), Some("tail"));
    }

    #[test]
    fn decoder_utf16_be_with_bom() {
        let mut dec = IncrementalLogDecoder::new();
        let bytes = encode_utf16_be("Alpha\r\nBeta\ngamma", true);

        let lines = dec.feed(&bytes);
        assert_eq!(dec.encoding(), LogEncoding::Utf16Be);
        assert_eq!(lines, vec!["Alpha", "Beta"]);
        assert_eq!(dec.flush().as_deref(), Some("gamma"));
    }

    #[test]
    fn decoder_split_chunk_streaming_utf8_and_utf16() {
        // Multi-byte UTF-8 character ("€" = E2 82 AC) split across chunks
        let mut utf8_dec = IncrementalLogDecoder::new();
        let payload = "price: 10€\nnext".as_bytes();
        let mut collected = Vec::new();
        for chunk in payload.chunks(2) {
            collected.extend(utf8_dec.feed(chunk));
        }
        assert_eq!(utf8_dec.encoding(), LogEncoding::Utf8);
        assert_eq!(collected, vec!["price: 10€"]);
        assert_eq!(utf8_dec.flush().as_deref(), Some("next"));

        // UTF-16LE fed 1 byte at a time (odd-byte boundary alignment)
        let mut u16_dec = IncrementalLogDecoder::new();
        let u16_payload = encode_utf16_le("Warp\nJump", true);
        let mut u16_lines = Vec::new();
        for byte in u16_payload.chunks(1) {
            u16_lines.extend(u16_dec.feed(byte));
        }
        assert_eq!(u16_dec.encoding(), LogEncoding::Utf16Le);
        assert_eq!(u16_lines, vec!["Warp"]);
        assert_eq!(u16_dec.flush().as_deref(), Some("Jump"));
    }

    #[test]
    fn decoder_enforces_partial_line_safety_limit_and_reset() {
        let mut dec = IncrementalLogDecoder::new();
        dec.set_encoding(LogEncoding::Utf8);

        let oversized = vec![b'a'; MAX_PARTIAL_BYTES + 1024];
        let lines = dec.feed(&oversized);
        assert!(lines.is_empty());

        let tail = dec.flush().expect("capped tail should remain");
        assert_eq!(tail.len(), MAX_PARTIAL_BYTES);

        dec.reset();
        assert_eq!(dec.encoding(), LogEncoding::Unknown);
        assert_eq!(dec.flush(), None);
    }

    #[test]
    fn text_and_numeric_safety_helpers() {
        assert_eq!(clamp_text("héllo", 3), "hél");
        assert_eq!(clamp_text("abc", 10), "abc");
        assert_eq!(strip_control_chars("a\x00b\tc\nd\x1be"), "ab\tc\nde");

        assert_eq!(parse_float_safe("1,234.56"), Some(1234.56));
        assert_eq!(parse_float_safe("1.234,56"), Some(1234.56));
        assert_eq!(parse_float_safe("42\u{00a0}000"), Some(42000.0));
        assert_eq!(parse_float_safe("12\u{202f}345,5"), Some(12345.5));
        assert_eq!(parse_float_safe("NaN"), None);
        assert_eq!(parse_float_safe("   "), None);

        assert_eq!(parse_u64_safe("42,000"), Some(42_000));
        assert_eq!(parse_u64_safe("-5"), None);

        assert_eq!(parse_int_eu_safe("1.200"), Some(1_200));
        assert_eq!(parse_int_eu_safe("1.234.567"), Some(1_234_567));
        assert_eq!(parse_int_eu_safe("99,5"), Some(100));
    }

    #[test]
    fn file_encoding_alignment_and_path_containment() {
        let dir = std::env::temp_dir().join(format!(
            "aura_input_safety_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let file_path = dir.join("sample_utf16le.txt");

        {
            let mut f = std::fs::File::create(&file_path).expect("create temp log");
            let data = encode_utf16_le("Test line\n", true);
            f.write_all(&data).expect("write temp log");
        }

        assert!(is_safe_log_file(&file_path));
        assert!(is_safe_log_file_under(&file_path, &dir));
        let canon_dir = std::fs::canonicalize(&dir).expect("canonicalize temp dir");
        assert!(is_safe_log_file_under_canonical(&file_path, &canon_dir));
        assert!(!is_path_under(&dir, &file_path));

        let mut f = std::fs::File::open(&file_path).expect("open temp log");
        assert_eq!(
            detect_file_encoding_and_align(&mut f, 0),
            (LogEncoding::Utf16Le, 2)
        );
        assert_eq!(
            detect_file_encoding_and_align(&mut f, 5),
            (LogEncoding::Utf16Le, 4)
        );

        let _ = std::fs::remove_file(&file_path);
        let _ = std::fs::remove_dir(&dir);
    }
}
