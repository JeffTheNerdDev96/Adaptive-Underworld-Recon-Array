// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Desktop entry point for the Adaptive Underworld Recon Array (A.U.R.A.) application.

use aura_rust::core::{error_handler, paths, version};
use aura_rust::ui::app::AuraApp;

/// Load the embedded 64x64 RGBA application window icon generated at build time.
fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/app_icon_64.rgba"));
    Some(egui::IconData {
        rgba: bytes.to_vec(),
        width: 64,
        height: 64,
    })
}

/// Initialize crash logging, configure the native viewport, and launch `AuraApp`.
fn main() -> eframe::Result<()> {
    // Install pure-Rust crash logger; run stale log cleanup asynchronously so cold boot never blocks on disk I/O.
    error_handler::install_panic_hook();
    std::thread::spawn(|| paths::cleanup_old_logs(3));

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!(
            "{} — {}",
            version::APP_NAME,
            version::APP_FULL_NAME
        ))
        .with_inner_size([1360.0, 840.0])
        .with_min_inner_size([760.0, 500.0]);

    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        version::APP_FULL_NAME,
        options,
        Box::new(|cc| Ok(Box::new(AuraApp::new(cc)))),
    )
}
