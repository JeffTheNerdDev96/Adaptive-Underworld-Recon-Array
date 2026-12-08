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
        self.encoding = LogEncoding::Unknown;
        self.pending_bytes.clear();
        self.partial_line.clear();
    }

    /// Feed a newly read chunk of bytes and return all complete decoded lines.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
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

        let decoded = match self.encoding {
            LogEncoding::Utf16Le => {
                let even_len = self.pending_bytes.len() & !1;
                if even_len == 0 {
                    String::new()
                } else {
                    let units: Vec<u16> = self.pending_bytes[..even_len]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    self.pending_bytes.drain(0..even_len);
                    String::from_utf16_lossy(&units)
                }
            }
            LogEncoding::Utf16Be => {
                let even_len = self.pending_bytes.len() & !1;
                if even_len == 0 {
                    String::new()
                } else {
                    let units: Vec<u16> = self.pending_bytes[..even_len]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    self.pending_bytes.drain(0..even_len);
                    String::from_utf16_lossy(&units)
                }
            }
            LogEncoding::Utf8 | LogEncoding::Unknown => {
                // Preserve incomplete trailing multi-byte UTF-8 sequence across chunk boundaries
                let complete_len = complete_utf8_prefix_len(&self.pending_bytes);
                if complete_len == 0 {
                    String::new()
                } else {
                    let s =
                        String::from_utf8_lossy(&self.pending_bytes[..complete_len]).into_owned();
                    self.pending_bytes.drain(0..complete_len);
                    s
                }
            }
        };

        if decoded.is_empty() {
            return Vec::new();
        }

        // Strip stray NULs and BOMs
        let clean = decoded.replace(['\0', '\u{feff}'], "");
        self.partial_line.push_str(&clean);

        // Cap partial line buffer at 64 KiB to prevent unbounded memory growth on malformed logs
        const MAX_PARTIAL_BYTES: usize = 65_536;
        if self.partial_line.len() > MAX_PARTIAL_BYTES {
            let cut = self.partial_line.len() - MAX_PARTIAL_BYTES;
            let safe_cut = self
                .partial_line
                .char_indices()
                .map(|(i, _)| i)
                .find(|&i| i >= cut)
                .unwrap_or(self.partial_line.len());
            self.partial_line.drain(..safe_cut);
        }

        let mut lines = Vec::new();
        while let Some(pos) = self.partial_line.find('\n') {
            let mut line: String = self.partial_line.drain(..=pos).collect();
            while line.ends_with('\n') || line.ends_with('\r') {
                line.pop();
            }
            lines.push(line);
        }
        lines
    }

    /// Flush any remaining partial line at EOF (for batch/file reads).
    pub fn flush(&mut self) -> Option<String> {
        if self.partial_line.is_empty() {
            None
        } else {
            let line = std::mem::take(&mut self.partial_line);
            Some(line.trim_end_matches(['\r', '\n']).to_string())
        }
    }
}

pub fn clamp_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        text.chars().take(max_chars).collect()
    }
}

pub fn strip_control_chars(text: &str) -> String {
    text.chars()
        .filter(|&c| !c.is_control() || c == '\t' || c == '\n')
        .collect()
}

/// Safely parse locale-formatted numbers (commas, spaces, NBSP, narrow NBSP).
pub fn parse_float_safe(raw: &str) -> Option<f64> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{00a0}' | '\u{202f}' | '\t'))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    // Handle thousands commas vs decimal comma
    let normalized = if cleaned.contains(',') && cleaned.contains('.') {
        cleaned.replace(',', "")
    } else if cleaned.matches(',').count() == 1 {
        let parts: Vec<&str> = cleaned.split(',').collect();
        if parts.len() == 2 && parts[1].len() == 3 {
            cleaned.replace(',', "")
        } else {
            cleaned.replace(',', ".")
        }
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

/// Inspect the beginning of an open EVE log file to detect its encoding (UTF-16LE/BE or UTF-8)
/// and align a desired seek offset to an even byte boundary when the file is UTF-16.
pub fn detect_file_encoding_and_align(
    file: &mut std::fs::File,
    target_offset: u64,
) -> (LogEncoding, u64) {
    use std::io::{Read, Seek, SeekFrom};

    let mut hdr = [0u8; 64];
    let _ = file.seek(SeekFrom::Start(0));
    let n = file.read(&mut hdr).unwrap_or(0);
    let slice = &hdr[..n];

    let enc = if slice.len() >= 2 && slice[0] == 0xFF && slice[1] == 0xFE {
        LogEncoding::Utf16Le
    } else if slice.len() >= 2 && slice[0] == 0xFE && slice[1] == 0xFF {
        LogEncoding::Utf16Be
    } else if slice.len() >= 3 && slice[0] == 0xEF && slice[1] == 0xBB && slice[2] == 0xBF {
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
            // Preserve 2-byte UTF-16 code-unit alignment; skip 2-byte BOM if offset == 0
            let even = target_offset & !1;
            if even < 2 && slice.len() >= 2 && (slice[0] == 0xFF || slice[0] == 0xFE) {
                2
            } else {
                even
            }
        }
        LogEncoding::Utf8 | LogEncoding::Unknown => target_offset,
    };

    (enc, aligned)
}

pub fn parse_u64_safe(raw: &str) -> Option<u64> {
    parse_float_safe(raw).map(|v| v.max(0.0).round() as u64)
}

/// Parse whole-integer quantities where a single dot followed by 3 digits
/// (e.g. European locale "1.200 units" or "1.500 m") is a thousands separator.
pub fn parse_int_eu_safe(raw: &str) -> Option<u64> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{00a0}' | '\u{202f}' | '\t'))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.contains('.') && !cleaned.contains(',') {
        let parts: Vec<&str> = cleaned.split('.').collect();
        if parts.len() >= 2
            && parts[1..]
                .iter()
                .all(|p| p.len() == 3 && p.chars().all(|c| c.is_ascii_digit()))
        {
            return cleaned.replace('.', "").parse::<u64>().ok();
        }
    }
    parse_u64_safe(&cleaned)
}
