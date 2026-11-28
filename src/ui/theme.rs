// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Angel Cartel tactical sci-fi theme (EVE Online HUD inspired).
// Direct port of A.U.R.A.'s ui/theme.py palette to egui::Visuals.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, Visuals};
use std::sync::Arc;

// --- Angel Cartel tactical design tokens ---
pub const VOID_OBSIDIAN: Color32 = Color32::from_rgb(0x0D, 0x0E, 0x12);
pub const VOID_GRAY: Color32 = Color32::from_rgb(0x14, 0x17, 0x1D);
pub const VOID_PANEL: Color32 = Color32::from_rgb(0x1A, 0x1F, 0x26);
pub const VOID_ELEVATED: Color32 = Color32::from_rgb(0x22, 0x28, 0x31);
pub const GRAPHITE: Color32 = Color32::from_rgb(0x2A, 0x32, 0x3D);
pub const GRAPHITE_LIGHT: Color32 = Color32::from_rgb(0x3A, 0x45, 0x53);

pub const BLACKENED_METAL: Color32 = Color32::from_rgb(0x0C, 0x0A, 0x09);
pub const BURNT_IRON: Color32 = Color32::from_rgb(0x2A, 0x25, 0x22);
pub const BURNT_IRON_LIGHT: Color32 = Color32::from_rgb(0x3A, 0x34, 0x30);
pub const BURNT_IRON_BORDER: Color32 = Color32::from_rgb(0x52, 0x48, 0x40);

pub const CARTEL_CRIMSON: Color32 = Color32::from_rgb(0xC0, 0x39, 0x2B);
pub const CARTEL_VERMILION: Color32 = Color32::from_rgb(0xE7, 0x4C, 0x3C);
pub const CARTEL_ALERT: Color32 = Color32::from_rgb(0xFF, 0x4B, 0x4B);
pub const CARTEL_CRIMSON_DIM: Color32 = Color32::from_rgb(0x5E, 0x1C, 0x16);

pub const BONE_WHITE: Color32 = Color32::from_rgb(0xEC, 0xE8, 0xE0);
pub const BONE_IVORY: Color32 = Color32::from_rgb(0xD4, 0xCE, 0xC4);
pub const BONE_MUTED: Color32 = Color32::from_rgb(0x9A, 0x92, 0x88);

pub const HUD_AMBER: Color32 = Color32::from_rgb(0xF3, 0x9C, 0x12);
pub const STATUS_ONLINE: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
pub const HUD_CYAN: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);

pub fn apply_angel_cartel_theme(ctx: &egui::Context) {
    // Load bundled Orbitron display font
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Orbitron".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/Orbitron-wght.ttf"
        ))),
    );
    fonts
        .families
        .insert(FontFamily::Name("Orbitron".into()), vec!["Orbitron".to_owned()]);
    ctx.set_fonts(fonts);

    let mut visuals = Visuals::dark();
    visuals.window_fill = VOID_GRAY;
    visuals.panel_fill = VOID_OBSIDIAN;
    visuals.extreme_bg_color = BLACKENED_METAL;
    visuals.faint_bg_color = VOID_PANEL;
    visuals.override_text_color = Some(BONE_WHITE);

    visuals.selection.bg_fill = CARTEL_CRIMSON_DIM;
    visuals.selection.stroke = Stroke::new(1.0_f32, CARTEL_VERMILION);

    visuals.widgets.noninteractive.bg_fill = VOID_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, GRAPHITE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, BONE_IVORY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);

    visuals.widgets.inactive.bg_fill = BURNT_IRON;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BURNT_IRON_BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, BONE_WHITE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = BURNT_IRON_LIGHT;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, CARTEL_VERMILION);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, BONE_WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

    visuals.widgets.active.bg_fill = CARTEL_CRIMSON;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, CARTEL_ALERT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, BONE_WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    visuals.window_stroke = Stroke::new(1.0_f32, GRAPHITE_LIGHT);
    visuals.window_corner_radius = CornerRadius::same(6);

    ctx.set_visuals(visuals);
}

pub fn section_heading(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .family(FontFamily::Name("Orbitron".into()))
            .size(14.0)
            .color(HUD_AMBER)
            .strong(),
    );
}

pub fn security_color(sec: f64) -> Color32 {
    if sec >= 0.85 {
        Color32::from_rgb(0x2F, 0xE6, 0xD2)
    } else if sec >= 0.45 {
        Color32::from_rgb(0x52, 0xD6, 0x69)
    } else if sec >= 0.15 {
        Color32::from_rgb(0xF5, 0x9E, 0x0B)
    } else if sec > 0.0 {
        Color32::from_rgb(0xEA, 0x58, 0x0C)
    } else {
        CARTEL_ALERT
    }
}

pub fn format_isk(val: f64) -> String {
    if val.abs() >= 1_000_000_000.0 {
        format!("{:.2}B ISK", val / 1_000_000_000.0)
    } else if val.abs() >= 1_000_000.0 {
        format!("{:.2}M ISK", val / 1_000_000.0)
    } else if val.abs() >= 1_000.0 {
        format!("{:.1}K ISK", val / 1_000.0)
    } else {
        format!("{:.0} ISK", val)
    }
}
