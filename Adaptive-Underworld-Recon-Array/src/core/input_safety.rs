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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogEncoding {
    Unknown,
    Utf8,
    Utf16Le,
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
    pub fn new() -> Self {
        Self {
            encoding: LogEncoding::Unknown,
            pending_bytes: Vec::new(),
            partial_line: String::new(),
        }
    }

    pub fn encoding(&self) -> LogEncoding {
        self.encoding
    }

    /// Pre-configure the decoder's encoding (e.g. after inspecting a file's header BOM).
    pub fn set_encoding(&mut self, encoding: LogEncoding) {
        self.encoding = encoding;
    }

    /// Reset buffered partial bytes/lines (used on log truncation or rotation).
    pub fn reset(&mut self) {
        const MAX_PARTIAL_BYTES: usize = 65_536;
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
        const MAX_PARTIAL_BYTES: usize = 65_536;
        if chunk.is_empty() {
            return Vec::new();
        }
        self.pending_bytes.extend_from_slice(chunk);

        // Detect encoding on first non-trivial chunk
        if self.encoding == LogEncoding::Unknown {
            if self.pending_bytes.len() >= 2
                && self.pending_bytes[0] == 0xFF
                && self.pending_bytes[1] == 0xFE
            {
                self.encoding = LogEncoding::Utf16Le;
                self.pending_bytes.drain(0..2);
            } else if self.pending_bytes.len() >= 2
                && self.pending_bytes[0] == 0xFE
                && self.pending_bytes[1] == 0xFF
            {
                self.encoding = LogEncoding::Utf16Be;
                self.pending_bytes.drain(0..2);
            } else if self.pending_bytes.len() >= 3
                && self.pending_bytes[0] == 0xEF
                && self.pending_bytes[1] == 0xBB
                && self.pending_bytes[2] == 0xBF
            {
                self.encoding = LogEncoding::Utf8;
                self.pending_bytes.drain(0..3);
            } else if self.pending_bytes.len() >= 4 {
                // Heuristic for BOM-less UTF-16LE (common in EVE logs after seek)
                let odd_nulls = self
                    .pending_bytes
                    .iter()
                    .skip(1)
                    .step_by(2)
                    .filter(|&&b| b == 0)
                    .count();
                let even_nulls = self
                    .pending_bytes
                    .iter()
                    .step_by(2)
                    .filter(|&&b| b == 0)
                    .count();
                let pairs = self.pending_bytes.len() / 2;
                if pairs > 0 && odd_nulls * 2 >= pairs && even_nulls == 0 {
                    self.encoding = LogEncoding::Utf16Le;
                } else if pairs > 0 && even_nulls * 2 >= pairs && odd_nulls == 0 {
                    self.encoding = LogEncoding::Utf16Be;
                } else {
                    self.encoding = LogEncoding::Utf8;
                }
            } else {
                // Wait for more bytes if < 4 bytes and no BOM yet
                return Vec::new();
            }
        }

        // Decode directly into `self.partial_line`, stripping NUL and BOM in a single pass.
        let prev_len = self.partial_line.len();
        match self.encoding {
            LogEncoding::Utf16Le => {
                let even_len = self.pending_bytes.len() & !1;
                if even_len > 0 {
                    self.partial_line.reserve(even_len / 2);
                    for res in char::decode_utf16(
                        self.pending_bytes[..even_len]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&[lo, hi]| u16::from_le_bytes([lo, hi])),
                    ) {
                        let ch = res.unwrap_or('\u{FFFD}');
                        if ch != '\0' && ch != '\u{feff}' {
                            self.partial_line.push(ch);
                        }
                    }
                    self.pending_bytes.drain(0..even_len);
                }
            }
            LogEncoding::Utf16Be => {
                let even_len = self.pending_bytes.len() & !1;
                if even_len > 0 {
                    self.partial_line.reserve(even_len / 2);
                    for res in char::decode_utf16(
                        self.pending_bytes[..even_len]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&[hi, lo]| u16::from_be_bytes([hi, lo])),
                    ) {
                        let ch = res.unwrap_or('\u{FFFD}');
                        if ch != '\0' && ch != '\u{feff}' {
                            self.partial_line.push(ch);
                        }
                    }
                    self.pending_bytes.drain(0..even_len);
                }
            }
            LogEncoding::Utf8 | LogEncoding::Unknown => {
                // Preserve incomplete trailing multi-byte UTF-8 sequence across chunk boundaries
                let complete_len = complete_utf8_prefix_len(&self.pending_bytes);
                if complete_len > 0 {
                    let cow = String::from_utf8_lossy(&self.pending_bytes[..complete_len]);
                    if cow.as_bytes().contains(&0) || cow.contains('\u{feff}') {
                        self.partial_line.reserve(cow.len());
                        for ch in cow.chars() {
                            if ch != '\0' && ch != '\u{feff}' {
                                self.partial_line.push(ch);
                            }
                        }
                    } else {
                        self.partial_line.push_str(&cow);
                    }
                    self.pending_bytes.drain(0..complete_len);
                }
            }
        }

        if self.pending_bytes.is_empty() && self.pending_bytes.capacity() > MAX_PARTIAL_BYTES {
            self.pending_bytes = Vec::new();
        }

        if self.partial_line.len() == prev_len {
            return Vec::new();
        }

        // Extract all `\n`-terminated lines in a single forward scan, then drain once.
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

        // Enforce MAX_PARTIAL_BYTES (64 KiB) AFTER line extraction on the incomplete tail only.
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

        lines
    }

    /// Flush any remaining partial line at EOF (for batch/file reads).
    pub fn flush(&mut self) -> Option<String> {
        if !self.pending_bytes.is_empty() {
            match self.encoding {
                LogEncoding::Utf16Le => {
                    let even_len = self.pending_bytes.len() & !1;
                    for res in char::decode_utf16(
                        self.pending_bytes[..even_len]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&[lo, hi]| u16::from_le_bytes([lo, hi])),
                    ) {
                        let ch = res.unwrap_or('\u{FFFD}');
                        if ch != '\0' && ch != '\u{feff}' {
                            self.partial_line.push(ch);
                        }
                    }
                    if self.pending_bytes.len() & 1 == 1 {
                        self.partial_line.push('\u{FFFD}');
                    }
                }
                LogEncoding::Utf16Be => {
                    let even_len = self.pending_bytes.len() & !1;
                    for res in char::decode_utf16(
                        self.pending_bytes[..even_len]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&[hi, lo]| u16::from_be_bytes([hi, lo])),
                    ) {
                        let ch = res.unwrap_or('\u{FFFD}');
                        if ch != '\0' && ch != '\u{feff}' {
                            self.partial_line.push(ch);
                        }
                    }
                    if self.pending_bytes.len() & 1 == 1 {
                        self.partial_line.push('\u{FFFD}');
                    }
                }
                LogEncoding::Utf8 | LogEncoding::Unknown => {
                    let cow = String::from_utf8_lossy(&self.pending_bytes);
                    for ch in cow.chars() {
                        if ch != '\0' && ch != '\u{feff}' {
                            self.partial_line.push(ch);
                        }
                    }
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
}

pub fn clamp_text(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => text[..byte_idx].to_string(),
        None => text.to_string(),
    }
}

pub fn strip_control_chars(text: &str) -> String {
    text.chars()
        .filter(|&c| !c.is_control() || c == '\t' || c == '\n')
        .collect()
}

fn normalize_numeric_str_to_ascii(s: &str, buf: &mut [u8; 64]) -> Option<usize> {
    let mut len = 0usize;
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
    let comma_is_decimal = if comma_count > 0 && dot_count > 0 {
        last_comma > last_dot
    } else if comma_count == 1 {
        let idx = last_comma.unwrap_or(0);
        let after_len = s.len().saturating_sub(idx + 1);
        after_len != 3
    } else {
        false
    };

    for b in s.bytes() {
        if b == b',' {
            if comma_is_decimal {
                if len >= buf.len() {
                    return None;
                }
                buf[len] = b'.';
                len += 1;
            }
        } else if b == b'.' {
            if comma_count > 0 && comma_is_decimal {
                // '.' is thousands separator in EU format like "1.234,56"
            } else {
                if len >= buf.len() {
                    return None;
                }
                buf[len] = b'.';
                len += 1;
            }
        } else {
            if len >= buf.len() {
                return None;
            }
            buf[len] = b;
            len += 1;
        }
    }
    Some(len)
}

fn strip_ws_into_stack(raw: &str, out: &mut [u8; 64]) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut len = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b' ' || b == b'\t' || b == b'\r' || b == b'\n' {
            i += 1;
            continue;
        }
        // NBSP (U+00A0) = C2 A0
        if b == 0xC2 && i + 1 < bytes.len() && bytes[i + 1] == 0xA0 {
            i += 2;
            continue;
        }
        // Narrow NBSP (U+202F) = E2 80 AF
        if b == 0xE2 && i + 2 < bytes.len() && bytes[i + 1] == 0x80 && bytes[i + 2] == 0xAF {
            i += 3;
            continue;
        }
        if b >= 0x80 || len >= out.len() {
            return None;
        }
        out[len] = b;
        len += 1;
        i += 1;
    }
    Some(len)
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

    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{00a0}' | '\u{202f}' | '\t' | '\r' | '\n'))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let comma_count = cleaned.matches(',').count();
    let dot_count = cleaned.matches('.').count();
    let comma_is_decimal = if comma_count > 0 && dot_count > 0 {
        cleaned.rfind(',') > cleaned.rfind('.')
    } else if comma_count == 1 {
        cleaned.split(',').nth(1).is_some_and(|p| p.len() != 3)
    } else {
        false
    };

    let normalized = if comma_count > 0 && comma_is_decimal {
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

/// Compute the longest prefix length of `bytes` that does not end mid-UTF-8 character.
fn complete_utf8_prefix_len(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(e) => {
            if e.error_len().is_none() {
                // Incomplete multi-byte sequence at the tail — keep trailing bytes buffered
                e.valid_up_to()
            } else {
                // Genuine invalid byte sequence — let from_utf8_lossy replace it,
                // while still checking the tail (last 3 bytes) for an incomplete lead byte
                let mut end = bytes.len();
                let start = end.saturating_sub(3);
                for i in (start..end).rev() {
                    let b = bytes[i];
                    if (b & 0b1100_0000) != 0b1000_0000 {
                        let expected = if b < 0x80 {
                            1
                        } else if (b & 0b1110_0000) == 0b1100_0000 {
                            2
                        } else if (b & 0b1111_0000) == 0b1110_0000 {
                            3
                        } else if (b & 0b1111_1000) == 0b1111_0000 {
                            4
                        } else {
                            1
                        };
                        if bytes.len() - i < expected {
                            end = i;
                        }
                        break;
                    }
                }
                end
            }
        }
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
    let slice = &hdr[..n];

    let has_utf16_le_bom = slice.len() >= 2 && slice[0] == 0xFF && slice[1] == 0xFE;
    let has_utf16_be_bom = slice.len() >= 2 && slice[0] == 0xFE && slice[1] == 0xFF;
    let has_utf8_bom = slice.len() >= 3 && slice[0] == 0xEF && slice[1] == 0xBB && slice[2] == 0xBF;

    let enc = if has_utf16_le_bom {
        LogEncoding::Utf16Le
    } else if has_utf16_be_bom {
        LogEncoding::Utf16Be
    } else if has_utf8_bom {
        LogEncoding::Utf8
    } else if slice.len() >= 4 {
        let odd_nulls = slice.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
        let even_nulls = slice.iter().step_by(2).filter(|&&b| b == 0).count();
        let pairs = slice.len() / 2;
        if pairs > 0 && odd_nulls * 2 >= pairs && even_nulls == 0 {
            LogEncoding::Utf16Le
        } else if pairs > 0 && even_nulls * 2 >= pairs && odd_nulls == 0 {
            LogEncoding::Utf16Be
        } else {
            LogEncoding::Utf8
        }
    } else {
        LogEncoding::Unknown
    };

    let aligned = match enc {
        LogEncoding::Utf16Le | LogEncoding::Utf16Be => {
            // Preserve 2-byte UTF-16 code-unit alignment; skip 2-byte BOM if offset < 2
            let even = target_offset & !1;
            if even < 2 && (has_utf16_le_bom || has_utf16_be_bom) {
                2
            } else {
                even
            }
        }
        LogEncoding::Utf8 => {
            if target_offset < 3 && has_utf8_bom {
                3
            } else {
                target_offset
            }
        }
        LogEncoding::Unknown => target_offset,
    };

    let _ = file.seek(SeekFrom::Start(aligned));
    (enc, aligned)
}

pub fn parse_u64_safe(raw: &str) -> Option<u64> {
    let v = parse_float_safe(raw)?;
    if !v.is_finite() || v < 0.0 || v > (u64::MAX as f64) {
        return None;
    }
    Some(v.round() as u64)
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
        if s.contains(&b'.') && !s.contains(&b',') {
            let mut valid_groups = true;
            let mut acc: u64 = 0;
            let mut iter = s.split(|&b| b == b'.');
            let first = iter.next().unwrap_or(&[]);
            if first.is_empty() || !first.iter().all(u8::is_ascii_digit) {
                valid_groups = false;
            } else {
                for &b in first {
                    acc = acc.checked_mul(10)?.checked_add((b - b'0') as u64)?;
                }
                let mut group_count = 0usize;
                for part in iter {
                    group_count += 1;
                    if part.len() != 3 || !part.iter().all(u8::is_ascii_digit) {
                        valid_groups = false;
                        break;
                    }
                    for &b in part {
                        acc = acc.checked_mul(10)?.checked_add((b - b'0') as u64)?;
                    }
                }
                if group_count == 0 {
                    valid_groups = false;
                }
            }
            if valid_groups {
                return Some(acc);
            }
        }
        if let Ok(cleaned) = std::str::from_utf8(s) {
            return parse_u64_safe(cleaned);
        }
    }

    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{00a0}' | '\u{202f}' | '\t' | '\r' | '\n'))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.contains('.') && !cleaned.contains(',') {
        let mut parts = cleaned.split('.');
        let first = parts.next().unwrap_or("");
        if !first.is_empty() && first.bytes().all(|b| b.is_ascii_digit()) {
            let rest: Vec<&str> = parts.collect();
            if !rest.is_empty()
                && rest
                    .iter()
                    .all(|p| p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))
            {
                return cleaned.replace('.', "").parse::<u64>().ok();
            }
        }
    }
    parse_u64_safe(&cleaned)
}
