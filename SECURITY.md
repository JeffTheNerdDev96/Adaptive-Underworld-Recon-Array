# Security & OPSEC Policy — A.U.R.A.

This is the main edition of **Adaptive Underworld Recon Array (A.U.R.A.)**: an offline-first EVE Online tactical companion built in Rust with zero ESI calls and no AI or local models (the same project as the Python/AI edition at [A.U.R.A-eve-tool](https://github.com/JeffTheNerdDev96/A.U.R.A-eve-tool), with all AI features removed).

## Core Security Guarantees

1. **100% No-ESI & Offline-First:** A.U.R.A. never makes calls to CCP/Fenris ESI APIs, zKillboard, or any external telemetry endpoints.
2. **Zero AI / Zero Local or Cloud LLM:** All AI inference engines, model loaders, OCR pipelines, and chat handovers have been completely removed from this Rust edition.
3. **Ephemeral In-Memory Credentials Only:**
   - XMPP passwords and Mumble passwords exist strictly in volatile RAM for the active connection and are explicitly zeroized on disconnect.
   - Credentials are **never** written to `aura_config.json`, environment files, or logs.
4. **Encrypted Transport:**
   - XMPP refuses plaintext logins and enforces `STARTTLS` via `native-tls` (Windows SChannel / OS root certificate store).
   - Mumble connects over TLS (`native-tls`), verifying server certificates by default; self-signed community servers require an explicit per-session opt-in checkbox.
5. **Passive Local Log Reading:** Chatlogs and Gamelogs are opened read-only and never modified.
