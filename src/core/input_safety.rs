// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Input sanitization, safe numeric parsing, and stateful incremental UTF-8 /
// UTF-16LE / UTF-16BE log stream decoding (fixes BUG-PARSER-01/02/03).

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

    /// Feed a newly read chunk of bytes and return all complete decoded lines.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<String> {
        if chunk.is_empty() {
            return Vec::new();
        }
        self.pending_bytes.extend_from_slice(chunk);

        // Detect encoding on first non-trivial chunk
        if self.encoding == LogEncoding::Unknown {
            if self.pending_bytes.len() >= 2 && self.pending_bytes[0] == 0xFF && self.pending_bytes[1] == 0xFE {
                self.encoding = LogEncoding::Utf16Le;
                self.pending_bytes.drain(0..2);
            } else if self.pending_bytes.len() >= 2 && self.pending_bytes[0] == 0xFE && self.pending_bytes[1] == 0xFF {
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
                let odd_nulls = self.pending_bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
                let even_nulls = self.pending_bytes.iter().step_by(2).filter(|&&b| b == 0).count();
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
                        .chunks_exact(2)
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
                        .chunks_exact(2)
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    self.pending_bytes.drain(0..even_len);
                    String::from_utf16_lossy(&units)
                }
            }
            LogEncoding::Utf8 | LogEncoding::Unknown => {
                let s = String::from_utf8_lossy(&self.pending_bytes).into_owned();
                self.pending_bytes.clear();
                s
            }
        };

        if decoded.is_empty() {
            return Vec::new();
        }

        // Strip stray NULs and BOMs
        let clean = decoded.replace(['\0', '\u{feff}'], "");
        self.partial_line.push_str(&clean);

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

pub fn parse_u64_safe(raw: &str) -> Option<u64> {
    parse_float_safe(raw).map(|v| v.max(0.0).round() as u64)
}
