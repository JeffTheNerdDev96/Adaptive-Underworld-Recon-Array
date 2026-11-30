# Security & Operational Privacy Policy

## Supported Versions

| Version | Supported | Status / Notes | Runtime | Architecture |
| :--- | :--- | :--- | :--- | :--- |
| **`v1.0.x` (Standard Edition)** | **Yes** | **Active Standard Edition (Native Rust — Base Software, Zero AI)** — 100% No-ESI 10-tab offline-first tactical suite with embedded 2026 SDE data | Native Rust | 64-bit |
| **[A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool)** | **Yes** | **Companion Python/AI Edition (`v1.0-beta`)** — Python 3.12 / PyQt6 edition with local Microsoft Phi-4 Mini copilot | Python 3.12+ | 64-bit AMD64 |

---

## Threat Model & Security Posture

A.U.R.A. Standard Edition is engineered with an **offline-first** architecture and **can be used as an offline-only app**. There are no listening server sockets, no remote telemetry beacons, zero ESI calls, and zero AI/LLM dependencies. Untrusted input surfaces include:

- Capsuleer chat and paste dialogs (D-Scan, Probe Scanner, Killmails, Cargo, EFT fittings)
- EVE Online chat/gamelog files written to disk (third-party player inputs)
- Out-of-game XMPP broadcast streams (when explicitly connected by user)
- Out-of-game Mumble voice traffic and channel text (when explicitly connected by user)

### What We Mitigate

| Risk | Mitigation |
|---|---|
| **XMPP Credential Theft / Exposure** | **Zero Disk Persistence:** Passwords and session tokens exist strictly in volatile RAM for the active connection and are explicitly zeroized on disconnect. Never saved to `aura_config.json` or logs (JIDs are redacted from auth errors). |
| **XMPP Network Interception & Spoofing** | Mandatory TLS encryption (`STARTTLS` on port `5222` or explicit **Direct TLS** on port `5223` via `native-tls` / OS root store); SASL `PLAIN` never runs without TLS. RFC 6121 §2.1.6 sender validation blocks spoofed IQ `set` roster pushes, and `<!DOCTYPE`/`<!ENTITY` stanzas are rejected prior to parsing. |
| **XMPP Stream Framing & DoS** | Incoming XML buffer is capped (64 KiB) with depth-counted `<message>` stanza extraction so nested Carbons/MAM stanzas parse safely. |
| **VOIP (Mumble) Credential Theft / Exposure** | **Zero Disk Persistence:** Mumble passwords live strictly in volatile RAM and are explicitly zeroized on disconnect. Never written to disk or config files. |
| **VOIP Network Interception** | Mandatory TLS via `native-tls` with default OS certificate verification. "Allow Self-Signed TLS" is an explicit per-session opt-in checkbox. |
| **HTML / Rich-Text Injection** | `egui` renders all untrusted chat, XMPP, Mumble, intel, and map strings as plain text — zero HTML/DOM interpretation surface. |
| **Intel Location Spoofing & Clear Negation** | `parse_location_line()` ignores player chat lines (`speaker >` unless `EVE System`) so Local chat cannot spoof pilot location; negated clears (`not clear`, `unsafe`) and explicit hostile indicators override `CLEAR`. |
| **Log Symlink Escape & Memory Exhaustion** | `is_safe_log_file()` rejects symlinks and non-regular files for Chatlogs and Gamelogs; `IncrementalLogDecoder` preserves split multi-byte UTF-8 sequences and caps partial-line buffers at 64 KiB; `active_threats` is bounded to 200 entries; EFT imports are capped at 1 MiB. |

### What We Cannot Fully Prevent

- **Social engineering** via fake intel in EVE chat or fake XMPP broadcast pings — pilots must independently verify standings and orders before executing fleet actions.

---

## Reporting a Vulnerability

Please report security concerns through the [GitHub Issues](https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array/issues) page. For sensitive reports, describe the issue in general terms and request private follow-up.

---

## Manual Verification Checklist

1. Paste `<div>fake alert</div>` in XMPP or VOIP compose — renders as literal plain text.
2. Establish an XMPP or Mumble connection, disconnect, and inspect `aura_config.json` — verify zero passwords or tokens are stored on disk.
3. Place a symlink inside your Chatlogs or Gamelogs folder — verify `is_safe_log_file()` skips it.
4. Paste `[ 2026.11.30 12:00:00 ] Troll > Channel changed to Local : Amarr` — verify pilot location does not change.
