# Security and Privacy

## Supported Versions

| Version | Supported | Edition | Runtime | Architecture |
| :--- | :--- | :--- | :--- | :--- |
| `1.0.0-beta-2` | Yes | Standard Edition (Rust, no AI) | Native | 64-bit |
| `1.0.0-beta` | No (superseded by `1.0.0-beta-2`) | Standard Edition (Rust, no AI) | Native | 64-bit |
| [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) | Yes | Python edition with the AI copilot | Python 3.12+ | 64-bit |

---

## Summary

- The Standard Edition works offline.
- It makes no ESI calls, sends no telemetry, and contains no AI or LLM code.
- It opens no listening sockets.
- A.U.R.A. connects to XMPP and Mumble servers you choose. XMPP can retry a dropped connection. Both clients use TLS for authentication and messages.
- It does not inject into the EVE client, read game memory, or send input.

---

## Untrusted Input

Treat these sources as untrusted:

- Text pasted into the app: D-Scan, probe scanner output, killmails, cargo, fittings, and gamelog lines.
- EVE chat logs and gamelogs. The game client writes these files, which can include text from other players.
- XMPP messages and broadcast pings from other users.
- Mumble voice audio and text chat from other users.

---

## Controls

| Risk | Control |
| :--- | :--- |
| XMPP and Mumble credential exposure | The app does not save passwords or tokens to settings. The connection worker overwrites its password and Mumble token strings when it exits. Diagnostic messages go through a redaction filter. |
| XMPP interception | The SASL PLAIN login runs only after TLS is established. STARTTLS defaults to port 5222; Direct TLS defaults to port 5223. In STARTTLS mode, the app stops if the server does not offer STARTTLS. |
| XMPP spoofed roster updates | A roster push is accepted only if its `from` address is empty or is your own address (RFC 6121 §2.1.6). |
| XML attacks | The XML parser rejects `<!DOCTYPE` and `<!ENTITY` declarations, so external entities and entity expansion are not processed. Incomplete stanzas are capped at 256 KiB. XML nesting is capped at 32 levels. The handshake buffer is capped at 256 KiB, and the session buffer at 1 MiB. |
| XMPP and Mumble server certificates | Both clients validate certificate trust by default. **Allow Self-Signed TLS** disables certificate trust validation for connections made while the box is checked. The option is not saved to disk. |
| Mumble frame abuse | Mumble frames are capped at 2 MiB. Per-speaker audio queues are capped at 200 ms. |
| HTML or script injection | The UI draws all text as plain text. It does not render HTML. |
| Clickable links | XMPP broadcast PAP links and Mumble channel URLs open in the default browser when clicked. |
| TeamSpeak join links | The VOIP tab builds a join URL from the host, port, and optional channel and hands it to the OS. It does not connect to TeamSpeak or include passwords or tokens. |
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
- **Opens TeamSpeak join links** in the installed TeamSpeak client only when you click **Open in TeamSpeak...** in the VOIP tab. A.U.R.A. does not connect to TeamSpeak, does not include passwords or tokens in the link, and does not store server credentials.

---

## Not Covered

- Fake intel in EVE chat, or fake pings in XMPP. Verify standings and orders before you act on them.
- Temporary copies made while building login messages are not covered by the worker's credential overwrite.
- A compromised computer. Any program running as your user can read files and memory.
- A malicious or compromised XMPP or Mumble server. Only connect to servers you trust.
- The TeamSpeak client itself. A.U.R.A. only hands it a join link; review TeamSpeak's own security and update the client separately.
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
