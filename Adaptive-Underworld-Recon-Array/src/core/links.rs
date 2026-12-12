// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// External application deep links (TeamSpeak join URLs and Discord launch links).

//! Builds external application links, including TeamSpeak join URLs and
//! Discord launch links.

/// Deep link that opens the Discord desktop client on its home view.
pub const DISCORD_LAUNCH_URL: &str = "discord://-/";

/// TeamSpeak URI scheme to target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TeamspeakScheme {
    /// TeamSpeak 3 (`ts3server://`).
    #[default]
    Ts3,
    /// TeamSpeak 6 (`tsserver://`).
    Ts6,
    /// Generic TeamSpeak scheme (`teamspeak://`).
    Generic,
}

impl TeamspeakScheme {
    /// All supported TeamSpeak schemes in UI display order.
    pub const ALL: [TeamspeakScheme; 3] = [
        TeamspeakScheme::Ts3,
        TeamspeakScheme::Ts6,
        TeamspeakScheme::Generic,
    ];

    /// Human-readable label for the scheme selector.
    pub fn label(self) -> &'static str {
        match self {
            TeamspeakScheme::Ts3 => "TeamSpeak 3 (ts3server://)",
            TeamspeakScheme::Ts6 => "TeamSpeak 6 (tsserver://)",
            TeamspeakScheme::Generic => "Generic (teamspeak://)",
        }
    }

    /// URI scheme prefix, including `://`.
    fn prefix(self) -> &'static str {
        match self {
            TeamspeakScheme::Ts3 => "ts3server://",
            TeamspeakScheme::Ts6 => "tsserver://",
            TeamspeakScheme::Generic => "teamspeak://",
        }
    }
}

/// Builds a TeamSpeak join URL from a server host, port, and optional channel.
///
/// `host` may include a scheme prefix and/or a trailing `:port`; the parsed port
/// overrides `port`. `channel` is treated as a channel ID when it is all digits,
/// otherwise as a channel name.
pub fn build_teamspeak_url(
    scheme: TeamspeakScheme,
    host: &str,
    port: u16,
    channel: &str,
) -> Result<String, &'static str> {
    let (host, embedded_port) = normalize_host(host)?;
    let port = embedded_port.unwrap_or(port);
    if port == 0 {
        return Err("Port must be between 1 and 65535.");
    }

    let mut url = format!("{}{}?port={}", scheme.prefix(), host, port);
    let channel = channel.trim();
    if !channel.is_empty() {
        if channel.chars().all(|c| c.is_ascii_digit()) {
            url.push_str("&cid=");
            url.push_str(channel);
        } else {
            url.push_str("&channel=");
            url.push_str(&percent_encode(channel));
        }
    }
    Ok(url)
}

/// Normalizes a TeamSpeak host, stripping a scheme prefix, trailing slash, and
/// an optional embedded `:port`. Returns the host and any parsed port.
fn normalize_host(host: &str) -> Result<(String, Option<u16>), &'static str> {
    let mut host = host.trim();
    let lower = host.to_ascii_lowercase();
    for prefix in ["ts3server://", "tsserver://", "teamspeak://"] {
        if lower.starts_with(prefix) {
            host = &host[prefix.len()..];
            break;
        }
    }
    let host = host.trim_end_matches('/');
    if host.is_empty() {
        return Err("Enter a TeamSpeak server address.");
    }
    if host
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '&' | '#' | '@'))
    {
        return Err("Server address contains invalid characters.");
    }

    if let Some(rest) = host.strip_prefix('[') {
        let Some((addr, after)) = rest.split_once(']') else {
            return Err("Server address contains an unclosed IPv6 bracket.");
        };
        if addr.is_empty() || addr.contains('[') || !addr.contains(':') {
            return Err("Server address contains an invalid IPv6 address.");
        }
        let bracketed = format!("[{}]", addr);
        if after.is_empty() {
            return Ok((bracketed, None));
        }
        let Some(port_str) = after.strip_prefix(':') else {
            return Err("Server address contains invalid characters.");
        };
        return Ok((bracketed, Some(parse_port(port_str)?)));
    }
    if host.contains('[') || host.contains(']') {
        return Err("Server address contains invalid characters.");
    }

    // Split a single trailing `:port` (for example `ts.example.com:9987`).
    // Multiple colons indicate a bare IPv6 literal, which is bracketed for URI validity.
    let colon_count = host.matches(':').count();
    if colon_count == 1
        && let Some((name, port_str)) = host.rsplit_once(':')
    {
        if name.is_empty() {
            return Err("Server address contains an invalid port.");
        }
        return Ok((name.to_string(), Some(parse_port(port_str)?)));
    }
    if colon_count > 1 {
        return Ok((format!("[{}]", host), None));
    }

    Ok((host.to_string(), None))
}

/// Parses a non-zero TCP/UDP port number string.
fn parse_port(port_str: &str) -> Result<u16, &'static str> {
    if port_str.is_empty() || !port_str.chars().all(|c| c.is_ascii_digit()) {
        return Err("Server address contains an invalid port.");
    }
    let parsed = port_str
        .parse::<u16>()
        .map_err(|_| "Port must be between 1 and 65535.")?;
    if parsed == 0 {
        return Err("Port must be between 1 and 65535.");
    }
    Ok(parsed)
}

/// Percent-encodes a TeamSpeak channel name using RFC 3986 unreserved characters.
fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0F) as usize] as char);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_minimal_ts3_url() {
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "ts.example.com", 9987, ""),
            Ok("ts3server://ts.example.com?port=9987".to_string())
        );
    }

    #[test]
    fn supports_each_scheme() {
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "ts.example.com", 9987, ""),
            Ok("ts3server://ts.example.com?port=9987".to_string())
        );
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Ts6, "ts.example.com", 9987, ""),
            Ok("tsserver://ts.example.com?port=9987".to_string())
        );
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Generic, "ts.example.com", 9987, ""),
            Ok("teamspeak://ts.example.com?port=9987".to_string())
        );
    }

    #[test]
    fn encodes_channel_names() {
        assert_eq!(
            build_teamspeak_url(
                TeamspeakScheme::Ts3,
                "ts.example.com",
                9987,
                "Fleet 1 / Alpha"
            ),
            Ok("ts3server://ts.example.com?port=9987&channel=Fleet%201%20%2F%20Alpha".to_string())
        );
    }

    #[test]
    fn treats_numeric_channel_as_id() {
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "ts.example.com", 9987, "42"),
            Ok("ts3server://ts.example.com?port=9987&cid=42".to_string())
        );
    }

    #[test]
    fn strips_scheme_and_embedded_port() {
        assert_eq!(
            build_teamspeak_url(
                TeamspeakScheme::Ts3,
                "ts3server://ts.example.com:10427/",
                9987,
                ""
            ),
            Ok("ts3server://ts.example.com?port=10427".to_string())
        );
    }

    #[test]
    fn rejects_empty_and_invalid_hosts() {
        assert!(build_teamspeak_url(TeamspeakScheme::Ts3, "   ", 9987, "").is_err());
        assert!(build_teamspeak_url(TeamspeakScheme::Ts3, "bad host", 9987, "").is_err());
        assert!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "ts.example.com/path", 9987, "").is_err()
        );
        assert!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "user@ts.example.com", 9987, "").is_err()
        );
        assert!(build_teamspeak_url(TeamspeakScheme::Ts3, "ts.example.com\0", 9987, "").is_err());
        assert!(build_teamspeak_url(TeamspeakScheme::Ts3, "[::1", 9987, "").is_err());
        assert!(build_teamspeak_url(TeamspeakScheme::Ts3, "[]", 9987, "").is_err());
        assert!(build_teamspeak_url(TeamspeakScheme::Ts3, "[::1]:abc", 9987, "").is_err());
    }

    #[test]
    fn supports_ipv6_hosts_with_and_without_brackets_or_port() {
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "::1", 9987, ""),
            Ok("ts3server://[::1]?port=9987".to_string())
        );
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "[2001:db8::1]", 9987, ""),
            Ok("ts3server://[2001:db8::1]?port=9987".to_string())
        );
        assert_eq!(
            build_teamspeak_url(TeamspeakScheme::Ts3, "[2001:db8::1]:10427", 9987, ""),
            Ok("ts3server://[2001:db8::1]?port=10427".to_string())
        );
    }

    #[test]
    fn rejects_zero_port() {
        assert!(build_teamspeak_url(TeamspeakScheme::Ts3, "ts.example.com", 0, "").is_err());
    }

    #[test]
    fn discord_launch_url_opens_discord_home() {
        assert_eq!(DISCORD_LAUNCH_URL, "discord://-/");
    }
}
