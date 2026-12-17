# Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition

> [!NOTE]
> **Beta 2 (`v1.0.0-beta-2`)** — See the [changelog](CHANGELOG.md), [screenshot gallery](#screenshots), and [user guide](USER_GUIDE.md).

## About A.U.R.A.

**Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition** is an unofficial, offline-first tactical companion for EVE Online, built in Rust with `eframe`/`egui` (`v1.0.0-beta-2`).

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
- Opens TeamSpeak join links in your installed TeamSpeak client only when you click **Open in TeamSpeak...**. It does not connect to TeamSpeak itself.
- Does not inject into the game process, read game memory, send input, or control the client.
- Reads the clipboard only when you click a paste button. While connected to Mumble in push-to-talk mode, it checks whether your push-to-talk key is held. See [SECURITY.md](SECURITY.md).

---

## Tabs

| Tab | Function | Input |
| :--- | :--- | :--- |
| **Live Intel Radar** | Pairs a threat feed with a one-jump network and configurable alerts. | Chat log files, or pasted lines |
| **Combat Threat HUD** | Shows incoming and outgoing DPS, damage by type, EWAR, repairs, and cap warfare. | Gamelog files, or pasted lines |
| **D-Scan** | Groups D-Scan results by ship class, flags threats, and compares snapshots. | Pasted D-Scan |
| **Composition** | Compares a friendly fleet to a hostile D-Scan by role. | Pasted fleet and D-Scan text |
| **Map** | 2D stargate map with route planning and an intel overlay. | Built-in map data |
| **Anokis** | Wormhole chain tracking: mass, lifetime, statics, and weather. Saves and loads chains as JSON. | Manual entry, probe scanner paste |
| **Utilities** | Cargo valuation, reprocessing, mining ledger, killmail to EFT, planetary industry, and price lookup. | Pasted text, built-in data |
| **Fitting** | Full-width EFT editing, layer resistances, EHP, DPS and capacitor statistics. | EFT text, UI |
| **XMPP** | Alliance chat over TLS. Classifies broadcast pings by urgency. | XMPP account |
| **VOIP** | Mumble voice and text chat over TLS, plus a TeamSpeak launch shortcut. | Mumble server account, or a TeamSpeak server address |

Details for each tab: [USER_GUIDE.md](USER_GUIDE.md).

---

## Screenshots

Beta 2 uses an Angel Cartel interface. The Khizriel-inspired night palette pairs dark brown panels with copper trim and muted sand text. The crimson tab shows which tool is open. In wider windows, **RADAR** and **COMBAT** show which log watchers are running, even when you switch tabs.

The executable includes the Orbitron font, vector icons and both space backgrounds. The build generates the planetary horizon and Anokis rift locally. Viewing them requires no connection or asset downloads.

Select a screenshot to open it at full size. These 20 screenshots use fictional reports, fleets, contacts and messages. No chat or voice server was connected. A normal installation starts with monitoring off, an empty Anokis chain and no fitted ship.

<table>
<tr>
<td align="center"><a href="docs/assets/live-intel-radar.png"><img src="docs/assets/live-intel-radar.png" width="440" alt="Twelve sample reports and the local stargate network"><br><b>Live Intel Radar</b></a><br>Twelve sample reports and the local stargate network</td>
<td align="center"><a href="docs/assets/combat-hud.png"><img src="docs/assets/combat-hud.png" width="440" alt="Simulated gamelog events and a separate engagement warning"><br><b>Combat Threat HUD</b></a><br>Simulated gamelog events and a separate engagement warning</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/dscan-tool.png"><img src="docs/assets/dscan-tool.png" width="440" alt="Scan results grouped by ship class"><br><b>D-Scan</b></a><br>Scan results grouped by ship class</td>
<td align="center"><a href="docs/assets/comp-tool.png"><img src="docs/assets/comp-tool.png" width="440" alt="Friendly and hostile fleets with side-by-side results"><br><b>Composition</b></a><br>Friendly and hostile fleets with side-by-side results</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/map-tool.png"><img src="docs/assets/map-tool.png" width="440" alt="A route from Jita to Urlen with intel on nearby systems"><br><b>Map</b></a><br>A route from Jita to Urlen with intel on nearby systems</td>
<td align="center"><a href="docs/assets/wh-tool.png"><img src="docs/assets/wh-tool.png" width="440" alt="An example chain with three probe signatures"><br><b>Anokis</b></a><br>An example chain with three probe signatures</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/utilities-tool.png"><img src="docs/assets/utilities-tool.png" width="440" alt="Cargo appraisal with seven mineral stacks"><br><b>Utilities</b></a><br>Cargo appraisal with seven mineral stacks</td>
<td align="center"><a href="docs/assets/fitting-tool.png"><img src="docs/assets/fitting-tool.png" width="440" alt="A loaded fit with effective HP and resistances by layer"><br><b>Fitting</b></a><br>A loaded fit with effective HP and resistances by layer</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/xmpp-tool.png"><img src="docs/assets/xmpp-tool.png" width="440" alt="Fictional roster and logistics messages"><br><b>XMPP</b></a><br>Fictional roster and logistics messages</td>
<td align="center"><a href="docs/assets/voip-tool.png"><img src="docs/assets/voip-tool.png" width="440" alt="Sample channels, text chat and push-to-talk controls"><br><b>VOIP</b></a><br>Sample channels, text chat and push-to-talk controls</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/radar-options.png"><img src="docs/assets/radar-options.png" width="440" alt="Log directory, channel filters and proximity settings"><br><b>Radar Options</b></a><br>Log directory, channel filters and proximity settings</td>
<td align="center"><a href="docs/assets/radar-compact.png"><img src="docs/assets/radar-compact.png" width="440" alt="Radar in a smaller window with monitoring paused"><br><b>Compact Radar</b></a><br>Radar in a smaller window with monitoring paused</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/fitting-eft.png"><img src="docs/assets/fitting-eft.png" width="440" alt="The full-width text editor with an example fit"><br><b>EFT editor</b></a><br>The full-width text editor with an example fit</td>
<td align="center"><a href="docs/assets/fitting-breakdown.png"><img src="docs/assets/fitting-breakdown.png" width="440" alt="Volley, damage contributions, tank and drone capacity"><br><b>Fitting breakdown</b></a><br>Volley, damage contributions, tank and drone capacity</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/standby.png"><img src="docs/assets/standby.png" width="440" alt="Planetary horizon with both watchers off"><br><b>Radar standby</b></a><br>Planetary horizon with both watchers off</td>
<td align="center"><a href="docs/assets/combat-empty.png"><img src="docs/assets/combat-empty.png" width="440" alt="Empty event feed below sample combat metrics"><br><b>Combat event feed</b></a><br>Empty event feed below sample combat metrics</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/scan-empty.png"><img src="docs/assets/scan-empty.png" width="440" alt="Directional scan display before pasting a scan"><br><b>D-Scan standby</b></a><br>Directional scan display before pasting a scan</td>
<td align="center"><a href="docs/assets/voice-empty.png"><img src="docs/assets/voice-empty.png" width="440" alt="Empty message pane beside a sample channel list"><br><b>VOIP channel text</b></a><br>Empty message pane beside a sample channel list</td>
</tr>
<tr>
<td align="center"><a href="docs/assets/killmail-example.png"><img src="docs/assets/killmail-example.png" width="440" alt="A sample killmail beside its EFT preview, with the report details below"><br><b>Killmail Importer & EFT</b></a><br>A sample killmail beside its EFT preview, with the report details below</td>
<td align="center"><a href="docs/assets/settings.png"><img src="docs/assets/settings.png" width="440" alt="Grouped controls for logs, alerts, display and push to talk"><br><b>Settings</b></a><br>Grouped controls for logs, alerts, display and push to talk</td>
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
| Windows | `.\release\installers\install-windows.cmd` | `-DesktopShortcut`, `-SkipBuild`, `-Uninstall` | `%LOCALAPPDATA%\Programs\AURA-Standard` |
| Linux | `bash release/installers/install-linux.sh` | `--install-deps` (installs system packages with sudo), `--uninstall` | `~/.local/bin`, plus a desktop entry and icon under `~/.local/share` |
| macOS | `bash release/installers/install-macos.sh` | `--system`, `--uninstall` | `~/Applications/AURA.app`, or `/Applications/AURA.app` with `--system` |

None of the scripts needs administrator rights, except `--install-deps` on Linux and `--system` on macOS if the folder is not writable. The Windows uninstall keeps your settings.

**Windows PowerShell** can block direct execution of `install-windows.ps1` before installation starts. If you see “running scripts is disabled,” double-click `install-windows.cmd` or run this from the repository root in PowerShell.

```powershell
.\release\installers\install-windows.cmd -DesktopShortcut
```

The launcher runs the adjacent PowerShell script with a process-only execution policy and keeps errors visible. Your user and machine policies stay unchanged.

If `link.exe` is missing, the script can use an installed GNU Rust toolchain matching the active MSVC version and architecture. For this release on x64, install it with `rustup toolchain install 1.100.1-x86_64-pc-windows-gnu`, or install Visual Studio Build Tools with **Desktop development with C++**.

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
- **Versioning:** Major beta reworks follow `v1.0.0-beta-2`, `v1.0.0-beta-3`, and so on. Version numbering will reset to `v1.0.0` at full production release.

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
