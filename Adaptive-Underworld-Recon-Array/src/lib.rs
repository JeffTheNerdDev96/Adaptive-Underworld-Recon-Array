// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Library entrypoint exposing `core`, `subsystems`, and `ui` for both the
// `aura` binary and the integration test crate in `test/`.

//! Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition library crate.
//! Exposes the offline-first EVE Online tactical core, SDE engines, and UI modules.

pub mod core;
pub mod subsystems;
pub mod ui;

#[cfg(test)]
mod tests;
