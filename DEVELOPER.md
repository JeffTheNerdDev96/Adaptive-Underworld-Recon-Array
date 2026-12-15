# A.U.R.A. — Developer Guide

This guide covers the code structure, embedded data, build, and tests for the Standard Edition of Adaptive Underworld Recon Array (A.U.R.A.).

The Standard Edition is a Rust application built with `eframe`/`egui`. It makes no ESI calls and includes no AI or LLM code. The Python edition is a separate project: [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool).

---

## Screenshot workflow

The local Windows helper `tools/capture_screenshots.ps1` builds a separate copy under `tools/beta-gallery/` with fictional inputs from `tools/gallery_frame.rs`. Both files are local and git-ignored. The production crate contains no screenshot mode. Review the PNGs for personal paths, credentials and real messages before copying the selected captures to `docs/assets/`.

## Repository Layout

```text
<repo-root>/                        # Repository root (clone folder: Adaptive-Underworld-Recon-Array)
├── README.md, USER_GUIDE.md, ...   # Documentation
├── release/
│   ├── installers/                 # Platform install scripts (Windows, Linux, macOS)
│   └── builds/                     # Signed release binaries, archives & checksums (git-ignored)
├── docs/assets/                    # Screenshots used in README.md
├── tools/                          # Local build, release, screenshot, CI, lint, and test/debug tooling (git-ignored; not production source)
│   ├── build_release.ps1           # Windows build, Authenticode signing, packaging, and checksums
│   ├── capture_screenshots.ps1     # Stages screenshots for review in tools/beta-gallery/
│   └── test-debug/                 # Standalone test suite and debug CLI (`aura-debug`)
└── Adaptive-Underworld-Recon-Array/
    ├── Cargo.toml                  # Crate manifest (package: aura-rust, binary: aura)
    ├── build.rs                    # Builds data tables, icons and space backgrounds
    ├── assets/
    │   ├── brand/                  # app_icon.png, app_icon.ico, aura_mark.png
    │   └── fonts/                  # Orbitron-wght.ttf and its OFL license
    ├── data/                       # Source JSON datasets embedded at build time (see below)
    ├── src/
    │   ├── main.rs                 # Binary entry point: window setup, app icon, log cleanup
    │   ├── lib.rs                  # Library crate (aura_rust) exposing core, subsystems, ui
    │   ├── core/
    │   │   ├── alerts.rs           # Chimes, desktop notifications, global PTT key polling
    │   │   ├── config.rs           # AppConfig: atomic settings persistence (no credentials)
    │   │   ├── error_handler.rs    # AURA-ERR-xxxx codes, crash.log rotation, redaction, panic hook
    │   │   ├── events.rs           # Typed bounded EventBus for communication between tabs
    │   │   ├── eve_data.rs         # Split lazy SDE loaders (ships, modules, descriptions, market, PI, wormholes)
    │   │   ├── fast_hash.rs        # Zero-dependency FxHasher/FxHashMap/FxHashSet for internal tables
    │   │   ├── input_safety.rs     # Log file checks, incremental UTF-8/UTF-16 decoder
    │   │   ├── links.rs            # TeamSpeak join-link builder and scheme selection
    │   │   ├── paths.rs            # Config, data, and log directories; portable mode
    │   │   ├── version.rs          # App name, version (from Cargo.toml), and upstream URLs
    │   │   └── xml_parser.rs       # Streaming XML parser for XMPP (rejects DOCTYPE/ENTITY)
    │   ├── subsystems/
    │   │   ├── combat.rs           # Gamelog tailer, DPS windows, damage profile, EWAR, repairs, cap, mining
    │   │   ├── dogma_engine.rs     # Dogma attribute and effect engine (eve_dogma.json)
    │   │   ├── dscan.rs            # D-Scan parser, class grouping, snapshot diff
    │   │   ├── fitting.rs          # EFT parser, fit validation, fit calculations
    │   │   ├── fleet_comp.rs       # Fleet role classification and matchup heuristics
    │   │   ├── intel.rs            # Chatlog tailer, location tracking, threat parser, TTL
    │   │   ├── map.rs              # Stargate graph, route planning, and layout
    │   │   ├── utilities.rs        # Valuation, reprocessing, survey, killmail, PI
    │   │   ├── voip_mumble.rs      # Mumble client over TLS, Opus audio, audio devices
    │   │   ├── wormhole.rs         # Anokis chain model, mass and lifetime, probe parsing
    │   │   └── xmpp_chat.rs        # XMPP client over TLS, stanza dispatch, ping classifier
    │   └── ui/
    │       ├── app.rs              # Main window: header, tab bar, settings, credits, toasts, 144 Hz frame pacer
    │       ├── theme.rs            # Colors, button styles, Orbitron font
    │       ├── instruments.rs      # Navigation, cached textures, meters and standby graphics
    │       ├── sky_asset.rs        # Build-time procedural artwork
    │       └── tabs/               # One file per tab (10 tabs)
```

---

## Offline visuals

`build.rs` compiles `src/ui/sky_asset.rs` as a build module. It generates two 1024 x 512 RGB images in `OUT_DIR` using deterministic noise and geometry. The compiler embeds `curse.rgb` and `rift.rgb` with `include_bytes!`. Keep the generator in source control and leave the generated files in the build directory.

`src/ui/instruments.rs` loads each texture on first use and caches its handle in the egui context. It draws the tab icons, dial markings and segmented meters with the egui painter. `src/ui/theme.rs` embeds `assets/fonts/Orbitron-wght.ttf` and uses the bundled egui fallback fonts.

With dependencies cached, run `cargo build --offline --locked` and `cargo test --offline --locked` from the crate directory. Check both empty and populated views when changing standby graphics. Keep text and controls clear of the decoration at compact widths.

## Embedded Data

The larger datasets (`eve_map.json`, `eve_dogma.json`, `ships.json`, `modules.json`) are compiled at build time by `build.rs` into compact binary tables in `OUT_DIR` and embedded via `include_bytes!`, while the JSON tables (`market.json`, `market_prices.json`, `pi.json`, `wormhole.json`) are embedded via `include_str!`. The binary needs no data files at runtime, and all source `data/*.json` files remain untouched in the repository.

| File | Size of contents | Loaded by | Source |
| :--- | :--- | :--- | :--- |
| `eve_map.json` | 8,490 systems, 6,989 jumps (CSR binary table) | `subsystems/map.rs` | Fuzzwork conversion of CCP SDE |
| `ships.json` | 436 ship entries (`ship_database`) | `core/eve_data.rs` | Project data (see CREDITS.md) |
| `modules.json` | 4,065 canonical modules, rigs, and subsystems (descriptions split for lazy hover load) | `core/eve_data.rs` | Project data, CCP descriptions |
| `market.json` | 48 ore reprocessing entries, 113 baseline prices | `core/eve_data.rs` | Project baseline values |
| `market_prices.json` | 19,247 Jita 4-4 prices for published market types (retrieved 2026-12-12) | `core/eve_data.rs` | Fuzzwork market aggregates (CCP SDE type list) |
| `pi.json` | P0 to P4 recipes and tier volumes | `core/eve_data.rs` | Project data (see CREDITS.md) |
| `wormhole.json` | 19 wormhole types, 6 weather types, 8 canonical systems | `core/eve_data.rs` | Project data (see CREDITS.md) |
| `eve_dogma.json` | 7,585 types, 391 groups, 2,929 attributes, 2,899 effects (flat arena binary table) | `subsystems/dogma_engine.rs` | CCP SDE, Tranquility |

**Market price snapshot:** `market_prices.json` is generated offline, not at build time or at runtime. Its source is Fuzzwork market aggregates at station 60003760 (Jita 4-4) for published SDE types with a market group. Selection uses the Jita sell 5th-percentile price, then the sell minimum, then a buy-order fallback. To refresh it, replace the `prices` object in `data/market_prices.json` and update `retrieved`. No runtime network calls are added; the snapshot is merged into `MarketIndex` in `core/eve_data.rs` with curated minerals and the 113 baseline prices taking precedence. The type list comes from the CCP SDE `types.jsonl` at `https://sde.evetech.net/tranquility/latest/types.jsonl`; prices come from `https://market.fuzzwork.co.uk/aggregates/?station=60003760&types=<comma-separated type IDs>` (batches of 500 work well).

Every dataset is lazily initialized on first use via independent `OnceLock`s—cold startup on the default Intel tab does not load Dogma, modules, ships, market, PI, or wormhole tables until a tab or parser needs them.

Other deferred work:

- Audio device enumeration runs asynchronously off the UI thread (`request_refresh_audio_devices`) when the VOIP tab is opened or `connect()` is called.
- The Map subgraph is built on demand when the Map tab is opened (pilot jumps while on another tab record a pending focus instead of computing layout eagerly).
- Full module descriptions (`module_descriptions.bin`) load lazily on first Fitting tab hover tooltip.

---

## Network Surface

Only two modules open sockets:

- `subsystems/xmpp_chat.rs`: XMPP over TLS (STARTTLS on port 5222, Direct TLS on 5223).
- `subsystems/voip_mumble.rs`: Mumble over TLS (default port 64738).

Any other network call is a change to the security model. Update [SECURITY.md](SECURITY.md) and [LEGAL.md](LEGAL.md) when you make one.

Links in chat are opened by the operating system when the user clicks them. The application does not fetch them.

The VOIP tab can build a TeamSpeak join link (`ts3server://`, `tsserver://`, or `teamspeak://`) and open it with the installed TeamSpeak client. This is an OS handoff; A.U.R.A. does not connect to TeamSpeak. The link builder lives in `core/links.rs`.

### External programs

The application starts these external programs. None of them is a network client.

| Platform | Program | Used for | Code |
| :--- | :--- | :--- | :--- |
| macOS | `osascript` | Desktop notifications | `core/alerts.rs` |
| macOS | `pbpaste` | Reading the clipboard | `core/alerts.rs` |
| Linux | `notify-send` | Desktop notifications | `core/alerts.rs` |
| Linux | `wl-paste`, `xclip`, or `xsel` (first one found) | Reading the clipboard | `core/alerts.rs` |

On Windows, notifications and clipboard access call Win32 directly and start no program. Global push-to-talk key polling uses Win32 on Windows, `CGEventSourceKeyState` on macOS, and `libX11` loaded at run time on Linux.

Opening a TeamSpeak join link starts the installed TeamSpeak client through the OS; the app does not launch it directly.

---

## Threading and Data Flow

- A background log worker thread polls the Chatlogs and Gamelogs about every 250 ms, receives configuration changes from the UI, and sends batches of results back through `crossbeam-channel`. The UI drains those batches each frame in `poll_subsystems` (`ui/app.rs`).
- The XMPP and Mumble clients each run a session thread and send events to the UI through channels. Credentials are wrapped in `zeroize::Zeroizing` and zeroized when the thread exits.
- The Mumble client uses `cpal` audio streams for capture and playback.
- Global push-to-talk polling runs on a 50 Hz background thread (`spawn_ptt_poller` in `ui/app.rs`) while connected in PTT mode. `ui/tabs/voip_tab.rs` also checks the key for the on-screen Hold to Talk button.
- The app repaints on demand: the top-bar UTC clock schedules a 1 s repaint, the log worker requests a repaint when it sends a batch, and `schedule_periodic_repaints` schedules 2 s intel expiry/refresh, 80 ms VOIP level meters while the VOIP tab is open, and toast-expiry repaints.
- `FramePacer` in `ui/app.rs` caps active UI updates to 144 Hz (`MIN_FRAME_INTERVAL`, using a reusable Windows high-resolution waitable timer with `std::thread::sleep` fallback on other platforms) while returning immediately after idle periods.

---

## Build Requirements

| Platform | Requirements |
| :--- | :--- |
| All | **Rust 1.100.1** (minimum 1.100.1; `rust-toolchain.toml` pins it). Rust 1.100.0 is not supported because 1.100.1 fixes the Iterator inference regression. The crate uses edition 2024. The committed `Cargo.lock` includes dependencies that require Rust 1.88 or newer (1.89 on Linux via `rfd`/`ashpd`), all satisfied by 1.100.1. |
| Windows | MSVC build tools. TLS uses the Windows SChannel API, so no OpenSSL is needed. |
| Linux | `pkg-config` and development packages for OpenSSL (`libssl-dev`) and ALSA (`libasound2-dev`). `release/installers/install-linux.sh --install-deps` installs these on apt, dnf, pacman, and zypper systems. It also installs GTK 3, xkbcommon, Wayland, and XCB headers. |
| macOS | Xcode command line tools. TLS uses Security.framework. |

Release profile (`Cargo.toml`): `opt-level = 3`, `lto = "fat"`, `codegen-units = 1`, `strip = true`. Release builds are slow. Use `cargo build` for iteration.

---

## Build and Run

```bash
cd Adaptive-Underworld-Recon-Array

cargo build               # Debug build
cargo run --release       # Release build, then launch
cargo build --release     # Release binary only: target/release/aura(.exe)
```

---

## Tests and Debugging

Unit tests live alongside the core and subsystem modules in `Adaptive-Underworld-Recon-Array/src/` and run in any fresh clone:

```bash
cargo test --locked --manifest-path Adaptive-Underworld-Recon-Array/Cargo.toml
```

Extended integration, regression, and fuzz tests plus local debugging utilities live outside the production crate in `tools/test-debug/` (git-ignored).

Internal CI, lint, and formatting tooling lives in the git-ignored `tools/ci/` directory. Run the full private check suite with `tools/ci/check.ps1` on Rust 1.100.1. The public repository also has a basic self-contained workflow at `.github/workflows/ci.yml`; it runs fmt, clippy, build check, and unit tests without any private `tools/` dependency.

Run the extended test suite from the repository root:

```bash
cargo test --manifest-path tools/test-debug/Cargo.toml
```

Run the local debug CLI (`aura-debug`) from the repository root:

```bash
cargo run --manifest-path tools/test-debug/Cargo.toml -- sde
```

Test coverage in `tools/test-debug/tests/`:

- Opus framing and round trips (`rusty-opus`)
- XMPP stanza parsing, ping classification, and roster handling
- Alert cooldowns
- Anokis mass and lifetime
- Combat repairs, cap warfare, and mining cycles
- Map Ansiblex bridges and routing
- D-Scan threat objects
- Fleet composition parsing
- Dogma calculations against known values
- Security, stability, and boundary regressions (`regression_tests.rs`: XML/Mumble/protobuf fuzzing, >64 KiB log bursts, atomic config, NaN/overflow safety, and >500-message XMPP sequence tracking)

---

## Adding a Feature Checklist

1. Put the logic in `subsystems/` with no UI code. Add unit tests in the module (and integration/regression tests in `tools/test-debug/tests/` when available).
2. Put the UI in `ui/tabs/`. Keep the tab file focused on layout and input handling.
3. Pass cross-tab actions through `core/events.rs`.
4. Store only non-sensitive settings in `AppConfig`. Credentials must stay in memory.
5. If the feature sends or receives data over the network, update [SECURITY.md](SECURITY.md), [LEGAL.md](LEGAL.md), and this guide.
6. Add a CHANGELOG entry.
