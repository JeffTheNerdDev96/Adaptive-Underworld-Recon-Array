# Contributing to A.U.R.A. (Standard Edition)

Thank you for your interest in **Adaptive Underworld Recon Array (A.U.R.A.)**! We appreciate the community's support for building an all-in-one, offline-first tactical companion for EVE Online.

---

## Project Scope: Standard Edition (Native Rust — Base AI-Free Software)

> [!NOTE]
> This repository (`Adaptive-Underworld-Recon-Array`) is the **Standard Edition** of A.U.R.A. — built in native Rust (`eframe`/`egui`) as the base offline-first tactical suite with **zero AI / LLM features**.
>
> Looking to contribute to the Python/PyQt6 edition with the local Microsoft Phi-4 Mini copilot? See [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool).

---

## How You Can Help

### 1. Testing & Platform Reports
Test A.U.R.A. Standard Edition across Windows 10/11, Linux (native or Steam Proton EVE logs), and macOS:
- Build with `cargo test` and `cargo run --release`
- Report any UI layout quirks, log parsing edge cases, or audio/TLS issues via [GitHub Issues](https://github.com/JeffTheNerdDev96/Adaptive-Underworld-Recon-Array/issues).

### 2. Edge-Case Data & Parsing Samples
Help keep our offline parsers bulletproof by submitting:
- Complex multi-doctrine Directional Scan (D-Scan) text
- Edge-case EFT ship fittings and faction/deadspace modules
- Obscure intel channel reporting syntax and alliance shorthand
- Multi-language or custom-format EVE chat and combat log excerpts

### 3. Code & Documentation Contributions
- Keep all contributions strictly **No-ESI, No-AI, offline-first** (no external API calls, no telemetry, no LLM/AI integrations).
- Ensure `cargo test` passes with zero failures before opening a pull request.

---

## License Grant

By contributing to **Adaptive Underworld Recon Array (A.U.R.A.)**, you agree that all submitted source code, documentation, heuristics, and assets will be licensed under the terms of the **[GNU Affero General Public License Version 3 (AGPL-3.0)](LICENSE)**.
