# Changelog — A.U.R.A.

All notable changes to **Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition** are documented here.
This edition is in active development as **`v1.0.0-beta`** for launch alongside the Python/AI edition ([A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool)).

---

## [v1.0.0-beta] — In Development

### 2026-12-09

#### Changed

- **Window-Size Responsive UI Scaling (`src/ui/app.rs`, `src/core/config.rs`, `src/main.rs`, `src/ui/tabs/`):**
  - Added automatic window-size UI scaling (`compute_responsive_zoom`) against the `1360×840` reference viewport using `egui`'s `zoom_factor` so the interface scales proportionally when resizing or maximizing while preserving native OS DPI scaling.
  - Added `auto_ui_scale` (default `true`, backward-compatible via `#[serde(default)]`) and an **Auto-Scale to Window** toggle with live effective zoom percentage next to the **UI Scale** multiplier in Settings; lowered minimum window size from `1024×680` to `760×500`.
  - Hardened responsive layouts across the header bar (telemetry pill truncation), main tab strip (on-demand horizontal scroll), Fitting Lab (adaptive slot-rack widths and scrollable center column), Stargate Map (scrollable right sidebar and top-bar width reservation), Composition (scrollable assessment well), and XMPP (wrapped connection rows).
  - Added unit tests in `tools/test-debug/tests/core_tests.rs` for `compute_responsive_zoom` and `auto_ui_scale` config persistence (135 tests total).
- **Isolated All Tests & Debugging Utilities into `tools/test-debug/`:**
  - Removed `Adaptive-Underworld-Recon-Array/src/tests.rs`, `#[cfg(test)] mod tests;` from `src/lib.rs`, and `Adaptive-Underworld-Recon-Array/test/` so zero test or debug harness code lives in the production crate.
  - Consolidated all unit and integration test suites (`unit_tests`, `core_tests`, `intel_combat_tests`, `tactical_tests`, `utilities_fitting_tests`, `comms_tests` — 134 tests total) into the standalone `aura-test-debug` crate at `tools/test-debug/`.
  - Added the `aura-debug` local diagnostic CLI (`tools/test-debug/src/main.rs`) for inspecting embedded SDE data and testing parsers (`sde`, `route`, `intel`, `combat`, `dscan`, `fit`).
  - Updated `DEVELOPER.md` and `.github/workflows/ci.yml` to reference `tools/test-debug/`.

### 2026-12-08

#### Added

- **Automated Static Analysis & CI Quality Gates (`.github/workflows/ci.yml`, `Cargo.toml`, `clippy.toml`, `rustfmt.toml`):**
  - Added GitHub Actions CI workflow running `cargo fmt --all -- --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test --all-targets`.
  - Enabled crate-level `[lints.clippy]` guardrails (`unwrap_used = "warn"`, `undocumented_unsafe_blocks = "deny"`, `too_many_arguments = "warn"`) alongside `clippy.toml` and `rustfmt.toml`.

#### Security & Hardening

- **Reduced & Hardened `unsafe` Surface (`src/subsystems/voip_mumble.rs`, `src/subsystems/xmpp_chat.rs`, `src/core/alerts.rs`):**
  - Eliminated 5 `unsafe` blocks (and 2 `unsafe impl Send/Sync` traits):
    - Replaced `UnsafeCell<f32>` inside `SpscAudioRing` with lock-free `AtomicU32` bit storage (`f32::to_bits`/`f32::from_bits`), removing all `unsafe` code from the real-time audio ring buffer.
    - Replaced manual `write_volatile` credential wiping in XMPP and Mumble with `zeroize::Zeroize`, and additionally zeroized transient SASL PLAIN and Mumble `Authenticate` payload buffers immediately after transmission.
    - Replaced `std::str::from_utf8_unchecked` in `Utf8StreamDecoder` with safe `std::str::from_utf8`.
  - Documented every remaining OS FFI `unsafe` block in `src/core/alerts.rs` with explicit `// SAFETY:` invariants.
- **Eliminated Runtime `.unwrap()` Calls (`src/subsystems/intel.rs`, `src/subsystems/utilities.rs`):**
  - Replaced dynamic collection `.unwrap()` calls with safe pattern matching (`queue.back().cloned()`, `parts.split_last()`) and converted static `Regex::new` initializers to `.expect("valid static regex")`.

#### Refactored & Improved

- **Removed All `too_many_arguments` Suppressions:**
  - Replaced all 10 `#[allow(clippy::too_many_arguments)]` signatures with typed parameter structs (`AlertRequest`, `IntelPollParams`, `WormholeSystemOptions`, `VoipConnectParams`, `XmppConnectParams`, `ShipRecordEntry`, `SlotRackSpec`, `ModifierSpec`).
- **Decomposed Monolithic Engine, Network & UI Functions:**
  - Split `dogma_engine::evaluate_dogma_fit_full` (859 LOC) into 8 focused pipeline stages (`build_fit_entities`, `register_entity_effects`, `evaluate_resources_and_slots`, `evaluate_defense_and_tank`, `evaluate_module_offense`, `evaluate_drone_offense`, `evaluate_capacitor`, `evaluate_mobility_and_sensors`).
  - Split `xmpp_chat::run_xmpp_single_session` and `voip_mumble::run_mumble_session` into dedicated connection/auth, outbound command, and inbound frame/stanza handlers.
  - Split `combat::parse_combat_line` into per-event-kind parsers (`parse_mining_event`, `parse_destruction_event`, `parse_repair_event`, `parse_cap_event`, `parse_damage_event`, `parse_ewar_event`).
  - Split `fitting_tab::show` (741 LOC) and `AuraApp::update` (444 LOC) into modular per-panel UI helpers.
- **Zero Clippy Warnings & Module Rustdocs:**
  - Resolved all Clippy diagnostics across the library and test targets (`cargo clippy --all-targets -- -D warnings` passes cleanly).
  - Added module-level `//!` rustdoc headers across `src/lib.rs`, `src/core/`, and `src/subsystems/`.

### 2026-12-07

- Reworked the documentation to use clearer, more direct wording. Updated instructions and added missing details based on the current code.
- Standardized version references across the application and documentation to `v1.0.0-beta`.

### 2026-12-02

#### Added

- **Cross-Platform Build & Install Scripts (`installers/`):**
  - Added native per-user installer scripts for **Windows** (`installers/install-windows.ps1` with Start Menu/Desktop shortcuts and Windows Installed Apps entry), **Linux** (`installers/install-linux.sh` with `~/.local` binary, hicolor icon, `.desktop` entry, and `--install-deps`/`--uninstall`), and **macOS** (`installers/install-macos.sh` building a native `AURA.app` bundle).
- **Portable Paths, Diagnostics & Pure-Rust XML (`src/core/`, `src/lib.rs`):**
  - Exposed the `aura_rust` library crate (`src/lib.rs`) alongside the `aura` binary to support structured Cargo integration test suites.
  - Added `src/core/paths.rs` for cross-platform directory resolution with **Portable Mode** (`AURA_PORTABLE=1`) and explicit environment overrides (`AURA_CONFIG_DIR`, `AURA_DATA_DIR`, `AURA_LOG_DIR`).
  - Added `src/core/error_handler.rs` with standardized `AURA-ERR-xxxx` diagnostic codes, thread-safe rotating `crash.log` (5 MiB rotation), automatic OPSEC redaction of JIDs/passwords/tokens, and a global panic hook with backtraces.
  - Added `src/core/xml_parser.rs` — a zero-dependency, pure-Rust streaming XML lexer and lightweight DOM for RFC 6120 XMPP with strict XXE/Billion-Laughs protection (`<!DOCTYPE`/`<!ENTITY` rejection, 256 KiB incomplete-stanza cap, max nesting depth 32, CDATA, namespaces, and depth-counted framing for Carbons/MAM).
- **Official CCP SDE Dogma Engine (`src/subsystems/dogma_engine.rs`, `src/subsystems/fitting.rs`, `src/ui/tabs/fitting_tab.rs`):**
  - Replaced class-baseline approximations and estimated stat tables with a full Dogma calculation engine backed directly by official CCP EVE Online Tranquility SDE data (`data/eve_dogma.json`, 2.60 MB embedded): **7,585 published types** including **428 fittable ships**, **4,065 modules/rigs/subsystems** (with official CCP descriptions), **1,017 charges/ammo/scripts**, **513 skills**, **154 drones**, **1,308 implants/boosters**, and **2,899 Dogma effect modifier graphs**.
  - Evaluates the complete EVE Dogma `modifierInfo` graph (`ItemModifier`, `LocationModifier`, `LocationGroupModifier`, `LocationRequiredSkillModifier`, `OwnerRequiredSkillModifier`, bidirectional module↔charge `otherID` links) in canonical EVE operator precedence (`PreAssign` → `PreMul` → `PreDiv` → `ModAdd` → `ModSub` → `PostMul` → `PostDiv` → `PostPercent` → `PostAssign`) with exact separate positive/negative stacking penalty chains $S(n) = e^{-(n-1)^2 / 7.1289}$ and Damage Control / Reactive Armor Hardener exemptions.
  - Added full **Skill Profile** evaluation across all 513 EVE skills (`All V` default, `All IV`, `All 0`) plus per-skill overrides, **T3C Strategic Cruiser** dynamic subsystem slot/hardpoint modifiers (`slotModifier` & `hardPointModifierEffect`), official `CAT_IMPLANT` pirate implant set and combat booster expansion, per-module Dogma telemetry (`ModuleDogmaSummary`: CPU/PG/Cal/Cap/Range/Tracking/DPS), exact Turret/Missile (`missileDamageMultiplier` attr 212)/Drone DPS & Volley, Active/Passive Tank EHP/s, Omni + Lowest-Resist EHP, MWD/AB propulsion & signature bloom, targeting telemetry, and an **event-driven closed-form capacitor simulator** (with Cap Booster injections and Wormhole weather re-simulation for Pulsar / Cataclysmic Variable).
  - Enforced exact CCP SDE fitting validation (CPU/PG/Calibration, Turret/Launcher hardpoints, dynamic rack slot limits, Rig size compatibility, and `maxGroupFitted`), inactive-online module states, and canonical EFT export with `[Empty ... slot]` placeholders.
  - Upgraded the Fitting Lab UI with **Skill Profile**, **Subsystem** (`SUB`) rack, **Booster** & **Wormhole Weather** selectors, **Saved Fits Library** (`aura_saved_fits.json`), `.txt` fit open/save, offline ISK valuation, **Pin A/B** delta comparison, interactive Drone/Cargo editors, right-click slot context menus (SDE-compatible ammo/charges, Overheat/Offline/Inactive, Unfit), and `FittingCalculated` events.
- **Pure-Rust 48 kHz Opus Mumble VOIP (`src/subsystems/voip_mumble.rs`, `src/ui/tabs/voip_tab.rs`):**
  - Integrated pure-Rust RFC 6716 Opus (`rusty-opus`, zero C/FFI dependencies or external DLLs) for full-duplex 48 kHz mono voice encoding and per-speaker decoding over Mumble `UDPTunnel` with exact Mumble prefix-coded audio varint framing and PTT terminator flags.
  - Added full-duplex `cpal` capture/playback streams with automatic linear resampling (`LinearResampler`) across arbitrary device sample rates (`F32`/`I16`/`U16`), bounded multi-speaker jitter mixing (`PlaybackMixer`), live outbound Mic + inbound Speaker meters, live audio device switching, and persisted input/output gain sliders.
  - Added selectable transmit modes (`Push-to-Talk`, `Voice Activity (VAD)` with configurable RMS threshold, and `Open Mic`), global Windows PTT hotkey polling (`RightCtrl`, `LeftAlt`, `CapsLock`, `V`, `F13`, `Mouse4`, `Mouse5`), Mumble ACL access token authentication, `Allow Self-Signed TLS` opt-in, `MSG_REJECT`/`MSG_CHANNEL_REMOVE` handling, partial state merging, hierarchical channel trees with 3-second active-speaker highlights, `auto_channel` path auto-join, and resolved text-chat sender names with local echo.
- **Full-Parity XMPP Client (`src/subsystems/xmpp_chat.rs`, `src/ui/tabs/xmpp_tab.rs`):**
  - Replaced single-`read()` handshake calls with buffered `read_until_any` framing for split TCP packets during `<stream:features>`, STARTTLS `<proceed/>`, SASL `<success/>`, and `<bind>`.
  - Added explicit `Allow Self-Signed TLS` opt-in, session establishment (`urn:ietf:params:xml:ns:xmpp-session`), persisted resource/nickname preferences, proactive 15s XEP-0199 keepalive pings, and exponential-backoff auto-reconnect on transient drops (never retrying auth or fatal TLS errors).
  - Upgraded to a general depth-counted `<message>`/`<presence>`/`<iq>` stanza dispatcher with attribute-tolerant `<body xml:lang="...">` extraction, inbound IQ responders (XEP-0199 Ping Pong, XEP-0092 Version, XEP-0030 Disco Info), RFC 6121 Roster + presence tracking with `Open Direct Chat`, XEP-0048 Bookmarks (with auto-join), XEP-0030 MUC Directory discovery (`↻ Directory`), room leave (`×`), sidebar search filter, and per-target stream filtering.
  - Added structured New Eden broadcast ping extraction (`parse_broadcast_ping`: FC, Staging, Doctrine, Comms, PAP, `StandDown` urgency) with clickable cross-tab actions (`📍 Staging` → Stargate Map, `🎙 Comms` → Mumble channel join).
- **Audio & Native Desktop Alerts (`src/core/alerts.rs`, `src/ui/app.rs`):**
  - Added pure-Rust `cpal` synthesized multi-tone alert chimes (`IntelWarning`, `IntelCritical`, `XmppStratOp`, `XmppCta`), per-key debounce cooldowns, top-right in-app toast banners, pure-Rust Win32 FFI (`Shell_NotifyIconW`) non-blocking desktop notifications (zero PowerShell/subprocess spawning), pure-Rust Win32 clipboard reading (`read_system_clipboard_text`), and expanded Settings modal controls.
- **Anokis Wormhole Chain Overhaul (`src/subsystems/wormhole.rs`, `src/ui/tabs/wormhole_tab.rs`):**
  - Replaced the flat table with an interactive 2D chain graph canvas featuring mass/EOL color-coded links, cross-link/loop edges (`WormholeExtraLink`), K-Space exit summaries, and `Reset View`.
  - Wired `WORMHOLE_TYPES` mass/lifetime data, rolling mass jump logger (`+20M`/`+100M`/`+200M`/`+300M` → automatic Fresh/Reduced/Critical transitions), real-time EOL & `Clear Expired` countdowns, `Auto-Track Local` J-Space jump tracking, non-destructive `Set Home`, unknown `J######` class heuristics, manual signature entry, and multi-line/single-line Probe Scanner clipboard ingestion.

#### Improved & Changed

- **Cold-Boot Startup & Release Optimization (`Cargo.toml`, `src/main.rs`, `src/ui/app.rs`, `voip_mumble.rs`, `fitting_tab.rs`, `map_tab.rs`):**
  - Deferred multi-MB Dogma SDE JSON parsing and saved-fits loading until the Fitting tab is opened or a fit is imported.
  - Deferred OS audio device enumeration (`WASAPI`/`cpal`) until the VOIP tab is opened or `connect()` is called, and deferred initial Stargate Map subgraph generation until the Map tab is opened.
  - Moved stale crash-log cleanup (`cleanup_old_logs`) to a background thread, cached the top telemetry header string, and switched release builds to `lto = "fat"`.
- **Live Intel Radar & Multibox Tracking (`src/subsystems/intel.rs`, `src/ui/tabs/intel_tab.rs`):**
  - Wired `Listener:` header character and initial system discovery across `Chatlogs/Local_*.txt` and `Gamelogs/*.txt` to populate the Character Tracker dropdown and enforce `max_multibox_clients`.
  - Added 25-second multibox report deduplication, multi-report per-system aggregation, graceful TTL threat demotion/expiration (`IntelStaleExpired` event), startup 8 KiB history bootstrap, log truncation recovery, and expanded default intel keywords (`dock`, `recon`, `defense`, `scout`, `pvp`).
- **Combat HUD (`src/subsystems/combat.rs`, `src/ui/tabs/combat_tab.rs`):**
  - Added Remote/Local Repair (`HP/s`) and Neut/Nos Cap Warfare (`GJ/s`) gamelog parsing, live 60s incoming/outgoing DPS sparkline graph, Top Hostile Attackers table, deduplicated 15s Active EWAR table, CSV session export, and manual `Parse Line` input.
  - Upgraded to EVE UTC timestamp windowing, strict event precedence (`Mining → Destruction → Repair → Cap → Damage → EWAR`) so EWAR-named NPCs never hijack DPS, sliding 2,000-entry volley deduplication, and lifetime cumulative damage / peak 10s DPS tracking.
- **Stargate Map, D-Scan, Fleet Comp & Utilities:**
  - **Stargate Map (`map.rs`, `map_tab.rs`):** Added `search_systems` live autocomplete, EVE HTML `<url=...>` / `solarSystemID` resolution, bidirectional Ansiblex Jump Bridges in Dijkstra routing, `Avoid active intel hostiles` toggle, clickable route hops, and `build_subgraph_with_route` so full routes and jump bridges remain visible in the 2D graph.
  - **D-Scan (`dscan.rs`, `dscan_tab.rs`):** Enforced column-2 type-first parsing, 5-tier tactical threat verdicts, 4 tactical range brackets with exact `m`/`km`/`AU` formatting, greedy n-gram free-text ship scanning, tactical non-ship alerts (Combat Probes, Bubbles, Cynos, Upwell structures), `Paste Clipboard`, and `Send to Hostile Comp ->`.
  - **Fleet Composition (`fleet_comp.rs`, `composition_tab.rs`):** Added columnar EVE Overview / Fleet Window / free-text parser, top-3 hull + overflow (`+N more`) per-role breakdowns, doctrine/tank counter advice, and recommended primary calling order.
  - **Utilities (`utilities.rs`, `utilities_tab.rs`):** Connected live gamelog `mining_cycles` into the Mining Ledger (`m³`, offline ISK valuation, `m³/hr`, `ISK/hr`, per-ore breakdown, Reset), added SDE-backed item volume estimation (`estimate_item_volume_m3`), optional unknown-tier fallback pricing (`Estimate Unknown Tiers`), sorted 51-ore Reprocessing selector, PI demand rows, and Killmail → `Copy EFT` / `Open in Fitting ->`.
- **Refreshed Embedded SDE Datasets:**
  - Refreshed `data/ships.json` (428 real ship profiles) and `data/modules.json` (4,065 real modules with official CCP descriptions).

#### Security & Hardening

- **Log Path & Stream Containment (`src/core/input_safety.rs`):**
  - Added `is_path_under()` and `is_safe_log_file_under()` canonicalized root-containment checks, capped passive log tailing at 256 MiB (`MAX_SAFE_LOG_BYTES`), and added `detect_file_encoding_and_align()` to keep UTF-16 seek offsets aligned on even byte boundaries.

#### Documentation, Tests & Maintenance

- Expanded unit test suite (`src/tests.rs`) covering pure-Rust 48 kHz Opus framing, XMPP stanza/broadcast parsing, AlertManager cooldowns, Anokis rolling mass, Combat repairs/cap/mining, Map Ansiblex bridges, D-Scan tactical objects, Fleet Comp columnar parsing, and official CCP SDE Dogma accuracy.
- Audited and refined inline comments and doc notes across 24 Rust source files, correcting stale implementation notes and removing obsolete internal references.
- Updated `README.md` with a **Why a Rust Version Exists** section detailing project history, design goals, and Standard Edition roadmap.

---

### 2026-11-30

#### Added

- **UI & Visual Parity with `v1.0-beta` (Zero AI):**
  - Redesigned the desktop shell to match the Angel Cartel HUD layout: top status pill bar (`System · Region · Hull · Standard Edition`), folder-style connected 10-tab strip with crimson top accent bar, warm Burnt-Iron framed content pane, and Orbitron brand footer with GitHub / Report a bug links.
  - Matched all 10 non-AI tab layouts including the 3-column Fitting Lab (`HIGH`/`MED`/`LOW`/`RIG` visual slot racks, Shield/Armor/Hull bars, 4×3 EM/THM/KIN/EXP resist matrix), Map right sidebar (System Intel, Route Planner, Map Legend), Combat Threat HUD damage profile bars & event tables, and the **Live Intel Radar Options** modal.
  - Captured and embedded real native Rust UI screenshots for all 10 tabs in `docs/assets/`.
- **Cross-Platform Log Discovery:**
  - Added Steam Proton, Flatpak, and Lutris `EVE/logs` auto-detection fallback on Linux.

#### Improved & Changed

- **2026 Offline SDE & Dogma Alignment:**
  - Verified 604 canonical modules (`data/modules.json`) and 48 ore reprocessing entries (`data/market.json`) against the refreshed 2026 upstream baseline.
  - Wired `cpu_bonus_pct`, `pg_bonus_pct`, `shield_hp_pct`, `armor_hp_pct`, and nested/flat `resists` deserialization on `CanonicalModule` (e.g., `Dread Guristas Co-Processor` +11.5% CPU output).
  - Updated Fitting Lab hardpoint classification (`breacher pod launcher` → launcher; excluded `tuning system` and `radiation sink` from turrets) and capped EFT imports to 1 MiB.
- **Numeric & Locale Parsing:**
  - Preserved `1.250 AU` as decimal `1.25` while supporting European dot-thousands (`1.200 units`, `1.500 m`) via `parse_int_eu_safe()`.

#### Security & Hardening

- **Intel Anti-Spoofing & Clear Negation:**
  - Restricted `parse_location_line()` to `EVE System >` / header lines so Local player chat cannot spoof pilot location.
  - Prevented negated phrases (`not clear`, `unsafe`) and explicit hostile indicators (ships, cyno, bubble, counts > 1) from being misclassified as `CLEAR`; bounded `active_threats` to 200 entries with inline TTL pruning.
- **Symlink & Stream Safety:**
  - Added `is_safe_log_file()` symlink/regular-file checks for Chatlogs & Gamelogs, preserved split multi-byte UTF-8 sequences across chunk boundaries in `IncrementalLogDecoder`, and capped partial line buffers at 64 KiB.
- **XMPP Hardening:**
  - Added explicit **Direct TLS** (`5223`) toggle alongside `STARTTLS`, redacted JIDs from auth failure logs, rejected `<!DOCTYPE`/`<!ENTITY` XML declarations, added depth-counted `<message>` extraction for nested Carbons/MAM stanzas, and enforced RFC 6121 §2.1.6 sender validation on roster push IQs.

#### Documentation & Maintenance

- Standardized all branding to **Standard Edition** (offline-first, zero AI) across source, UI, and documentation (`README.md`, `CREDITS.md`, `LEGAL.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`).
- Reorganized the repository with a docs-only root, all Rust source/assets/data inside `Adaptive-Underworld-Recon-Array/`, and local dev tooling/artifacts isolated in git-ignored `tools/`.

---

### 2026-11-28

#### Added

- **Standard Edition Initial Port (Native Rust, Base AI-Free Software):**
  - Rewrote [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) in native Rust (`eframe`/`egui`) as the base Standard Edition — offline-first, zero ESI calls, zero AI or local models, with embedded offline SDE JSON datasets (`eve_map.json`, `ships.json`, `modules.json`, `market.json`, `pi.json`, `wormhole.json`) and Angel Cartel HUD theme.
- **All 10 Non-AI Subsystems & Tabs:**
  1. **Live Intel Radar** — UTF-16/UTF-8 incremental decoding, multi-word systems, Local priority, TTL expiration.
  2. **Combat Threat HUD** — 10s/30s/60s rolling DPS, 4-tier damage profile, incoming vs. outgoing EWAR.
  3. **D-Scan** — Ship class grouping and `DScanSnapshotDiff`.
  4. **Composition** — Friendly vs. hostile role breakdowns and matchup heuristics.
  5. **Map** — Interactive 2D stargate bubble graph, force layout, BFS/Dijkstra router, system avoidance.
  6. **Anokis** — Wormhole chain tree, statics, mass/lifetime, weather effects, probe scanner ingestion, JSON save/load.
  7. **Utilities** — Cargo Valuation, exact-first Reprocessing, Survey Scanner, Killmail → EFT, PI Calculator, Market Index.
  8. **Fitting** — EFT import/export, Dogma stacking penalties, EHP, cap stability, mobility, implants, boosters, weather.
  9. **XMPP** — Mandatory STARTTLS/Direct TLS via `native-tls`, MUC rooms, ping urgency classification, volatile RAM-only credentials.
  10. **VOIP** — Mumble TLS protobuf client via `native-tls`, channel tree, PTT, mute/deafen, `cpal` device picker & live mic meter, volatile RAM-only credentials.

#### Removed

- **Complete Removal of All AI Features:**
  - Removed `subsystems/ai/`, local Phi-4 Mini / `llama.cpp` bootstrap, GPU/NPU hardware profile detection, OCR/document ingestion, the `A.U.R.A. Chat` tab, and all "Ask A.U.R.A." neural handover buttons.
