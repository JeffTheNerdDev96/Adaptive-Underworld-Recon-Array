# Legal, Terms of Use, Regulatory Compliance & Operational Disclaimers

**Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition**

Product Version: `v1.0.0-beta-2` (Native Rust — Base Standard Edition, Zero AI)<br>
Lead Architect & Maintainer: **JeffTheNerdDev96**

> **Legal Construction Note:** For the purposes of this document, the title *Adaptive Underworld Recon Array* may and will be abbreviated interchangeably as **A.U.R.A.** throughout all terms, conditions, disclaimers, and operational clauses below. This repository is the **standard edition** (native Rust, zero AI/LLM) of the same A.U.R.A. project as [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool).

---

## 1. Third-Party Licenses & Asset Boundaries

A.U.R.A. source code is licensed under the **[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE)**. Specific bundled assets and dependencies are governed by their respective independent licenses:

* **Application Core:** Licensed under **GNU AGPL-3.0-or-later**.
* **Third-Party Rust Crates:** Libraries compiled into this binary (e.g., `eframe`, `egui`, `serde`, `serde_json`, `native-tls`, `cpal`, `rusty-opus`, `crossbeam-channel`, `regex`, `chrono`, `directories`, `rfd`, `base64`, `zeroize`, plus build-time `image`) are governed by their respective upstream licenses. The full list is in `Adaptive-Underworld-Recon-Array/Cargo.toml` and `Cargo.lock`.
* **Typography Assets:** Typefaces bundled within this application (including the Orbitron Font Family) are distributed under the **SIL Open Font License 1.1 (OFL-1.1)**. The original OFL license text and copyright notices are preserved intact within the repository (`Adaptive-Underworld-Recon-Array/assets/fonts/Orbitron-OFL.txt`).
* **Zero AI Models or Weights:** The Standard Edition contains **no** machine learning models, neural network weights, LLM runtimes, or OCR binaries.

---

## 2. Official Intellectual Property & Trademark Notice

* **EVE Online & New Eden:** **EVE Online**, the **EVE logo**, and related marks are trademarks of **Fenris Creations** (FC Games / formerly CCP Games / CCP hf). All rights are reserved worldwide. All other trademarks are the property of their respective owners. EVE Online, the EVE logo, and all associated logos, designs, artwork, screenshots, character models, hulls, storylines, world lore, and game mechanics are the intellectual property of Fenris Creations.
* **Jabber / XMPP:** **Jabber** is a registered trademark of **Cisco Systems, Inc.** and/or the XMPP Standards Foundation (XSF). A.U.R.A. features an open-standard **XMPP Client** (`src/subsystems/xmpp_chat.rs`) implementing RFC 6120/6121 protocols and does not utilize or license proprietary Jabber software.
* **TeamSpeak:** **TeamSpeak** is a registered trademark of **TeamSpeak Systems, Inc.** A.U.R.A. can hand a join link to an installed TeamSpeak client but does not include, redistribute, or license TeamSpeak software.
* **Third-Party Trademarks:** **Steam**, **Valve**, **Proton**, **SteamOS**, and **Steam Deck** are trademarks of **Valve Corporation**. **Linux®** is the registered trademark of **Linus Torvalds**. **Microsoft** and **Windows** are trademarks of **Microsoft Corporation**. **Rust** and **Cargo** are trademarks of **The Rust Foundation**. **Google** is a trademark of **Google LLC**.
* **Non-Affiliation:** A.U.R.A. is an unofficial, community-developed, fan-made tactical companion. It is **not** affiliated with, endorsed by, sponsored by, or operated in partnership with **Fenris Creations**, **FC Games**, **Valve Corporation**, **Microsoft Corporation**, **Cisco Systems, Inc.**, **Google LLC**, **TeamSpeak Systems, Inc.**, or any of their respective affiliates.

---

## 3. Fair Play, EULA Compliance & Anti-Automation Safeguards

A.U.R.A. is designed and engineered strictly as an **out-of-process, passive desktop utility** to ensure compliance with the **EVE Online End User License Agreement (EULA)**, Terms of Service, and Developer Policies:

* **Strictly Passive Telemetry Access:** A.U.R.A. extracts operational data exclusively through passive, non-invasive operating system interfaces:
  1. *Filesystem Log Tailing:* Reading standard, plain-text chat logs and game engine logs written by the client to your local disk (`Documents/EVE/logs/`).
  2. *Clipboard Ingestion:* Parsing text explicitly copied by the user (such as directional scan results, probe scanner results, killmails, cargo lists, or EFT ship fittings).
  3. *Out-of-Game XMPP & Mumble Comms:* Direct communication with user-configured, out-of-game XMPP and Mumble servers over TLS for alliance broadcast notifications and voice comms.
* **No Process Injection or Memory Hooking:** A.U.R.A. **does not** hook the `exefile.exe` process, read or write to volatile game memory (RAM), inject dynamic-link libraries (DLLs), alter client assembly, intercept client network socket buffers, or tamper with localized game client packages.
* **No Automation, Input Broadcasting, or Botting:** A.U.R.A. contains no mechanisms to broadcast keystrokes, simulate mouse events, execute macro actions, or control the game client. It operates purely as an advisory radar, mapping tool, fitting lab, and intelligence console.
* **User Accountability & Platform Terms:** You agree to use this software in a manner consistent with all applicable publisher policies. The maintainers and contributors assume zero liability for administrative sanctions, account warnings, temporary suspensions, or permanent bans resulting from user misuse, external automation harnesses, or modified builds.

---

## 4. Upstream Project Non-Monetization & Zero In-Game Collection

* **Official Project Distribution:** Official releases and source distributions of A.U.R.A. provided by the maintainers are provided completely free of charge. The maintainers enforce no paywalls, subscription tiers, premium feature locking, or paid licensing fees for accessing official builds.
* **No In-Game Asset Demands or Brokerage:** The authors, maintainers, and official project entities will **never** solicit, demand, accept, or broker any in-game assets, virtual property, or virtual currencies (including but not limited to ISK, PLEX, skill injectors, or ship hulls) as a condition for downloading, using, or unlocking software capabilities.
* **No Real-Money Trading (RMT):** A.U.R.A. does not conduct, facilitate, or participate in Real-Money Trading (RMT) or the exchange of real-world fiat currency for virtual goods.

---

## 5. Privacy Architecture, Telemetry & Local Compute Execution

* **Offline-First Privacy Architecture:** A.U.R.A. is engineered so that it **can be used as an offline-only app**. The software contains zero remote telemetry beacons, zero crash-reporting phone-home scripts, zero ESI calls, and zero analytics collection. Your chat logs, directional scans, wormhole chain topologies, system routes, fleet compositions, and fittings are processed strictly on your local machine.
* **Opt-In XMPP & Mumble Network Operations:** Outbound network connections occur solely when the user explicitly initiates a connection in the XMPP or VOIP tabs. Network packets travel directly and exclusively between your client and your designated host over TLS. No credentials, messages, or metadata are routed through intermediary developer servers.
* **Zero Credential Persistence:** For operational security, XMPP and Mumble authentication passwords and session parameters are held in volatile RAM only for the active connection, explicitly zeroized on disconnect, and are **never saved to disk, registry, or configuration files**.

---

## 6. Static Data Export (SDE) & Heuristic Advisory Bounds

* **Static Data & Heuristic Bounds:** Calculations relating to system jump distances, stargate bubble maps, Dogma ship/module attributes, ore reprocessing yields, market valuations, and fleet role classifications are derived from embedded static database dumps (SDE, Fuzzwork) and deterministic heuristics. They do not reflect dynamic server-side market fluctuations, live patch changes, or post-release game balance passes.
* **Non-Critical Advisory Status:** A.U.R.A. is designed solely as a supplementary situational awareness tool. Fleet Commanders and individual pilots must independently verify target profiles, wormhole polarizations, local hostile standings, and navigational risks.

---

## 7. MMO Virtual Asset Loss Clarification

This section supplements the standard general disclaimer of warranty and limitation of liability under the GNU Affero General Public License v3.0 or later by clarifying risks inherent to MMO gameplay:

* **Complete and Unconditional In-Game Loss Waiver:** EVE Online is a non-consensual, permanent-loss sandbox environment where tactical miscalculations, software latency, heuristic inaccuracies, or situational awareness failures result in irreversible virtual property destruction. Under no circumstances and under no legal theory shall the authors, maintainers, contributors, or distributors of A.U.R.A. be held liable for any in-game destruction, tactical compromise, character penalty, asset forfeiture, or financial deficit occurring prior to, during, or subsequent to the use of this software.
* **Scope of Excluded Virtual Assets:** This waiver explicitly covers the damage, unanchoring, reinforcement, destruction, theft, entrapment, or loss of any and all in-game items, currencies, and tactical positions, including without limitation supercapitals, capitals, subcapitals, modules, Upwell structures, wormhole chains, bookmarks, ISK, PLEX, implants, and sovereignty infrastructure.
