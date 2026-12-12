# Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition

> [!NOTE]
> This Rust build is the most advanced, stable, and feature-complete edition of A.U.R.A. It usually leads the Python edition, which is still in development and may eventually become an optional sidecar add-on to this app instead of a standalone application.

## About A.U.R.A.

**Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition** is an unofficial, offline-first tactical companion for EVE Online, built in Rust with `eframe`/`egui`. Current release: `v1.0.0-beta`.

This is the **Standard Edition**: no AI, LLM, or local model features. The Python edition with an AI copilot is a separate project: [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool).

It brings the tools a capsuleer actually uses into one native desktop app:

- **Live Intel Radar** — classifies chat intel by threat and alerts on hostiles within jump range.
- **Combat Threat HUD** — live DPS, damage profiles, EWAR, repairs, and cap warfare from gamelogs.
- **D-Scan & Composition** — groups scan results by hull class and compares friendly vs. hostile fleet roles.
- **Map & Anokis** — 2D stargate routing with intel overlays and wormhole chain tracking.
- **Utilities & Fitting** — cargo valuation, reprocessing, mining ledger, killmail-to-EFT, PI, and a Dogma-backed fitting lab.
- **XMPP & VOIP** — alliance chat, Mumble voice over TLS, and a TeamSpeak join-link shortcut.

**Private by design:** no ESI calls, no telemetry, no AI/LLM features, and no game-process injection. A.U.R.A. reads local chat/gamelogs and text you paste. The only network connections are the XMPP and Mumble servers you choose.

A.U.R.A. is not affiliated with, endorsed by, or sponsored by Fenris Creations, FC Games, or CCP. EVE Online and related marks are trademarks of Fenris Creations. Licensed under AGPL-3.0-or-later.

---

## What It Does

- Works offline. It makes no ESI calls, sends no telemetry, and uses no AI.
- Reads EVE chat logs and gamelogs from disk. It only reads them.
- Parses text you paste or copy from the game: D-Scan, probe scanner, killmails, cargo, and fittings.
- Opens network connections only when you connect to an XMPP or Mumble server yourself. Both connections use TLS.
- Opens TeamSpeak join links in your installed TeamSpeak client only when you click **Open TeamSpeak**. It does not connect to TeamSpeak itself.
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
| **VOIP** | Mumble voice and text chat over TLS, plus a TeamSpeak launch shortcut. | Mumble server account, or a TeamSpeak server address |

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
- `market_prices.json`: 19,247-item Jita 4-4 price snapshot used by cargo/loot appraisal (Fuzzwork aggregates, 2026-12-12)
- `pi.json`: planetary industry recipes
- `wormhole.json`: wormhole types, weather, and canonical wormhole systems

The embedded data is a snapshot. It does not update from live market data or patch changes. In particular, the market price snapshot is a point-in-time capture and is not live market data.

---

## Install

### Build from source

Use Rust 1.100.1 or newer (the repository pins 1.100.1 in `rust-toolchain.toml`; 1.100.0 is not supported because 1.100.1 fixes the Iterator inference regression). See [build requirements](DEVELOPER.md#build-requirements) for platform dependencies.

```bash
git clone https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array.git
cd Adaptive-Underworld-Recon-Array/Adaptive-Underworld-Recon-Array  # repo root -> crate folder

cargo run --release
```

The binary is written to the crate's `target/release/` folder. On Windows it is `aura.exe`.

Linux and macOS build requirements are listed in [DEVELOPER.md](DEVELOPER.md). Programs needed at run time on Linux (clipboard, notifications) are listed in [USER_GUIDE.md](USER_GUIDE.md#requirements).

### Installer scripts

Run these from the repository root. They build from source, so Rust (`cargo`) must be installed. macOS also needs the Xcode Command Line Tools. Windows `-SkipBuild` installs a binary you already built.

| Platform | Command | Options | Installs to |
| :--- | :--- | :--- | :--- |
| Windows | `.\release\installers\install-windows.ps1` | `-DesktopShortcut`, `-SkipBuild`, `-Uninstall` | `%LOCALAPPDATA%\Programs\AURA-Standard` |
| Linux | `bash release/installers/install-linux.sh` | `--install-deps` (installs system packages with sudo), `--uninstall` | `~/.local/bin`, plus a desktop entry and icon under `~/.local/share` |
| macOS | `bash release/installers/install-macos.sh` | `--system`, `--uninstall` | `~/Applications/AURA.app`, or `/Applications/AURA.app` with `--system` |

None of the scripts needs administrator rights, except `--install-deps` on Linux and `--system` on macOS if the folder is not writable. The Windows uninstall keeps your settings.

### Portable mode

Set `AURA_PORTABLE=1`. Config, data, and logs are then stored in folders next to the executable instead of the user profile.

---

## Tests

From the repository root, run the unit tests:

```bash
cargo test --locked --manifest-path Adaptive-Underworld-Recon-Array/Cargo.toml
```

The separate integration-test crate is local and is not included in a fresh clone. See [Developer Guide: Tests and Debugging](DEVELOPER.md#tests-and-debugging).

---

## Roadmap & Future

### Project History

- **April 2026 (Early Alpha, Python Proof of Concept):** Started in Python as a proof of concept, pulling together ideas from earlier GitHub projects (`pybrowser`, `fitting nerd of eve`) and private chatbot-interface experiments.
- **Late August 2026 (Public Alpha):** Moved into public alpha development and testing alongside private testers.
- **Late November 2026 (In-Dev Beta & Rust Rebuild):** Started In-Dev Beta and introduced the first public showcase of this Rust rebuild, applying lessons learned from the Python version.

### Rust & Python Direction

- The Rust Standard Edition excludes AI by design and is the core deterministic base application. The Python edition grew out of earlier experiments and AI integrations.
- Both editions will ship full betas, so AI development stays independent of the Rust application.
- The two editions may remain separate standalone apps. The Python edition may also become an optional sidecar add-on to the Rust application. User feedback, support, and development progress will decide the direction.

### Platform Support

- Both editions support **Windows** and **Linux**. This Rust edition also supports **macOS**. The separate Linux repository has been discontinued.
- **macOS note:** macOS builds are not actively tested yet; only the build and packaging paths are in place. Testing will expand as full production release approaches, alongside **Windows 11**, **Fedora**, and **Ubuntu**. macOS users are welcome to report issues.

### Release Timeline & Versioning

- **Full Production Beta:** Expected by the end of December 2026 or early January 2027.
- **Beta Window:** 3 to 6 months of planned beta development.
- **Versioning:** Major beta reworks will be released as `v1.0.0-beta2`, `v1.0.0-beta3`, and so on. Version numbering will reset to `v1.0.0` at full production release.

---

## Documentation

- [USER_GUIDE.md](USER_GUIDE.md): how to use each tab and setting
- [DEVELOPER.md](DEVELOPER.md): code structure, data, and build details
- [SECURITY.md](SECURITY.md): security and privacy behavior
- [LEGAL.md](LEGAL.md): license, trademarks, and disclaimers
- [CONTRIBUTING.md](CONTRIBUTING.md): how to contribute
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md): community standards
- [CHANGELOG.md](CHANGELOG.md): release history
- [CREDITS.md](CREDITS.md): data sources, libraries, and acknowledgements

---

## License

A.U.R.A. is free software licensed under the [GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE).
