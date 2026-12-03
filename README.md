# Adaptive Underworld Recon Array (A.U.R.A.)

> [!IMPORTANT]
> **Standard Edition (Native Rust — No AI / No LLM)**  
> **Adaptive Underworld Recon Array (A.U.R.A.)** is the **same goal application** as the Python/AI-enhanced companion repository ([A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool)), built in native **Rust** (`eframe`/`egui`) as the **base standard edition** with **all AI features, local LLM models, OCR pipelines, and AI tabs completely removed**. Every core tactical, mapping, wormhole, industrial, Dogma fitting, XMPP, and Mumble VOIP capability is preserved in a single, fast, deterministic executable.

**v1.0.0** — unofficial New Eden all-in-one tactical companion. Designed with a 100% **No-ESI, No-AI, offline-first** architecture: A.U.R.A. operates with local log tailing, clipboard parsing, and embedded offline SDE Dogma & market datasets, with optional opt-in TLS network connectivity for Alliance XMPP communications and Mumble voice comms. No cloud telemetry. Zero ESI calls. Zero AI/LLM dependencies.

**EVE Online**, the **EVE logo**, and related marks are trademarks of **Fenris Creations** (FC Games / formerly CCP Games / CCP hf). All rights are reserved worldwide. All other trademarks are the property of their respective owners. EVE Online, the EVE logo, and all associated logos, designs, artwork, screenshots, character models, hulls, storylines, world lore, and game mechanics are the intellectual property of Fenris Creations.

A.U.R.A. is an unofficial, community-developed, fan-made tactical companion. It is **not** affiliated with, endorsed by, sponsored by, or operated in partnership with **Fenris Creations**, **FC Games**, or their affiliates.

---

Looking for the Python edition with the optional local **Microsoft Phi-4 Mini** EVE Online AI copilot? See [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool).

---

## Why a Rust Version Exists

This project has been in private development since August 2026 alongside the alpha stages of the Python version. It was purposely held back from public testing until it approached the base features of the Python version, while being teased alongside it. Rust is a new language for me, so it took extra time to get comfortable with it and build things properly.

This is a combined learning and passion project. The goal was to build a tool people can use without relying on as many imported libraries or external dependencies as the Python version. While the Python version works well and is effective, I am unsure how well I can maintain and keep up with all of those Python libraries over the long term. Taking a much more in house approach with a limited set of Rust crates made the project easier to maintain and gave me a real way to learn the language.

I chose not to include AI in this version of the tool. Depending on community reception during the beta stages, this Rust version may eventually be ported over to replace the Python version for a full release. Base feature parity with the Python version is now in place. From here, we will see which version the community adopts primarily, and that will guide where the main focus goes next.

---

## Tabs / Features

A.U.R.A. Standard Edition organizes its tactical suite into **ten** specialized desktop tabs:

1. **Live Intel Radar** — Real-time chat log tailer (UTF-16/UTF-8 safe, Local prioritized) featuring heuristic threat classification (`CLEAR` to `CRITICAL`), hop-range proximity alerts, 15-minute TTL expiration, and full **Radar Options** (channel filter modes, custom channel keywords, multibox client limit, character tracker, jump range, in-range-only filter, hide `CLR`, and desktop threat alerts).
2. **Combat Threat HUD** — Real-time combat telemetry tailing active gamelogs: rolling 10s/30s/60s incoming and outgoing DPS, 4-tier incoming damage profiles (EM, Thermal, Kinetic, Explosive), active hostile tackle & EWAR tracking, and live combat event stream.
3. **D-Scan** — Dedicated Directional Scan analyzer with automatic ship class grouping (`Class : Count : Specific Ships xQty`), on-grid proximity count, snapshot diffing (`DScanSnapshotDiff`), and one-click breakdown copy.
4. **Composition** — Friendly fleet composition vs. hostile grid analyzer. Includes multi-role breakdowns (Mainline DPS, Logistics, Strategic Cruisers, Interdictors/Tackle, T2 Recons/EWAR, Covert Ops, Capitals) with friendly/enemy deltas and local engagement heuristics.
5. **Map** — Interactive 2D stargate bubble graph centered on your current solar system, complete with active intel threat overlays, BFS/Dijkstra route planning (`Shortest`, `Safer`, `Highsec`), and custom system avoidance.
6. **Anokis** — Wormhole chain mapping for Anoikis J-space: interactive topology table, system class badges (`C1`–`C6`, Thera, K-space), mass/lifetime decay tracking, static exit resolution, environmental weather multipliers (Wolf-Rayet, Pulsar, Magnetar, etc.), cosmic signature management via EVE probe scanner clipboard ingestion, and JSON save/load.
7. **Utilities** — Industrial & tactical multi-suite:
   - *Cargo & Loot Valuation*: Offline inventory appraisal ($m^3$, ISK value, hauler sizing).
   - *Reprocessing & Refining*: Exact-first ore refining yields (48 ores including enhanced null-sec/WH & compressed variants) with station/citadel tax adjustments.
   - *Survey Scan & Mining Ledger*: Rock depletion planner and laser cycle throughput ($m^3$/hr).
   - *Killmail Importer & EFT Exporter*: Kill report analysis with one-click export to the Fitting tab.
   - *Planetary Industry (PI)*: P0–P4 commodity production trees and POCO customs export/import tax.
   - *Item & Price Index*: Searchable offline SDE baseline prices.
8. **Fitting** — 3-column Fitting Lab and EFT import/export with visual `HIGH`/`MED`/`LOW`/`RIG` slot racks, 604 canonical Dogma modules, stacking penalties, Shield/Armor/Hull bars & 4×3 resist matrix, omni EHP, capacitor stability simulation, align time, drone bay DPS, pirate implants, J-space weather, and hardpoint/single-module constraint checks.
9. **XMPP** — Alliance tactical messaging and broadcast ping receiver over mandatory TLS (`STARTTLS` on port `5222` or explicit **Direct TLS** on port `5223`). Features MUC broadcast channels, ping urgency classification (`CTA`, `STRATOP`, `FORMUP`, `INTEL`, `NORMAL`), roster DMs, and nested Carbons/MAM framing.
   * *Security Notice:* XMPP credentials exist strictly in volatile memory for the active session, are zeroized on disconnect, and are **never saved to disk or configuration files**.
10. **VOIP** — Built-in Mumble client for alliance voice comms over TLS (`native-tls`) with protobuf control framing, channel tree with double-click join, hold-to-talk PTT, server-synced mute/deafen, microphone/speaker device selection with live mic level meter (`cpal`), and channel text chat.
    * *Security Notice:* Mumble credentials are ephemeral — volatile memory only, wiped on disconnect, **never saved to disk**. Self-signed community servers require an explicit per-session opt-in.

User operations: [USER_GUIDE.md](USER_GUIDE.md). Code internals & architecture: [DEVELOPER.md](DEVELOPER.md). Security & privacy policy: [SECURITY.md](SECURITY.md). Legal terms & disclaimers: [LEGAL.md](LEGAL.md). Release notes: [CHANGELOG.md](CHANGELOG.md).

---

## Screenshots

Operations captions live in [USER_GUIDE.md](USER_GUIDE.md). Tab order matches the **Standard Edition** native Rust desktop application (10 tabs, zero AI):

<table>
<tr>
<td align="center"><b>Live Intel Radar</b><br><img src="docs/assets/live-intel-radar.png" alt="Live Intel Radar" width="420"></td>
<td align="center"><b>Combat Threat HUD</b><br><img src="docs/assets/combat-hud.png" alt="Combat Threat HUD" width="420"></td>
</tr>
<tr>
<td align="center"><b>D-Scan</b><br><img src="docs/assets/dscan-tool.png" alt="D-Scan" width="420"></td>
<td align="center"><b>Composition</b><br><img src="docs/assets/comp-tool.png" alt="Composition" width="420"></td>
</tr>
<tr>
<td align="center"><b>Map</b><br><img src="docs/assets/map-tool.png" alt="Map" width="420"></td>
<td align="center"><b>Anokis</b><br><img src="docs/assets/wh-tool.png" alt="Anokis" width="420"></td>
</tr>
<tr>
<td align="center"><b>Utilities</b><br><img src="docs/assets/utilities-tool.png" alt="Utilities" width="420"></td>
<td align="center"><b>Fitting</b><br><img src="docs/assets/fitting-tool.png" alt="Fitting" width="420"></td>
</tr>
<tr>
<td align="center"><b>XMPP</b><br><img src="docs/assets/xmpp-tool.png" alt="XMPP" width="420"></td>
<td align="center"><b>VOIP</b><br><img src="docs/assets/voip-tool.png" alt="VOIP" width="420"></td>
</tr>
</table>

---

## Offline-First Architecture

A.U.R.A. Standard Edition is engineered so that it **can be used as an offline-only app**:
* **Pure Deterministic Local Compute:** Zero AI models, zero remote APIs, zero cloud telemetry. All parsers, Dogma math, stargate routing, and appraisals execute natively in Rust.
* **Embedded Offline SDE Database:** Solar systems, stargates, ship hulls, 604 Dogma modules, market baselines, PI trees, and wormhole phenomena are embedded directly into the binary from `data/*.json`.
* **Passive Local Log Tailing:** Intel and combat feeds read standard client text logs directly from disk (with symlink safety and incremental UTF-16/UTF-8 decoding).
* **Opt-In External Connectivity:** Outbound network connections are strictly opt-in and restricted to user-configured Alliance XMPP servers and Mumble voice servers over TLS.

---

## Building & Running A.U.R.A.

Requires **Rust 1.85+** (Edition 2024):

```bash
git clone https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array.git
cd Adaptive-Underworld-Recon-Array/Adaptive-Underworld-Recon-Array

# Run unit tests
cargo test

# Build and launch the native desktop application
cargo run --release
```

On Windows, the compiled binary (`Adaptive-Underworld-Recon-Array/target/release/aura.exe`) is completely self-contained with all SDE data, Orbitron display font, and brand icon embedded.

---

## Credits & Attributions

Full attributions: [CREDITS.md](CREDITS.md) and the **Credits** modal in the application.

Inspired by [RIFT](https://riftforeve.online), [PYFA](https://github.com/pyfa-org/Pyfa), [dscan.info](https://dscan.info), [Tripwire](https://tripwire.eve-apps.com), [Pathfinder](https://www.pathfinder-w.space), and [Wanderer](https://github.com/the-wanderer-project). Map data from [Fuzzwork](https://www.fuzzwork.co.uk). XMPP protocol specifications by the XMPP Standards Foundation (XSF). Mumble protocol specifications by the Mumble Project. EVE Online is intellectual property of Fenris Creations / CCP Games.

---

## License

Adaptive Underworld Recon Array (A.U.R.A.) is free and open-source software distributed under the terms of the **[GNU Affero General Public License Version 3 (AGPL-3.0)](LICENSE)**.
