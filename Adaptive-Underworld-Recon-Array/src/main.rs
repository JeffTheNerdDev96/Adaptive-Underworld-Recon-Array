// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use aura_rust::core::{error_handler, paths, version};
use aura_rust::ui::app::AuraApp;

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/brand/app_icon.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    })
}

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
        .with_min_inner_size([1024.0, 680.0]);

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
