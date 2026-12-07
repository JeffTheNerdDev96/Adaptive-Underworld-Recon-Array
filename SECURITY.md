# Security and Privacy

## Supported Versions

| Version | Supported | Edition | Runtime | Architecture |
| :--- | :--- | :--- | :--- | :--- |
| `1.0.0-beta` | Yes | Standard Edition (Rust, no AI) | Native | 64-bit |
| [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) | Yes | Python edition with the AI copilot | Python 3.12+ | 64-bit |

---

## Summary

- The Standard Edition works offline.
- It makes no ESI calls, sends no telemetry, and contains no AI or LLM code.
- It opens no listening sockets.
- The only outbound connections are the XMPP and Mumble servers you connect to yourself. Both use TLS.
- It does not inject into the EVE client, read game memory, or send input.

---

## Untrusted Input

Treat these sources as untrusted:

- Text pasted into the app: D-Scan, probe scanner output, killmails, cargo, fittings, and gamelog lines.
- EVE chat logs and gamelogs. Other players write to these files.
- XMPP messages and broadcast pings from other users.
- Mumble voice audio and text chat from other users.

---

## Controls

| Risk | Control |
| :--- | :--- |
| XMPP and Mumble credential exposure | Passwords and tokens are held in memory only for the active session. The password fields are emptied when you click Connect. The copy used by the session is overwritten with zeros when the session ends. They are never written to `aura_config.json`, logs, or the registry. JIDs are redacted in diagnostic output. |
| XMPP interception | Connections require TLS. STARTTLS runs on port 5222, or Direct TLS on port 5223. If the server does not offer STARTTLS, the connection fails and no login is sent. The SASL PLAIN login runs only after TLS is established. Certificates are checked against the operating system trust store. "Allow Self-Signed TLS" is off by default and applies to one session only. |
| XMPP spoofed roster updates | A roster push is accepted only if its `from` address is empty or is your own address (RFC 6121 §2.1.6). |
| XML attacks | The XML parser rejects `<!DOCTYPE` and `<!ENTITY` declarations, so external entities and entity expansion are not processed. Incomplete stanzas are capped at 256 KiB. XML nesting is capped at 32 levels. The handshake buffer is capped at 256 KiB, and the session buffer at 1 MiB. |
| Mumble interception | Connections require TLS through `native-tls`. "Allow Self-Signed TLS" is off by default and must be enabled for each session. |
| Mumble frame abuse | Mumble frames are capped at 2 MiB. Per-speaker audio queues are capped at 200 ms. |
| HTML or script injection | The UI draws all text as plain text. It does not render HTML. |
| Clickable links | URLs in chat are shown as links. Clicking one opens it in the default browser. The app does not load the URL itself. |
| Fake location from chat | Location updates come only from `EVE System` messages and gamelog jump messages. Lines from other players are ignored by `parse_location_line()`. |
| Negated or hostile intel | Phrases such as "not clear" and "unsafe" cannot produce a CLEAR result. Hostile indicators (ship names, cyno, bubble, counts above 1) take precedence. |
| Symlink and file-type attacks on logs | Chat logs and gamelogs must be regular files. Symbolic links and other file types are skipped. Files larger than 256 MiB are skipped. |
| Log containment | Log files must be inside the EVE logs directory after resolving the path. |
| Partial-line memory growth | Partial lines in log tailing are capped at 64 KiB. |
| Threat list growth | Active threats are capped at 200 systems. Each system keeps up to 200 reports. |
| Large paste input | EFT imports are capped at 1 MiB. |
| Crash log growth | `crash.log` rotates at 5 MiB. Rotated logs older than 3 days are removed at startup. |

---

## System Access

The app does the following outside its own files:

- **Reads the clipboard** when you click a paste button (**Paste Clipboard**, **Parse Scan**). It does not monitor the clipboard.
- **Polls one key.** When the VOIP tab is connected in push-to-talk mode, the app checks whether your chosen push-to-talk key is held, including while another window has focus. It checks only that key, and it does not record keystrokes. Choose `None (UI Button Only)` to turn this off.
- **Starts external programs on macOS and Linux** for notifications and clipboard reading: `osascript`, `pbpaste`, `notify-send`, and `wl-paste`, `xclip`, or `xsel`. On Windows it calls the Windows API directly. The notification text contains intel and XMPP message text.
- **Opens links in your browser** only when you click them.

---

## Not Covered

- Fake intel in EVE chat, or fake pings in XMPP. Verify standings and orders before you act on them.
- Copies of a password made while building the login message. Only the main password string is overwritten.
- A compromised computer. Any program running as your user can read files and memory.
- A malicious or compromised XMPP or Mumble server. Only connect to servers you trust.
- Mistakes in calculations. Fitting, route, and threat results are estimates. See [LEGAL.md](LEGAL.md).

---

## Reporting a Vulnerability

Report security issues through [GitHub Issues](https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array/issues). For a sensitive report, open an issue that describes the problem in general terms and ask for private follow-up. Do not post exploit details or credentials in a public issue.

---

## Manual Checks

1. Paste `<div>fake alert</div>` into the XMPP or VOIP message box. It should appear as plain text.
2. Connect to XMPP or Mumble, disconnect, and open `aura_config.json`. It should contain no passwords or tokens.
3. Place a symbolic link in the Chatlogs or Gamelogs folder. The app should skip it.
4. Add the line `[ 2026.11.30 12:00:00 ] Troll > Channel changed to Local : Amarr` to a Local chat log file in the Chatlogs folder. Your detected system should not change.
5. Click a link in XMPP or VOIP chat. It should open in your default browser.
