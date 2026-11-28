# Changelog — A.U.R.A.

## v1.0.0 (2026-11-28)
- **Main Edition Launch (Native Rust, AI-Free)**: Adaptive Underworld Recon Array is your all-in-one EVE Online tool — rewritten in native Rust (`eframe`/`egui`) from [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool) as the main edition: an offline-first tactical companion with zero ESI calls and no AI or local models, with embedded offline SDE JSON datasets (`eve_map.json`, `ships.json`, `modules.json`, `market.json`, `pi.json`, `wormhole.json`) and Angel Cartel HUD theme.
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
