# Changelog — A.U.R.A.

All notable changes to **Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition** are documented here. This edition is in active development as **`v1.0-beta` (`v1.0.0`)** for launch alongside the Python/AI edition ([A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool)).

---

## [v1.0-beta] — In Development (`v1.0.0`)

### 2026-12-02
- **Official CCP SDE Dogma Engine (`src/subsystems/dogma_engine.rs`, `src/subsystems/fitting.rs`):**
  - Replaced all class-baseline approximations, keyword guesses, and estimated stat tables with a full Dogma calculation engine backed directly by official CCP EVE Online Tranquility SDE data (`data/eve_dogma.json`, 2.60 MB embedded): **7,585 published types** including **428 fittable ships**, **4,065 modules/rigs/subsystems** (with official CCP descriptions), **1,017 charges/ammo/scripts**, **513 skills**, **154 drones**, **1,308 implants/boosters**, and **2,899 Dogma effect modifier graphs**.
  - Evaluates the complete EVE Dogma `modifierInfo` graph (`ItemModifier`, `LocationModifier`, `LocationGroupModifier`, `LocationRequiredSkillModifier`, `OwnerRequiredSkillModifier`, bidirectional module↔charge `otherID` links) in canonical EVE operator precedence (`PreAssign` → `PreMul` → `PreDiv` → `ModAdd` → `ModSub` → `PostMul` → `PostDiv` → `PostPercent` → `PostAssign`) with exact separate positive/negative stacking penalty chains $S(n) = e^{-(n-1)^2 / 7.1289}$ and Damage Control / Reactive Armor Hardener exemptions.
  - Added full **Skill Profile** evaluation across all 513 EVE skills (**All V** default, **All IV**, and **All 0**), **T3C Strategic Cruiser** dynamic subsystem slot/hardpoint modifiers (`slotModifier` & `hardPointModifierEffect`), exact Turret/Missile (with `missileDamageMultiplier` attr 212)/Drone DPS & Volley, Active/Passive Tank EHP/s, Omni + Lowest-Resist EHP, exact MWD/AB propulsion & signature bloom, targeting telemetry (Lock Range, Scan Resolution, Max Locked Targets, Sensor Strength), and an **event-driven closed-form capacitor simulator** (supporting Cap Booster injections).
  - Enforced exact CCP SDE fitting validation: CPU/PG/Calibration, Turret/Launcher hardpoints, dynamic rack slot limits, Rig size compatibility, and `maxGroupFitted`.
  - Refreshed `data/ships.json` (428 real ship profiles) and `data/modules.json` (4,065 real modules with official CCP descriptions).
- **Fitting Lab UI Parity (`src/ui/tabs/fitting_tab.rs`):**
  - Added **Skill Profile** dropdown (`Skills: All V` / `All IV` / `All 0`), **Subsystem** rack (`SUB`) and filter, **Booster** dropdown, **Offense & Tank** readout (Turret/Missile/Drone DPS, Volley, Tank EHP/s, Drone Bandwidth & Bay), **Lowest-Resist EHP**, **Warp Speed**, **Cold vs. Prop Speed**, and **Targeting** telemetry.
  - Added **right-click slot context menu** to load/unload exact SDE-compatible charges/ammo, toggle Overheat/Offline states, and unfit modules.
  - Expanded `src/tests.rs` with official CCP SDE Dogma verification tests (`test_real_sde_dogma_engine_accuracy`).
- **Codebase Notes & Comments Cleanup:**
  - Audited and refined inline comments and doc notes across 24 Rust source files (`src/core/`, `src/subsystems/`, `src/ui/`, `src/tests.rs`) for clarity, conciseness, and accuracy.
  - Corrected stale implementation notes (e.g., `native-tls` in `xmpp_chat.rs`, Dijkstra routing in `map.rs`, lookup/parsing notes in `eve_data.rs`, `utilities.rs`, `intel.rs`, and `wormhole.rs`), removed obsolete internal bug/tracker IDs and porting references, and added concise clarifying notes in `dogma_engine.rs` (stacking exemptions, drone control attribute, and closed-form capacitor recharge).

### 2026-11-30
- **UI & Visual Parity with `v1.0-beta` (Zero AI):**
  - Redesigned the desktop shell to match the Angel Cartel HUD layout: top status pill bar (`System · Region · Hull · Standard Edition`), folder-style connected 10-tab strip with crimson top accent bar, warm Burnt-Iron framed content pane, and Orbitron brand footer with GitHub / Report a bug links.
  - Matched all 10 non-AI tab layouts including the 3-column Fitting Lab (`HIGH`/`MED`/`LOW`/`RIG` visual slot racks, Shield/Armor/Hull bars, 4×3 EM/THM/KIN/EXP resist matrix), Map right sidebar (System Intel, BFS Route Planner, Map Legend), Combat Threat HUD damage profile bars & event tables, and full **Live Intel Radar Options** modal (channel filter modes, custom keywords, multibox client limit, character tracker, jump range, min alert level, debounce, TTL, and `Show in-range only` / `Desktop threat alerts` / `Hide System Clear (CLR)` toggles).
  - Captured and embedded real native Rust UI screenshots for all 10 tabs in `docs/assets/`.
- **2026 Offline SDE & Dogma Alignment:**
  - Verified 604 canonical modules (`data/modules.json`) and 48 ore reprocessing entries (`data/market.json`) match the refreshed 2026 upstream baseline.
  - Wired `cpu_bonus_pct`, `pg_bonus_pct`, `shield_hp_pct`, `armor_hp_pct`, and nested/flat `resists` deserialization on `CanonicalModule` (e.g. `Dread Guristas Co-Processor` +11.5% CPU output).
  - Updated Fitting Lab hardpoint classification (`breacher pod launcher` -> launcher; excluded `tuning system` and `radiation sink` from turrets) and capped EFT imports to 1 MiB.
- **Security & Parsing Hardening:**
  - **Intel Anti-Spoofing & Clear Negation:** Restricted `parse_location_line()` to `EVE System >` / header lines so Local player chat cannot spoof pilot location; prevented negated phrases (`not clear`, `unsafe`) and explicit hostile indicators (ships, cyno, bubble, counts > 1) from being misclassified as `CLEAR`; bounded `active_threats` to 200 entries with inline TTL pruning.
  - **Symlink & Stream Safety:** Added `is_safe_log_file()` symlink/regular-file checks for Chatlogs & Gamelogs, preserved split multi-byte UTF-8 sequences across chunk boundaries in `IncrementalLogDecoder`, and capped partial line buffers at 64 KiB.
  - **Numeric & Locale Parsing:** Preserved `1.250 AU` as decimal `1.25` while supporting European dot-thousands (`1.200 units`, `1.500 m`) via `parse_int_eu_safe()`.
  - **XMPP Hardening:** Added explicit **Direct TLS** (`5223`) toggle alongside `STARTTLS`, redacted JIDs from auth failure logs, rejected `<!DOCTYPE`/`<!ENTITY` XML declarations, added depth-counted `<message>` extraction for nested Carbons/MAM stanzas, and enforced RFC 6121 §2.1.6 sender validation on roster push IQs.
  - **Cross-Platform Log Discovery:** Added Steam Proton, Flatpak, and Lutris `EVE/logs` auto-detection fallback on Linux.
- **Repository & Documentation Cleanup:**
  - Standardized all branding to **Standard Edition** (base offline-first software, zero AI) across source, UI, and documentation (`README.md`, `CREDITS.md`, `LEGAL.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`).
  - Reorganized the repository with a docs-only root, all Rust source/assets/data inside `Adaptive-Underworld-Recon-Array/`, and local dev tooling/artifacts isolated in git-ignored `tools/`.

### 2026-11-28
- **Standard Edition Initial Port (Native Rust, Base AI-Free Software):** Rewrote [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) in native Rust (`eframe`/`egui`) as the base Standard Edition — offline-first, zero ESI calls, zero AI or local models, with embedded offline SDE JSON datasets (`eve_map.json`, `ships.json`, `modules.json`, `market.json`, `pi.json`, `wormhole.json`) and Angel Cartel HUD theme.
- **Complete Removal of All AI Features:** Removed `subsystems/ai/`, local Phi-4 Mini / `llama.cpp` bootstrap, GPU/NPU hardware profile detection, OCR/document ingestion, the `A.U.R.A. Chat` tab, and all "Ask A.U.R.A." neural handover buttons.
- **All 10 Non-AI Subsystems & Tabs Preserved:**
  1. Live Intel Radar (UTF-16/UTF-8 incremental decoding, multi-word systems, Local priority, TTL expiration)
  2. Combat Threat HUD (10s/30s/60s rolling DPS, 4-tier damage profile, incoming vs. outgoing EWAR)
  3. D-Scan (class grouping + `DScanSnapshotDiff`)
  4. Composition (friendly vs. hostile role breakdowns & matchup heuristics)
  5. Map (interactive 2D stargate bubble graph, force layout, BFS/Dijkstra router, system avoidance)
  6. Anokis (wormhole chain tree, statics, mass/lifetime, weather effects, probe scanner ingestion, JSON save/load)
  7. Utilities (Cargo Valuation, exact-first Reprocessing, Survey Scanner, Killmail -> EFT, PI Calculator, Market Index)
  8. Fitting (EFT import/export + Dogma stacking penalties, EHP, cap stability, mobility, implants, boosters, weather)
  9. XMPP (mandatory STARTTLS/Direct TLS via `native-tls`, MUC rooms, ping urgency classification, volatile RAM-only credentials)
  10. VOIP (Mumble TLS protobuf client via `native-tls`, channel tree, PTT, mute/deafen, `cpal` device picker & live mic meter, volatile RAM-only credentials)
