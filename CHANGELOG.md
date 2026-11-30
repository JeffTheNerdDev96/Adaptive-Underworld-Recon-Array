# Changelog — A.U.R.A.

## v1.0.1 (2026-11-30) — `v1.0-beta` Upstream Parity & Security Hardening
Brought over applicable non-AI improvements, security patches, and parsing fixes from [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) (`v1.0-beta`):

- **2026 Offline SDE & Dogma Alignment:**
  - Verified 604 canonical modules (`data/modules.json`) and 48 ore reprocessing entries (`data/market.json`) match the refreshed 2026 upstream baseline.
  - Wired `cpu_bonus_pct`, `pg_bonus_pct`, `shield_hp_pct`, `armor_hp_pct`, and `resists` deserialization on `CanonicalModule` (e.g. `Dread Guristas Co-Processor` +11.5% CPU output).
  - Updated Fitting Lab hardpoint classification (`breacher pod launcher` -> launcher; excluded `tuning system` and `radiation sink` from turrets) and capped EFT imports to 1 MiB.
- **Security & Parsing Hardening:**
  - **Intel Anti-Spoofing & Clear Negation:** Restricted `parse_location_line()` to `EVE System >` / header lines so Local player chat cannot spoof pilot location; prevented negated phrases (`not clear`, `unsafe`) and explicit hostile indicators (ships, cyno, bubble, counts > 1) from being misclassified as `CLEAR`; bounded `active_threats` to 200 entries with inline TTL pruning.
  - **Symlink & Stream Safety:** Added `is_safe_log_file()` symlink/regular-file checks for Chatlogs & Gamelogs, preserved split multi-byte UTF-8 sequences across chunk boundaries in `IncrementalLogDecoder`, and capped partial line buffers at 64 KiB.
  - **Numeric & Locale Parsing:** Preserved `1.250 AU` as decimal `1.25` while supporting European dot-thousands (`1.200 units`, `1.500 m`) via `parse_int_eu_safe()`.
  - **XMPP Hardening:** Added explicit **Direct TLS** (`5223`) toggle alongside `STARTTLS`, redacted JIDs from auth failure logs, rejected `<!DOCTYPE`/`<!ENTITY` XML declarations, added depth-counted `<message>` extraction for nested Carbons/MAM stanzas, and enforced RFC 6121 §2.1.6 sender validation on roster push IQs.
  - **Cross-Platform Log Discovery:** Added Steam Proton, Flatpak, and Lutris `EVE/logs` auto-detection fallback on Linux.

## v1.0.0 (2026-11-28)
- **Standard Edition Launch (Native Rust, Base AI-Free Software)**: Adaptive Underworld Recon Array is your all-in-one EVE Online tool — rewritten in native Rust (`eframe`/`egui`) from [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) as the standard edition: the base offline-first tactical companion with zero ESI calls and no extra AI enhancements or local models, with embedded offline SDE JSON datasets (`eve_map.json`, `ships.json`, `modules.json`, `market.json`, `pi.json`, `wormhole.json`) and Angel Cartel HUD theme.
- **Complete Removal of All AI Features**: Removed `subsystems/ai/`, local Phi-4 Mini / `llama.cpp` bootstrap, GPU/NPU hardware profile detection, OCR/document ingestion, the `A.U.R.A. Chat` tab, and all "Ask A.U.R.A." neural handover buttons.
- **All 10 Non-AI Subsystems & Tabs Preserved**:
  1. Live Intel Radar (with UTF-16/UTF-8 incremental decoding, multi-word systems, Local priority, and TTL expiration)
  2. Combat & Threat HUD (10s/30s/60s rolling DPS, 4-tier damage profile, incoming vs. outgoing EWAR)
  3. D-Scan (class grouping + `DScanSnapshotDiff`)
  4. Composition (friendly vs. hostile role breakdowns & matchup heuristics)
  5. Map (interactive 2D stargate bubble graph, force layout, BFS/Dijkstra router, system avoidance)
  6. Anokis (wormhole chain tree, statics, mass/lifetime, weather effects, probe scanner ingestion, JSON save/load)
  7. Utilities (Cargo Valuation, exact-first Reprocessing, Survey Scanner, Killmail -> EFT, PI Calculator, Market Index)
  8. Fitting (EFT import/export + Dogma stacking penalties, EHP, cap stability, mobility, implants, boosters, weather)
  9. XMPP (mandatory STARTTLS via `native-tls`, MUC rooms, ping urgency classification, volatile RAM-only credentials)
  10. VOIP (Mumble TLS protobuf client via `native-tls`, channel tree, PTT, mute/deafen, `cpal` device picker & live mic meter, volatile RAM-only credentials)
