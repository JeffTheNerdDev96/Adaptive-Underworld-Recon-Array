# Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition

A.U.R.A. is an unofficial desktop tool for EVE Online, written in Rust with `eframe`/`egui`. Version 1.0.0-beta.

This is the **Standard Edition**. It has no AI, LLM, or local model features. The Python edition with an AI copilot is a separate project: [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool).

A.U.R.A. is not affiliated with, endorsed by, or sponsored by Fenris Creations, FC Games, or CCP. EVE Online and related marks are trademarks of Fenris Creations.

---

## What It Does

- Works offline. It makes no ESI calls, sends no telemetry, and uses no AI.
- Reads EVE chat logs and gamelogs from disk. It only reads them.
- Parses text you paste or copy from the game: D-Scan, probe scanner, killmails, cargo, and fittings.
- Opens network connections only when you connect to an XMPP or Mumble server yourself. Both connections use TLS.
- Does not inject into the game process, read game memory, send input, or control the client.
- Reads the clipboard only when you click a paste button. While connected to Mumble in push-to-talk mode, it checks whether your push-to-talk key is held. See [SECURITY.md](SECURITY.md).

---

## Tabs

| Tab | Function | Input |
| :--- | :--- | :--- |
| **Live Intel Radar** | Classifies intel reports by threat level and alerts on hostiles within jump range. | Chat log files, or pasted lines |
| **Combat Threat HUD** | Shows incoming and outgoing DPS, damage by type, EWAR, repairs, and cap warfare. | Gamelog files, or pasted lines |
| **D-Scan** | Groups D-Scan results by ship class, flags threats, and compares snapshots. | Pasted D-Scan |
| **Composition** | Compares a friendly fleet to a hostile D-Scan by role. | Pasted fleet and D-Scan text |
| **Map** | 2D stargate map with route planning and an intel overlay. | Built-in map data |
| **Anokis** | Wormhole chain tracking: mass, lifetime, statics, and weather. Saves and loads chains as JSON. | Manual entry, probe scanner paste |
| **Utilities** | Cargo valuation, reprocessing, mining ledger, killmail to EFT, planetary industry, and price lookup. | Pasted text, built-in data |
| **Fitting** | EFT fitting with Dogma calculations for CPU, PG, EHP, DPS, and capacitor. | EFT text, UI |
| **XMPP** | Alliance chat over TLS. Classifies broadcast pings by urgency. | XMPP account |
| **VOIP** | Mumble voice and text chat over TLS. | Mumble server account |

Details for each tab: [USER_GUIDE.md](USER_GUIDE.md).

---

## Screenshots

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

## Data Embedded in the Binary

The following files in `Adaptive-Underworld-Recon-Array/data/` are compiled into the executable:

- `eve_map.json`: solar systems and stargate jumps (Fuzzwork / CCP SDE)
- `eve_dogma.json`: CCP SDE Dogma types, groups, attributes, and effects (Tranquility)
- `ships.json`: ship profiles and role doctrines
- `modules.json`: 4,065 modules, rigs, and subsystems
- `market.json`: baseline prices and ore reprocessing table
- `pi.json`: planetary industry recipes
- `wormhole.json`: wormhole types, weather, and canonical wormhole systems

The embedded data is a snapshot. It does not update from live market data or patch changes.

---

## Install

### Build from source

Requires Rust 1.85 or newer (edition 2024).

```bash
git clone https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array.git
cd Adaptive-Underworld-Recon-Array/Adaptive-Underworld-Recon-Array

cargo run --release
```

The binary is written to `Adaptive-Underworld-Recon-Array/target/release/`. On Windows it is `aura.exe`.

Linux and macOS build requirements are listed in [DEVELOPER.md](DEVELOPER.md). Programs needed at run time on Linux (clipboard, notifications) are listed in [USER_GUIDE.md](USER_GUIDE.md#requirements).

### Installer scripts

Run these from the repository root. They build from source, so Rust (`cargo`) must be installed. macOS also needs the Xcode Command Line Tools. Windows `-SkipBuild` installs a binary you already built.

| Platform | Command | Options | Installs to |
| :--- | :--- | :--- | :--- |
| Windows | `.\installers\install-windows.ps1` | `-DesktopShortcut`, `-SkipBuild`, `-Uninstall` | `%LOCALAPPDATA%\Programs\AURA-Standard` |
| Linux | `./installers/install-linux.sh` | `--install-deps` (installs system packages with sudo), `--uninstall` | `~/.local/bin`, plus a desktop entry and icon under `~/.local/share` |
| macOS | `./installers/install-macos.sh` | `--system`, `--uninstall` | `~/Applications/AURA.app`, or `/Applications/AURA.app` with `--system` |

None of the scripts needs administrator rights, except `--install-deps` on Linux and `--system` on macOS if the folder is not writable. The Windows uninstall keeps your settings.

### Portable mode

Set `AURA_PORTABLE=1`. Config, data, and logs are then stored in folders next to the executable instead of the user profile.

---

## Tests

Both commands start from the crate folder, `Adaptive-Underworld-Recon-Array/Adaptive-Underworld-Recon-Array`.

```bash
# Unit tests (src/tests.rs)
cargo test

# Integration tests (separate crate in test/)
cd test
cargo test
```

`cargo test` in the crate root runs only the unit tests. The integration tests in `test/` run only when you run `cargo test` inside `test/`. Run both before a release.

---

## Documentation

- [USER_GUIDE.md](USER_GUIDE.md): how to use each tab and setting
- [DEVELOPER.md](DEVELOPER.md): code structure, data, and build details
- [SECURITY.md](SECURITY.md): security and privacy behavior
- [LEGAL.md](LEGAL.md): license, trademarks, and disclaimers
- [CONTRIBUTING.md](CONTRIBUTING.md): how to contribute
- [CHANGELOG.md](CHANGELOG.md): release history
- [CREDITS.md](CREDITS.md): data sources, libraries, and acknowledgements

---

## License

A.U.R.A. is free software licensed under the [GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE).
