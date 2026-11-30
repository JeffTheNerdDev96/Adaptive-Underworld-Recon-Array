# Adaptive Underworld Recon Array (A.U.R.A.)

**v1.0.0** — **Adaptive Underworld Recon Array is your all-in-one EVE Online tool. This is the standard edition: an offline-first tactical companion with zero ESI calls and no AI or local models.**

> **Project Identity Notice:** This repository (`Adaptive-Underworld-Recon-Array`) is the **standard edition** of the A.U.R.A. project — built in native **Rust** (`eframe`/`egui`) with **all AI-based features, code, and tabs removed**. It is the same project as the separate Python/PyQt6 edition ([A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool)), simply written in Rust without any AI/LLM copilot features. Every tactical, mapping, fitting, industrial, XMPP, and Mumble VOIP feature is preserved.

Designed with a 100% **No-ESI, No-AI, offline-first** architecture: A.U.R.A. operates via local log tailing, clipboard parsing, and embedded offline SDE Dogma & market datasets, with optional opt-in TLS network connectivity for Alliance XMPP communications and Mumble voice comms. No cloud telemetry. Zero ESI calls. Zero AI/LLM runtimes or models.

**EVE Online**, the **EVE logo**, and related marks are trademarks of **Fenris Creations** (FC Games / formerly CCP Games / CCP hf). All rights are reserved worldwide. A.U.R.A. is an unofficial, community-developed, fan-made tactical companion and is **not** affiliated with, endorsed by, sponsored by, or operated in partnership with **Fenris Creations**, **FC Games**, or their affiliates.

---

## Edition Comparison (`Adaptive-Underworld-Recon-Array` vs. `A.U.R.A-eve-tool`)

| Aspect | Standard Edition (`Adaptive-Underworld-Recon-Array`) | Python / AI Edition (`A.U.R.A-eve-tool`) |
|---|---|---|
| **Language & UI** | Native Rust + `eframe`/`egui` (single self-contained executable) | Python 3.12 + PyQt6 |
| **AI / Local Models** | **None** — zero AI code, zero local models, zero AI tabs | Bundled Phi-4 Mini (`llama.cpp`), `A.U.R.A. Chat` tab, "Ask A.U.R.A." handovers, OCR/LLM ingestion |
| **Tactical Suite** | **All 10 core tactical, industrial, mapping, fitting, and comms tabs** with embedded offline SDE datasets and Angel Cartel HUD theme | Same 10 core tabs + 1 AI tab |
| **Startup & Footprint** | Fast native binary with embedded SDE JSON data | Python runtime + Qt6 + GGUF model |

---

## Tabs & Features (10 Specialized Desktop Tabs)

1. **Live Intel Radar** — Real-time EVE chatlog tailer (UTF-16/UTF-8 safe, Local channel prioritized) featuring heuristic threat classification (`CLEAR` to `CRITICAL`), multi-word solar system parsing, 15-minute TTL expiration, hop-range proximity alerts, and click-to-focus map integration.
2. **Combat & Threat HUD** — Real-time EVE gamelog tailer with rolling 10s/30s/60s incoming & outgoing DPS windows, 4-tier damage profiles (EM, Thermal, Kinetic, Explosive), active incoming hostile tackle & EWAR tracking, ship destruction & mining log parsing, and live event stream.
3. **D-Scan** — Directional Scanner clipboard analyzer with automatic ship class grouping (`Class : Count : Specific Ships xQty`), on-grid proximity count, and snapshot diffing (`DScanSnapshotDiff`) to track arriving/departing hostiles.
4. **Composition** — Friendly vs. hostile fleet composition analyzer with multi-role breakdowns (Mainline DPS, Logistics, Strategic Cruisers, Interdictors/Tackle, T2 Recons/EWAR, Covert Ops, Capitals) and local matchup heuristics.
5. **Map** — Interactive 2D stargate bubble graph centered on your current solar system, with force-directed layout, pan/zoom, active intel threat overlays, BFS/Dijkstra route planner (Shortest / Safer / Highsec-only), and custom system avoidance.
6. **Anokis** — Wormhole chain mapper for Anoikis J-Space: topology hierarchy, system class badges (`C1`–`C6`, Thera, K-Space), static exit resolution, mass & lifetime decay tracking, environmental weather multipliers (Wolf-Rayet, Pulsar, Magnetar, etc.), EVE probe scanner clipboard ingestion, and JSON save/load.
7. **Utilities** — Industrial & tactical multi-suite:
   - *Cargo & Loot Valuation*: Offline ISK appraisal, total volume ($m^3$), and hauler sizing.
   - *Reprocessing & Refining*: Exact-first ore refining yields (including compressed/enhanced variants) with station/citadel tax.
   - *Survey Scanner & Mining*: Rock depletion planner and laser cycle throughput ($m^3$/hr).
   - *Killmail Importer & EFT Exporter*: Kill report analysis with one-click export into the Fitting Lab.
   - *Planetary Industry (PI)*: P0–P4 commodity production trees and POCO customs export/import tax.
   - *Item & Market Index*: Searchable offline SDE baseline prices.
8. **Fitting** — Fitting Lab and EFT import/export with Dogma mathematical engine (EVE stacking penalties, Shield/Armor/Hull resists & omni EHP, capacitor stability & discharge time, align time, max velocity, weapon & drone bay DPS, pirate implants, combat boosters, J-Space weather, and hardpoint/single-module constraint checks).
9. **XMPP** — Alliance tactical messaging and broadcast ping receiver over mandatory TLS (`STARTTLS` via `native-tls`). Supports MUC rooms, direct messages, and ping urgency classification (`CTA`, `STRATOP`, `FORMUP`, `INTEL`, `NORMAL`).
   - *OPSEC Notice:* Credentials exist strictly in volatile memory, are zeroized on disconnect, and are **never saved to disk**.
10. **VOIP** — Built-in Mumble client over TLS (`native-tls`) with protobuf control framing, channel tree with double-click join, hold-to-talk PTT, server-synced mute/deafen, audio device selection & live microphone level meter (`cpal`), and channel text chat.
    - *OPSEC Notice:* Mumble credentials are volatile RAM only and wiped on disconnect. Self-signed servers require an explicit per-session opt-in checkbox.

---

## Building & Running from Source

Requires Rust (1.85+ / Edition 2024):

```bash
git clone https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array.git
cd Adaptive-Underworld-Recon-Array

# Run unit tests
cargo test

# Run the desktop application (release build recommended)
cargo run --release
```

The compiled executable (`target/release/aura.exe` on Windows, `target/release/aura` on Linux/macOS) embeds all offline SDE datasets, fonts, and brand assets directly into the binary.

---

## Documentation

- [USER_GUIDE.md](USER_GUIDE.md) — Operations guide for all 10 tabs
- [DEVELOPER.md](DEVELOPER.md) — Rust architecture, modules, and testing
- [SECURITY.md](SECURITY.md) — Offline-first OPSEC model and ephemeral credential policy
- [LEGAL.md](LEGAL.md) — Licensing, trademarks, and EVE Online fan-tool disclaimer
- [CREDITS.md](CREDITS.md) — Attributions and inspirations
- [CHANGELOG.md](CHANGELOG.md) — Release history

---

## License

Adaptive Underworld Recon Array (A.U.R.A.) is free and open-source software distributed under the **[GNU Affero General Public License Version 3 (AGPL-3.0)](LICENSE)**.
