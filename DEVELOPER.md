# A.U.R.A. — Developer Guide

**Adaptive Underworld Recon Array (A.U.R.A.)** is your all-in-one EVE Online tool. This repository is the **standard edition**: the base native Rust (`eframe`/`egui`), offline-first tactical companion with zero ESI calls and no extra AI enhancements or local models. It is the same project as the Python/PyQt6 edition ([A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool)), built in Rust with all AI/LLM subsystems, dependencies, and UI tabs removed.

## Architecture Overview

```text
Adaptive-Underworld-Recon-Array/
├── Cargo.toml               # Crate manifest & dependencies
├── assets/                  # Embedded Orbitron font & Angel Cartel brand icons
├── data/                    # Embedded offline SDE JSON datasets
└── src/
    ├── main.rs              # Native eframe/egui entrypoint & embedded app icon
    ├── tests.rs             # Regression & subsystem unit test suite
    ├── core/
    │   ├── version.rs       # App constants & upstream references
    │   ├── config.rs        # Persistent JSON settings (never stores credentials)
    │   ├── events.rs        # Cross-tab typed EventBus (zero AI events)
    │   ├── input_safety.rs  # Stateful UTF-8/UTF-16LE/BE incremental log decoder
    │   └── eve_data.rs      # Embedded offline SDE loader for data/*.json
    ├── subsystems/
    │   ├── intel.rs         # Chatlog tailer, LocationTracker, multi-word parser, TTL
    │   ├── combat.rs        # Gamelog tailer, rolling DPS, 4-tier damage profile, EWAR
    │   ├── dscan.rs         # D-Scan parser, class grouping, snapshot diffing
    │   ├── fleet_comp.rs    # Fleet role classification & matchup heuristics
    │   ├── map.rs           # Stargate graph, Dijkstra/BFS router, force layout
    │   ├── wormhole.rs      # Anokis chain tree, weather effects, probe ingestion
    │   ├── utilities.rs     # Appraisal, reprocessing, survey, killmail, PI
    │   ├── fitting.rs       # EFT parser & EVE Dogma mathematical engine
    │   ├── xmpp_chat.rs     # RFC 6120 STARTTLS/Direct TLS XMPP client & ping classifier
    │   └── voip_mumble.rs   # Mumble TLS protobuf client & cpal audio monitor
    └── ui/
        ├── theme.rs         # Angel Cartel palette & Orbitron display font
        ├── app.rs           # Main shell with 10 canonical tabs & modals
        └── tabs/            # Dedicated UI module per tab (10 tabs)
```

## Embedded Offline Data (`Adaptive-Underworld-Recon-Array/data/`)

All 6 SDE datasets (`eve_map.json`, `ships.json`, `modules.json`, `market.json`, `pi.json`, `wormhole.json`) are embedded at compile time via `include_str!`, producing a single self-contained native binary.

## Running Tests & Builds

```bash
cd Adaptive-Underworld-Recon-Array
cargo test
cargo build --release
```
