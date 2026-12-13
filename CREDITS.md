# Credits & Acknowledgements

**Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition**  
Angel Cartel Cybernetics Division | Product Version: `v1.0.0-beta-2` (Native Rust, AI-Free)<br>
Author & Lead Maintainer: **JeffTheNerdDev96**

A.U.R.A. is an unofficial, fan-made tactical companion for EVE Online. This repository is the **base standard edition** (native Rust, zero AI/LLM) of the same A.U.R.A. project as [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool). It exists thanks to the open-source community, game data contributors, and third-party developer ecosystem listed below.

---

## 1. Project Creator & Maintainers

| Role | Name | Contribution |
| :--- | :--- | :--- |
| **Lead Architect & Developer** | **JeffTheNerdDev96** | Design, implementation, and ongoing maintenance of A.U.R.A. |
| **Project Concept** | **JeffTheNerdDev96** | Offline-first tactical recon array, wormhole mapper, Dogma fitting lab, and alliance comms companion for New Eden capsuleers |

---

## 2. EVE Online & Game Data

**EVE Online**, the **EVE logo**, and related marks are trademarks of **Fenris Creations** (FC Games / formerly CCP Games / CCP hf). All rights are reserved worldwide. All other trademarks are the property of their respective owners. EVE Online, the EVE logo, and all associated logos, designs, artwork, screenshots, character models, hulls, storylines, world lore, and game mechanics are the intellectual property of Fenris Creations.

A.U.R.A. is an unofficial, community-developed, fan-made tactical companion. It is **not** affiliated with, endorsed by, sponsored by, or operated in partnership with **Fenris Creations**, **FC Games**, or their affiliates.

Ship, module, item, and stellar mechanics in the tactical database are compiled from publicly documented EVE Online game data for offline tactical analysis:

| Source | Author / Team | Role in A.U.R.A. |
| :--- | :--- | :--- |
| **[CCP Games Static Data Export (SDE)](https://developers.eveonline.com)** | CCP hf | Foundational data for New Eden solar systems, stargate jump graphs, item types, dogma attributes, and dogmatic modifiers |
| **[Fuzzwork](https://www.fuzzwork.co.uk)** | Steve Ronuken | SQLite and CSV conversions of the CCP SDE, used to build the offline stargate graph (`data/eve_map.json`) and system lookup indexes, and market aggregates used for the bundled Jita market price snapshot (`data/market_prices.json`) |
| **[EVE University Wiki](https://wiki.eveuniversity.org)** | EVE University | Authoritative community documentation for ship mechanics, fitting guides, weapon formulas, electronic warfare rules, and alliance / coalition references |
| **[zKillboard](https://zkillboard.com)** | Squizz Caphinator | Killmail telemetry, ship loss patterns, and fittings metadata used to inform tactical dossiers and threat classification profiles |
| **[DOTLAN EveMaps](https://www.dotlan.net)** | Wollari | Jump route algorithms, regional map layouts, sovereignty reference maps, and visual graph inspirations |

---

## 3. Community Tools That Inspired A.U.R.A.

A.U.R.A. synthesizes and unifies core concepts from the most trusted tools in the EVE Online third-party ecosystem:

| Project / Tool | Author / Team | Role & Influence in A.U.R.A. |
| :--- | :--- | :--- |
| **[RIFT Intel Fusion Tool](https://riftforeve.online)** | Stephen Swires / Dreae | Real-time chatlog stream tailing, regex heuristics, and threat radar |
| **[PYFA](https://github.com/pyfa-org/Pyfa)** (Python Fitting Assistant) | Kadesh Priestess, DarkFenX & team | Fitting Lab workflow, EFT block parsing, and Dogma attribute math |
| **[dscan.info](https://dscan.info)** | dscan.info community | Directional scan clipboard ingestion, fleet role categorization, and doctrine matchup breakdown |
| **[Tripwire](https://tripwire.eve-apps.com)** | Daimian Mercer | Wormhole chain mapping, system logging, and cosmic signature tracking inspiration |
| **[Pathfinder](https://www.pathfinder-w.space)** | exodus442 & Pathfinder Community | Dynamic wormhole chain visualization, mass tracking, and chain topology inspiration |
| **[Wanderer](https://github.com/the-wanderer-project)** | Wanderer Team & Community | Wormhole navigation, signature lifecycle management, and mapping interface inspiration |
| **[XMPP Standards Foundation (XSF)](https://xmpp.org)** | XSF & RFC 6120/6121 Authors | Open protocol specifications for extensible messaging, presence, and Multi-User Chat (XEP-0045) |
| **[Mumble](https://www.mumble.info)** | Mumble Project & Contributors | Open voice-chat protocol specification used by the VOIP tab for alliance comms |
| **EVE Fitting Tool (EFT)** | EFT Developers | Standard `[ShipName, Fit Name]` plain-text configuration format used across Fitting Lab |

---

## 4. Rust Core Libraries & Dependencies

| Crate | Author / Organization | Purpose in A.U.R.A. |
| :--- | :--- | :--- |
| **[Rust & Cargo](https://www.rust-lang.org)** | The Rust Project Developers | Systems programming language, memory safety, and native binary compilation |
| **[eframe / egui](https://github.com/emilk/egui)** | Emil Ernerfeldt & contributors | Native immediate-mode desktop GUI framework and custom 2D stargate map canvas |
| **[serde / serde_json](https://serde.rs)** | Erick Tryzelaar, David Tolnay & contributors | Embedded offline SDE JSON deserialization and local settings/chain persistence |
| **[native-tls](https://github.com/sfackler/rust-native-tls)** | Steven Fackler & contributors | OS-native TLS (Windows SChannel / macOS Security.framework / OpenSSL) for XMPP and Mumble |
| **[cpal](https://github.com/RustAudio/cpal)** | RustAudio Contributors | Cross-platform audio device enumeration and live microphone input level monitoring |
| **[rusty-opus](https://crates.io/crates/rusty-opus)** | rusty-opus Contributors | Pure-Rust Opus encoder and decoder for Mumble voice (VOIP tab) |
| **[base64](https://crates.io/crates/base64)** | Marshall Pierce & contributors | Encoding support for XMPP SASL PLAIN authentication |
| **[crossbeam-channel](https://github.com/crossbeam-rs/crossbeam)** | Crossbeam Developers | Lock-free multi-producer channels for background XMPP/Mumble/UI messaging |
| **[regex](https://github.com/rust-lang/regex)** | BurntSushi & Rust Project | High-speed compiled regex matching for Intel, Combat, D-Scan, and XMPP ping urgency |
| **[chrono](https://github.com/chronotope/chrono)** | Kang Seonghoon & contributors | UTC timestamp formatting for intel, combat, and comms streams |
| **[directories](https://github.com/dirs-dev/directories-rs)** | Simon Ochsenreither & contributors | Cross-platform OS config and EVE Online log directory discovery |
| **[rfd](https://github.com/PolyMeilex/rfd)** | PolyMeilex & contributors | Native OS folder/file dialogs for log directories and wormhole chain JSON save/load |
| **[zeroize](https://crates.io/crates/zeroize)** | RustCrypto Developers | Secure memory wiping for volatile XMPP/Mumble credentials and SASL buffers |
| **[image](https://github.com/image-rs/image)** | image-rs Contributors | Build-time (`build.rs`) decoding and 64×64 resizing of the embedded application icon |

---

## 5. Typography, Brand & Aesthetics

| Asset | Author / Origin | License / Usage |
| :--- | :--- | :--- |
| **[Orbitron Font Family](https://fonts.google.com/specimen/Orbitron)** | Matt McInerney | Sci-fi header and tactical HUD display typeface ([SIL Open Font License 1.1](Adaptive-Underworld-Recon-Array/assets/fonts/Orbitron-OFL.txt)) |
| **[Google Fonts](https://fonts.google.com)** | Google LLC | Typeface distribution |
| **A.U.R.A. Tactical Brand Mark** | JeffTheNerdDev96 | Original fan-made glyph inspired by Angel Cartel visual motifs (`assets/brand/aura_mark.png`, `app_icon.png`, `app_icon.ico`) |

---

## 6. Trademarks, Copyrights & Rightsholders

| Name / Brand / Technology | Rightsholder / Legal Owner | Explicit Note / Usage Context in A.U.R.A. |
| :--- | :--- | :--- |
| **EVE Online**, the **EVE Logo**, **New Eden** | **Fenris Creations / FC Games (CCP hf)** | EVE Online game mechanics, ship hulls, systems, storylines, and SDE tactical metadata. A.U.R.A. is an unofficial community companion not affiliated with or endorsed by CCP Games / Fenris Creations. |
| **Jabber** | **Cisco Systems, Inc. / XSF** | Registered trademark of Cisco Systems, Inc. A.U.R.A. features an **XMPP Client** implementing open standard RFC 6120/6121 protocols and does not use proprietary Jabber software. |
| **TeamSpeak** | **TeamSpeak Systems, Inc.** | Registered trademark. A.U.R.A. can hand a join link to the installed TeamSpeak client but does not include or redistribute TeamSpeak software. |
| **Steam**, **Valve**, **Proton**, **SteamOS**, **Steam Deck** | **Valve Corporation** | Registered trademarks of Valve Corporation. Relates to Linux and Steam Proton EVE Online log path discovery. |
| **Linux** | **Linus Torvalds / Linux Foundation** | Registered trademark of Linus Torvalds in the U.S. and other countries. |
| **Microsoft**, **Windows** | **Microsoft Corporation** | Registered trademarks of Microsoft Corporation. Relates to Windows OS integration and native SChannel TLS. |
| **Rust**, **Cargo** | **The Rust Foundation** | Trademarks of the Rust Foundation. Relates to the core application compiler and build toolchain. |
| **Google Fonts** | **Google LLC** | Registered trademark of Google LLC. Relates to Orbitron typography distribution. |
| **SIL Open Font License** | **SIL International** | Copyright © SIL International. Relates to typeface licensing. |

---

## 7. License & Open Source Compliance

A.U.R.A. is free and open-source software distributed under the terms of the **[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE)**.

All third-party crates, libraries, and fonts remain the property of their respective copyright holders and are distributed under compatible open-source licenses (MIT, Apache-2.0, BSD-3-Clause, and SIL Open Font License 1.1).

The Contributor Code of Conduct is derived from the **[Contributor Covenant](https://www.contributor-covenant.org)**, version 2.0.

---

*If you contributed to a dataset, algorithm, library, or tool utilized by A.U.R.A. and are not credited above, please open an issue or pull request so we can ensure you receive proper recognition.*
