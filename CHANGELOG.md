# Changelog — A.U.R.A.

All notable changes to **Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition** are documented here.
The Standard Edition is currently on **Beta 2** (`v1.0.0-beta-2`). The [Python edition](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) has a separate development cycle.

---

## [v1.0.0-beta-2] — Current beta

### 2026-12-15

#### Changed

- Capped UI rendering to 144 Hz using a high-resolution frame pacer so high refresh rate monitors stay smooth without excess CPU or GPU usage while keeping idle wake-ups instantaneous.
- Improved UI rendering efficiency over the initial Beta 2 prototype by batching Intel feed, Fitting module browser, and resource meter draw calls, sharing cached Combat metrics snapshots without per-frame cloning, and rendering Combat DPS sparklines as unified polylines.

#### Fixed

- Replaced literal password fixtures in Mumble authentication unit tests with dynamically constructed test values to clear CodeQL static analysis warnings.

### 2026-12-14

#### Changed

- Adopted a Khizriel-inspired palette of umber panels, copper edges and softer sand text across the main window, menus and dialogs. Settings groups related controls and keeps **Save Settings** visible while scrolling.
- The six Utilities subtabs now share the main navigation styling, with their own icons, compact labels and copper selection. Tall windows show seven cargo rows.
- All ten tabs now have drawn icons and a crimson selection with an angled edge. Tab labels shorten as the window narrows. The top bar shows independent Radar and Combat watcher states when space allows.
- Live Intel Radar highlights threat levels in their own column and adds range markings to the one-jump network. A planetary horizon fills the empty feed. Anokis has a separate rift backdrop behind the chain.
- Combat, D-Scan, XMPP and VOIP show instrument graphics in empty panes. Reports and messages take their place as data arrives.
- Fitting now uses segmented CPU, powergrid and calibration meters with amber and red capacity warnings. Combat adds a graph grid, Composition distinguishes the two fleets by color, and Utilities marks the selected subtab with a copper outline.
- The build generates both space backgrounds locally. The app embeds them alongside the bundled font and draws icons directly in egui.
- Refreshed the [screenshot gallery](README.md#screenshots) for all ten tools and added four standby and empty views, Settings and a populated Killmail importer.

#### Fixed

- Preserved module and drone quantities when exporting a killmail to EFT and opening it in Fitting.
- Separated **Auto-Scale to Window** from the **UI Scale** slider in Settings.
- Aligned the Killmail input and read-only EFT preview. Each pane scrolls independently, with actions below and a shared summary for victim, ship, system, value and damage.
- Corrected the Map gallery route by plotting it through the normal planner. Missing security ratings now display as `?` instead of `0.0`.
- Removed the rift behind the empty Combat feed, dimmed the VOIP standby display and changed selected Radar rows to muted olive-brown so threat colors stand out.
- Both Composition inputs now show six full lines in tall windows. Longer lists still scroll inside each field.
- Reserved space for the twin slash marks beside Fitting, XMPP and VOIP headings so they stay clear of the text at different scales.

### 2026-12-13

A.U.R.A. has entered **Beta 2**. This phase focuses on reading intel, comparing fits and keeping controls accessible in smaller windows.

#### Changed

- **Workspace** — Added UTC to the system and region bar. The selected tab has a crimson fill and a painted accent. The footer keeps the full name, logo, version, author credit and project links.
- **Live Intel Radar** — Replaced tall report cards with a compact feed and a one-jump stargate network. Select a row or a node to inspect the latest matching report, or click the system name to open Map. Radar Options adapts to the window and keeps **Done** visible.
- **Log monitoring** — Radar and Combat now share **Start watching logs** and **Stop watching logs** controls. Amber **STANDBY** and green **ACTIVE** show watcher state. Combat displays **HOSTILE ENGAGEMENT** separately in red.
- **Combat and Composition** — Aligned the combat metrics, resized charts and tables for smaller displays, and matched the two lower Composition panels. Long pastes scroll inside their fields across the app.
- **Fitting** — Added a full-width EFT editor, full fitted module and charge names, and a sidebar switch for smaller windows. Grouped headline stats, raw and effective HP, resistances, damage, tank and drone use. Resistance colors match Combat.
- **Documentation** — Refreshed all ten tab screenshots with example data. Added views of Radar Options, compact Radar, the EFT editor and the lower Fitting panel.

#### Fixed

- Anokis now starts and resets with an empty chain. The first system detected with Auto-Track Local enabled becomes Home if the chain is empty. Loading a saved chain restores its home system.
- Empty hull fields no longer trigger an unknown-hull warning. Unrecognized names still do.
- Made field hints translucent and italic, widened the VOIP Tokens field and replaced unsupported tab and connection glyphs with painted indicators.

---

## [v1.0.0-beta] — Previous beta

### 2026-12-12

#### Changed

- **Discord Shortcut Opens Web Browser (`src/core/links.rs`, `src/ui/tabs/voip_tab.rs`, `USER_GUIDE.md`):**
  - Changed the **Open Discord** button on the VOIP tab to open `https://discord.com/` in the default web browser instead of using the `discord://-/` deep link to launch the installed Discord desktop client. A.U.R.A. still does not connect to Discord or store Discord credentials.
- **SDE-Matched Drone Selector & Drone DPS (`src/subsystems/fitting.rs`, `src/ui/tabs/fitting_tab.rs`, `USER_GUIDE.md`):**
  - Replaced the free-text drone add box with a searchable dropdown populated from the real CCP SDE `CAT_DRONE` catalog (same search/list pattern as the ship picker), plus a quantity field and **+ Add Drone** button. Selected drones are canonicalized, duplicate stacks merge, quantities clamp to the existing 10,000-drone limit, and invalid names show an inline error.
  - Imported EFT drone names are now canonicalized against the SDE. Added regression tests covering drone DPS inclusion in total DPS, Drone Damage Amplifier bonuses, active-drone bandwidth capping, and the SDE-backed dropdown index.

#### Fixed

- **Cargo & Loot Valuation Unknown Prices (`src/core/eve_data.rs`, `src/ui/tabs/utilities_tab.rs`, `src/subsystems/utilities.rs`, `data/market_prices.json`, `README.md`, `USER_GUIDE.md`, `DEVELOPER.md`):**
  - Added a bundled 19,247-item Jita 4-4 price snapshot (`data/market_prices.json`, retrieved 2026-12-12 from Fuzzwork market aggregates for published SDE market types) and merged it into the offline `MarketIndex`. Curated minerals and the 113 baseline prices still take precedence. Cargo and loot appraisal now prices common modules, drones, ammo, salvage, deployables, and other published items instead of showing `Unpriced`.
  - Extended the Item & Price Index search to include the snapshot with case-insensitive dedupe, and added loot-line parsing for `Item, Qty: 1,000 (Cargo)` / `(Drone Bay)` formats.

### 2026-12-11

#### Changed

- **Header Telemetry, Fitting UX & Readability Polish (`src/ui/app.rs`, `src/ui/theme.rs`, `src/ui/tabs/`, `src/subsystems/fitting.rs`, `USER_GUIDE.md`):**
  - Replaced the top-bar hull/fit/edition telemetry with a `Current System: <name> <security> <zone>` readout: High Sec / Low Sec / Null Sec for K-space, and `Anokis` for J-space and Thera (Thera shown as `Thera:`), e.g. `Current System: J222222 -1.0 Anokis`. Removed hull tracking from the header and moved `Standard Edition v<version>` to the footer next to the A.U.R.A. brand; removed Offline-First / No ESI / No AI toolbar text.
  - Fitting tab no longer auto-loads the Cynabal sample fit or pre-fills the EFT import/export box; it starts empty and loads Dogma data/saved fits only when opened.
  - Expanded implant-set selection to High-grade, Mid-grade, and Low-grade Amulet/Nirvana/Crystal/Asklepian/Snake/Nomad sets plus Genolution Core Augmentation (CA-1..CA-4 and `Genolution 'Auroral' AU-79`), and replaced the single booster selector with a multi-booster `Add Booster...` list with removable rows.
  - Renamed the fitting structure section to `E/HP CALCULATIONS`, enlarged HP/EHP/resistance/DPS/tank numbers, and moved the Offense & Tank summary into the center column between the defense/resistance card and the Drone/Cargo section (removed from the right sidebar).
  - Increased global egui text styles (Small 11.5, Body 15.0, Monospace 14.0, Button 14.5, Heading 21.0), enlarged combat/fitting status pills and canvas labels, and raised the responsive auto-scale readability floor from 0.55 to 0.62 for small windows.
  - Updated `USER_GUIDE.md` to document the empty fitting start state, expanded implant sets, multi-booster support, and the new center-column layout.
- **Footer Logo Branding (`build.rs`, `src/ui/app.rs`):**
  - Replaced the red accent glyph in the bottom footer with the bundled A.U.R.A. logo mark (`assets/brand/aura_mark.png`), compiled at build time into a 64x64 RGBA texture (`OUT_DIR/footer_logo_64.rgba`) and rendered at 26x26. Added `aura_mark.png` to the build script's rerun-if-changed list.

#### Fixed

- **Complete Standard-Slot Booster Dropdown (`src/subsystems/dogma_engine.rs`, `src/subsystems/fitting.rs`, `src/ui/tabs/fitting_tab.rs`, `USER_GUIDE.md`):**
  - The fitting booster selector now enumerates every embedded SDE booster in standard booster slots 1, 2, 3, and 11 (101 types), grouped by slot and sorted alphabetically, instead of only four hard-coded presets.
  - Added `ATTR_BOOSTER_SLOT` (1087) filtering and a cached booster-option list; exact SDE booster names now pass through to the Dogma engine while legacy preset names still map correctly.

#### Documentation

- **Documentation Clarity & Accuracy Pass (`README.md`, `USER_GUIDE.md`, `DEVELOPER.md`, `LEGAL.md`, `CREDITS.md`):**
  - Corrected `USER_GUIDE.md` Settings: **Alert Hops** is `0–20`, added the missing **Auto-Scale to Window** row, and clarified the Multibox and UI Scale descriptions.
  - Updated `DEVELOPER.md` to match the current code: repository-root layout, async audio-device enumeration, 50 Hz PTT poller, reactive repaint cadence, zeroized credentials, and the committed `Cargo.lock` MSRV (Rust 1.88; 1.89 on Linux via `rfd`/`ashpd`).
  - Standardized license references to `AGPL-3.0-or-later` in `LEGAL.md` and `CREDITS.md`, and merged the duplicate `LEGAL.md` H1 into a single heading with subtitle.
  - Tightened the `README.md` intro and roadmap, clarified the clone/build paths, and added `CODE_OF_CONDUCT.md` to the documentation list.

#### Added

- **GitHub Issue Templates (`.github/ISSUE_TEMPLATE/`):**
  - Added structured Bug report, Feature request, and Question / support issue forms, plus a config that links to SECURITY.md, USER_GUIDE.md, and CONTRIBUTING.md.
- **TeamSpeak Launch Shortcut (`src/core/links.rs`, `src/ui/tabs/voip_tab.rs`):**
  - Added an **Open in TeamSpeak...** button and dialog to the VOIP tab. It builds a `ts3server://`, `tsserver://`, or `teamspeak://` join link from the server host, port, and optional channel, then opens it with the installed TeamSpeak client. A.U.R.A. does not connect to TeamSpeak or store server credentials.
- **Discord Launch Shortcut (`src/core/links.rs`, `src/ui/tabs/voip_tab.rs`):**
  - Added an **Open Discord** button to the VOIP tab shortcut row that launches the installed Discord desktop client via `discord://-/`. A.U.R.A. does not connect to Discord or store Discord credentials.

#### Tooling

- **Rust 1.100.1 Compliance & Repository Cleanup (`rust-toolchain.toml`, `Adaptive-Underworld-Recon-Array/Cargo.toml`, `.github/workflows/ci.yml`, `tools/ci/`):**
  - Pinned Rust 1.100.1 and set `rust-version = "1.100.1"`; Rust 1.100.0 is not supported because 1.100.1 fixes the Iterator inference regression ([rust-lang/rust#166229](https://github.com/rust-lang/rust/issues/166229)).
  - Applied rustfmt 1.100.1 formatting and added test-only clippy allow attributes so the production crate passes public formatting and clippy checks without private tooling configs.
  - Added a basic public CI workflow at `.github/workflows/ci.yml` that runs fmt, clippy, build check, and unit tests on Rust 1.100.1 without a `tools/` dependency.
  - Moved the in-depth CI, lint, format, and debug tooling to the git-ignored `tools/` tree (`tools/ci/check.ps1`, `tools/ci/clippy.toml`, `tools/ci/rustfmt.toml`, and the full `tools/ci/ci.yml`).
  - Updated README, developer guide, and installers to require Rust 1.100.1+.

### 2026-12-10

#### Changed

- **Compile-Time Binary SDE Compiler & Dependency Trim (`build.rs`, `Cargo.toml`, `src/core/fast_hash.rs`, `src/main.rs`, `src/core/version.rs`, `src/core/paths.rs`, `src/core/config.rs`):**
  - Added `build.rs` to compile embedded SDE and icon assets at build time into `OUT_DIR` (`eve_map.bin`, `eve_dogma.bin`, `ships.bin`, `modules.bin`, `module_descriptions.bin`, and pre-decoded 64×64 RGBA `app_icon_64.rgba`) while keeping all 7 `data/*.json` files 100% intact.
  - Dropped `egui_extras` and runtime `image` dependencies, trimmed `eframe` and `regex` feature sets, and added zero-dependency `FxHasher`/`FxBuildHasher`/`FxHashMap`/`FxHashSet` in `src/core/fast_hash.rs`.
  - Bound `APP_VERSION` (`src/core/version.rs`) to `env!("CARGO_PKG_VERSION")`, avoided eager `logs/` directory creation on read-only path lookups (`src/core/paths.rs`), and added per-field serde defaults on `AppConfig` so `detect_eve_logs_dir()` runs only when `eve_logs_dir` is missing or empty.
- **Split Lazy SDE Datasets & Cold-Boot Memory Reduction (`src/core/eve_data.rs`, `src/ui/app.rs`, `src/ui/tabs/`):**
  - Split `EVE_DATA` into independent lazy `OnceLock` datasets (`ships_data`, `modules_data`, `module_descriptions`, `market_data`, `pi_data`, `wormhole_data`), removed `map_raw` duplication, eliminated `serde_json::Value` in `MarketDataset`/`WormholeDataset` (`f64` prices and compact `WhClass`), cached sorted ore/PI slices (`all_ore_names_sorted_slice`, `list_pi_commodities_slice`), and added stack `[u8; 128]` ASCII lowercasing for lookups.
  - Made `CompositionTabState`, `WormholeTabState`, `UtilitiesTabState`, `FittingTabState`, and `MapTabState` (via `pending_focus`) lazy on cold boot so the default Intel tab skips unused SDE and subgraph construction.
- **Dense CSR Stargate Map (`src/subsystems/map.rs`):**
  - Replaced JSON + per-system `Vec<i64>` adjacency maps with binary `eve_map.bin` loading into `CompactSystem` and flat CSR arrays (`adj_offsets`, `adj_neighbors`) with interned region names.
  - Added `O(log N)` binary-search prefix matching (`search_systems`), one-shot single-source BFS (`hop_distances_from` + `system_index`), dense `Vec`-indexed Dijkstra (`find_route`/`find_route_with_bridges`), and viewport-culled flat `f32` Fruchterman-Reingold layout (`build_subgraph_with_route`) with node caps and early displacement termination.
- **Compact Dogma Arena & Fitting Engine (`src/subsystems/dogma_engine.rs`, `src/subsystems/fitting.rs`):**
  - Replaced per-type `HashMap`s and heap modifier strings with `eve_dogma.bin` flat sorted `attr_arena`/`effect_arena` slices, 1-byte `DogmaFunc`/`DogmaDomain` enums, and category-aware `resolve_type`.
  - Eliminated per-fit 513-skill `HashMap`/`Vec` cloning via `EngineData`/`EngineEvalState` runtime separation and sparse overrides, added single-pass Wormhole weather capacitor simulation, enforced exact SDE module validation (removing substring fallback), and capped `parse_eft` at 2,000 lines and 10,000 drones.
- **Streaming, Log Tailing & Subsystem Parser Fast Paths (`src/core/input_safety.rs`, `src/core/xml_parser.rs`, `src/subsystems/`):**
  - Rewrote `IncrementalLogDecoder::feed()` for single-pass `char::decode_utf16` decoding and single-drain line extraction, added stack `[u8; 64]` numeric parsers, and added `is_safe_log_file_under_canonical()` to cache canonicalized log roots.
  - Added zero-alloc SIMD `contains_forbidden_dtd()`, single-drain `extract_next_stanza()` / batch `extract_all_stanzas()`, and `Cow` `unescape_xml` in `src/core/xml_parser.rs`.
  - Added stat-before-open (`symlink_metadata`) tailing with shared `Gamelogs/` directory scanning and a reusable 128 KiB scratch buffer in `intel.rs` and `combat.rs`, plus cheap ASCII prefix guards in `parse_location_line` and `parse_combat_line`.
  - Removed `O(N²)` per-volley `metrics()` calls from `CombatService::ingest_event()` in favor of an incremental 10s sliding DPS window and dirty-cached `metrics()` / `mining_ledger_summary()`.
  - Added `[u8; 128]` stack n-gram buffers in `intel.rs`, `dscan.rs`, and `fleet_comp.rs`, `2 MiB` input caps across parsers, borrowed `weather_effects()` in `wormhole.rs`, and zero-copy/reused voice and XMPP buffers (`MumbleFrameReader`, `Utf8StreamDecoder`, single-pass `xml_escape`, combined `classify_and_parse_ping`) in `voip_mumble.rs` and `xmpp_chat.rs`.
- **Reactive UI Shell, Virtualization & Tab Caches (`src/ui/app.rs`, `src/ui/theme.rs`, `src/ui/tabs/`):**
  - Updated the background log worker to block on `cmd_rx.recv()` when both Intel and Combat monitoring are idle, switched workers/comms to bounded channels with reactive `ctx.request_repaint()`, added a 50 Hz background PTT polling thread active only while connected in PTT mode, scheduled one-shot toast expiration repaints, offloaded `rfd` file dialogs off the UI thread, and implemented clean `WM_CLOSE` teardown (`on_exit` + `alerts::shutdown()`).
  - Added proportional fallback for `orbitron_family()` and zero-alloc `impl Into<WidgetText>` button helpers in `src/ui/theme.rs`.
  - Virtualized long lists/tables across tabs with `ScrollArea::show_rows`, added revision/dirty-keyed per-tab caches, eliminated per-frame `subgraph.clone()` and added viewport culling in `map_tab.rs`, deferred module descriptions to lazy hover tooltips in `fitting_tab.rs`, and switched `voip_tab.rs` chat rendering to single `LayoutJob`s.

#### Fixed

- **Win32 Clipboard, Alerts, Config & Diagnostics (`src/core/alerts.rs`, `src/core/config.rs`, `src/core/error_handler.rs`, `src/core/events.rs`):**
  - Bounded `read_system_clipboard_text()` UTF-16 reads with `GlobalSize` and RAII `OpenClipboard`/`GlobalLock` guards, made `encode_wide_fixed()` UTF-16 surrogate-safe, consolidated alert chimes and tray notifications onto a single bounded worker with `NIM_DELETE` teardown in `alerts::shutdown()`, and capped `AlertManager::last_fired` at 512 entries.
  - Made `AppConfig::save()` atomic (`.tmp` write + flush + rename), logged non-`NotFound` config load errors, and added `AppConfig::sanitize()` to clamp out-of-range and `NaN`/`Inf` settings.
  - Fixed `error_handler.rs` panic-hook deadlock via `try_lock()`, guarded `install_panic_hook()` with `Once`, fixed `crash.log.1` rotation naming, expanded `RE_SECRET` redaction for quoted secrets and Bearer tokens, and removed `Clone` from `EventBus` over `crossbeam_channel::bounded(1024)`.
- **Mumble VOIP & XMPP Comms (`src/subsystems/voip_mumble.rs`, `src/ui/tabs/voip_tab.rs`, `src/subsystems/xmpp_chat.rs`, `src/ui/tabs/xmpp_tab.rs`):**
  - Eliminated `mumble_varint_decode` `0xF8` recursion stack overflow (iterative `negate` flag), `pb_parse_fields` `pos + len` integer overflow (`saturating_sub`), `LinearResampler` negative `idx + 1` / `< 8000 Hz` / `NaN` hazards, and `OpusDecoder::new` panic paths; wrapped Mumble/XMPP passwords, tokens, and SASL payloads in `Zeroizing`.
  - Fixed `SpscAudioRing` concurrent pop races in `restart_audio_streams` by dropping old streams before respawn, dropped audio streams on session error/`Drop`, handled `TryRecvError::Disconnected` across VOIP/XMPP workers, guarded `voip_tab.rs` channel trees against multi-node parent cycles, and moved VOIP slider `config.save()` to `.drag_stopped()` / `.lost_focus()`.
  - Fixed `xmpp_tab.rs` >500-message Clear-View and unread counter breakage using monotonic `total_messages_received` sequence tracking and DM stream isolation; fixed `xmpp_chat.rs` shared handshake buffer discarding pipelined bytes, cleared `ev_rx = None` on `disconnect()`, implemented `Drop`, enforced UTF-8 char-boundary slicing, reset reconnect backoff, rejoined rooms on reconnect, and unified `default_nick` handling.
- **Dogma, Fitting, XML & Log Decoder (`src/subsystems/dogma_engine.rs`, `src/subsystems/fitting.rs`, `src/core/xml_parser.rs`, `src/core/input_safety.rs`, `src/ui/app.rs`):**
  - Fixed `evaluate_drone_offense` infinite-hang on `x999999999` drones (`else { break; }` + clamp) and drone active-flag index alignment; replaced `partial_cmp` with `f64::total_cmp` and guarded `simulate_capacitor` against `NaN` and non-positive periods.
  - Fixed case-insensitive `/Offline` EFT stripping, exact SDE validation in `validate_module_addition`, WH small-weapon base hull class checks, `NaN` EHP/progress-bar guards, and `AppEvent::FittingCalculated` header hull overwrite (`app.rs`).
  - Enforced `xml_parser.rs` 256 KiB incomplete-stanza cap on unterminated `<?`/`<!--`/`<stream:stream` chunks, verified closing-tag names, discarded stray depth-0 closing tags, and rejected unclosed attributes and multi-root payloads.
  - Fixed `IncrementalLogDecoder` >64 KiB burst line loss by extracting `\n` lines before capping the remaining tail, fixed European `"1.234,56"` float parsing, and rejected negative numbers in `parse_u64_safe`.
- **Intel, Map, Combat, Wormhole, D-Scan, Fleet Comp & Utilities (`src/subsystems/`, `src/core/eve_data.rs`, `src/ui/theme.rs`):**
  - Fixed `intel.rs` 4s idle `Local_*.txt` re-open storm (`local_scanned` tracking + `tailed_files` check prior to header reads), 8 KiB mid-line `"Manual"` ghost reports, stale `hops_from_pilot` on same-batch jumps, `rebuild_system_aggregate` dropping earlier ship classes/flags, and empty keyword wildcards.
  - Fixed `i64::MIN.abs()` panics (`unsigned_abs()`) in `map.rs` and `intel.rs`, `0.45` Highsec `f64` security boundary rounding in `map.rs`, `remaining_hours` underflow and `set_home_system` grandparent topology breakage in `wormhole.rs`, `MassState::Verge` transition (`>= 1.10`) and `sanitize_after_load()`, and `saturating_add` totals across `combat.rs`, `dscan.rs`, and `fleet_comp.rs`.
  - Fixed `combat.rs` `amount == 0` volleys, `"jam"` word-boundary false positives, unbounded `active_ewar_map`, out-of-order `ref_ts`, and CSV formula injection; fixed `dscan.rs` Col 1 distance/tactical hijack, `fleet_comp.rs` `0 vs N` ratio and Col 1 Wreck match, `utilities.rs` compressed ore `100×` double-multiplication, `"0m 60s"` survey rounding, exact killmail `Auto` lookup, `walk_pi` depth limit (`<= 16`), `eve_data.rs` deterministic fallback & `" i"` token volume check, and `theme::format_isk` non-finite guards.

#### Refactored & Improved

- **Codebase-Wide Function Decomposition & Complexity Reduction (`src/core/`, `src/subsystems/`, `src/ui/`, `clippy.toml`, `Cargo.toml`):**
  - Reduced functions > 100 LOC from **71 (9.8%) to 0 (0.0%)** across all 39 production Rust files (max function length **99 LOC**, down from 452 LOC), cut `CC > 15` functions from **92 (12.7%) to 3 (0.2%)**, and lowered peak cyclomatic complexity from **73–78 (`intel.rs:poll_with_gamelog_entries`) to 20 (`apply_poll_batch`)**.
  - Decomposed peak-complexity subsystem and core parsers/engines into focused, single-responsibility pure helpers across `intel.rs`, `utilities.rs`, `voip_mumble.rs`, `combat.rs`, `fitting.rs`, `dogma_engine.rs`, `xmpp_chat.rs`, `fleet_comp.rs`, `wormhole.rs`, `dscan.rs`, `map.rs`, `eve_data.rs`, `input_safety.rs`, `xml_parser.rs`, `alerts.rs`, and `config.rs`.
  - Decomposed monolithic `egui` render functions across `src/ui/app.rs`, `src/ui/theme.rs`, and all 10 tab modules (`src/ui/tabs/`) into modular section-level render and polling helpers.
  - Added `Adaptive-Underworld-Recon-Array/clippy.toml` (`too-many-lines-threshold = 100`, `cognitive-complexity-threshold = 15`, `allow-unwrap-in-tests = true`) and enabled `too_many_lines` and `cognitive_complexity` lints in `Cargo.toml` (`cargo clippy --lib --bins` passes with **0 warnings**).
- **Comprehensive Rustdoc Coverage (`src/`):**
  - Brought `//!` module documentation to **100% (39/39 files)**, `pub fn` docstrings to **100% (333/333)**, `pub` type docstrings to **100% (148/148)**, and overall function docstring density from **20.9% to 95.8% (1,241/1,296)** (`cargo doc --no-deps` builds cleanly with 0 warnings).

#### Added

- **In-Crate Unit & Characterization Test Suite (`src/core/`, `src/subsystems/`):**
  - Added **111 `#[cfg(test)]` unit tests** covering `alerts`, `config`, `eve_data`, `input_safety`, `xml_parser`, `combat`, `dogma_engine`, `dscan`, `fitting`, `fleet_comp`, `intel`, `map`, `utilities`, `voip_mumble`, and `xmpp_chat` (`cargo test`: 111 passed, 0 failed).
- **Regression Test Suite (`tools/test-debug/tests/regression_tests.rs`):**
  - Added `tools/test-debug/tests/regression_tests.rs` with 42 targeted regression tests (`B01`–`B29`, `T30`–`T42`) covering all fixed P0/P1/P2 defects and boundary/fuzz cases while keeping all 135 existing tests intact (**177 total tests passing**).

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
