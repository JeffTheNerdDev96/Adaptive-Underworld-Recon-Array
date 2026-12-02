# A.U.R.A. — User Guide

This guide covers daily operations for **Adaptive Underworld Recon Array (A.U.R.A.)** — your all-in-one EVE Online tool. This is the **standard edition**: the base native Rust, offline-first tactical companion with zero ESI calls and no extra AI enhancements or local models (the same project as the Python/AI edition at [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool), in Rust with all AI features removed).

## First-Time Setup

1. Launch `aura.exe` (or run `cargo run --release`).
2. Click **⚙ Settings** in the top bar and confirm your **EVE Logs Directory** (auto-detected at `Documents/EVE/logs` on Windows).
3. Adjust **Intel TTL (minutes)** and **Default Alert Hops**, then click **Save Settings**.

## Tab Operations

1. **Live Intel Radar**: Click **Start Log Tailing** to monitor your `Chatlogs/` folder. Local channel updates automatically sync your pilot's solar system and hop distances. Click any active threat system name to jump straight to it on the **Map** tab.
2. **Combat & Threat HUD**: Click **Start Gamelog Tailer** to monitor `Gamelogs/`. View rolling 10s/30s/60s incoming & outgoing DPS, incoming 4-tier damage profile bars, and active incoming EWAR tags. You can also paste raw gamelog lines for offline analysis.
3. **D-Scan**: Press `Ctrl+A`, `Ctrl+C` in EVE's Directional Scanner and paste into the left pane. Use **Snapshot Diff** to compare consecutive scans and immediately spot newly arrived or departed hulls.
4. **Composition**: Paste friendly fleet comp / D-Scan on the left and hostile D-Scan on the right to see role breakdowns and local matchup heuristics.
5. **Map**: Drag to pan, scroll to zoom, and click any solar system node to re-center. Use the left panel for BFS/Dijkstra route planning and system avoidance. Systems with active intel threats are highlighted with a crimson alert ring.
6. **Anokis**: Track J-Space wormhole chains, static exits, mass/lifetime status, and environmental weather effects. Paste EVE Probe Scanner output to populate cosmic signatures. Save and reload chains as JSON files.
7. **Utilities**: Switch between *Cargo & Loot*, *Reprocessing*, *Survey & Mining*, *Killmail -> EFT*, *Planetary Industry*, and *Market Index*. Killmails parsed into EFT format can be sent straight to the **Fitting** tab with one click.
8. **Fitting**: Full official CCP SDE Dogma engine (428 ships, 4,065 modules/rigs/subsystems, 1,017 charges, 513 skills, 154 drones). Import/export EFT fits, select skill profiles (**All V / All IV / All 0**), right-click fitted slots to load charges/ammo or toggle Overheat/Offline, and inspect live CPU/PG/Calibration, Omni & Lowest EHP, Turret/Missile/Drone DPS & Volley, Active/Passive Tank EHP/s, event-driven capacitor simulation, mobility, targeting, pirate implants, combat boosters, and J-Space weather.
9. **XMPP**: Enter your JID and password (held in volatile RAM only, never saved) to connect via mandatory STARTTLS, join MUC broadcast rooms, and receive urgency-tagged fleet pings.
10. **VOIP**: Enter your Mumble server details (ephemeral RAM-only credentials), double-click channels to join, use Hold-to-Talk or Mute/Deafen controls, monitor your live mic level meter, and send channel text messages.
