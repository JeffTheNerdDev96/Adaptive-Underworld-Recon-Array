// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

//! Shared application infrastructure: configuration, paths, events, alerts, diagnostics, SDE data, and XML parsing.

pub mod alerts;
pub mod config;
pub mod error_handler;
pub mod eve_data;
pub mod events;
pub(crate) mod fast_hash;
pub mod input_safety;
pub mod links;
pub mod paths;
pub mod version;
pub mod xml_parser;
