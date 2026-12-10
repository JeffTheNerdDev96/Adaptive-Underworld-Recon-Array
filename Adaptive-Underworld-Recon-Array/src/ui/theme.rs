// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Angel Cartel tactical color tokens, Orbitron font setup, and reusable UI widgets.

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, RichText, Stroke, Visuals,
};
use std::sync::{Arc, OnceLock};

// --- Angel Cartel tactical design tokens ---
pub const VOID_OBSIDIAN: Color32 = Color32::from_rgb(0x0D, 0x0E, 0x12);
pub const VOID_GRAY: Color32 = Color32::from_rgb(0x14, 0x17, 0x1D);
pub const VOID_PANEL: Color32 = Color32::from_rgb(0x1A, 0x1F, 0x26);
pub const VOID_ELEVATED: Color32 = Color32::from_rgb(0x22, 0x28, 0x31);
pub const GRAPHITE: Color32 = Color32::from_rgb(0x2A, 0x32, 0x3D);
pub const GRAPHITE_LIGHT: Color32 = Color32::from_rgb(0x3A, 0x45, 0x53);

pub const BLACKENED_METAL: Color32 = Color32::from_rgb(0x0B, 0x0A, 0x09);
pub const BURNT_IRON: Color32 = Color32::from_rgb(0x26, 0x22, 0x1F);
pub const BURNT_IRON_DARK: Color32 = Color32::from_rgb(0x1D, 0x1A, 0x18);
pub const BURNT_IRON_LIGHT: Color32 = Color32::from_rgb(0x34, 0x2F, 0x2B);
pub const BURNT_IRON_BORDER: Color32 = Color32::from_rgb(0x4A, 0x41, 0x3A);
pub const INPUT_WELL: Color32 = Color32::from_rgb(0x18, 0x16, 0x14);

pub const CARTEL_CRIMSON: Color32 = Color32::from_rgb(0x9E, 0x2B, 0x20);
pub const CARTEL_VERMILION: Color32 = Color32::from_rgb(0xD9, 0x3E, 0x30);
pub const CARTEL_ALERT: Color32 = Color32::from_rgb(0xFF, 0x4B, 0x4B);
pub const CARTEL_CRIMSON_DIM: Color32 = Color32::from_rgb(0x4E, 0x18, 0x13);

pub const BONE_WHITE: Color32 = Color32::from_rgb(0xEC, 0xE8, 0xE0);
pub const BONE_IVORY: Color32 = Color32::from_rgb(0xD4, 0xCE, 0xC4);
pub const BONE_MUTED: Color32 = Color32::from_rgb(0x94, 0x8C, 0x82);

pub const HUD_AMBER: Color32 = Color32::from_rgb(0xF3, 0x9C, 0x12);
pub const STATUS_ONLINE: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
pub const STATUS_ONLINE_BG: Color32 = Color32::from_rgb(0x13, 0x3A, 0x2C);
pub const HUD_CYAN: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);
pub const SHIELD_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);
pub const ARMOR_ORANGE: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const HULL_GRAY: Color32 = Color32::from_rgb(0x9C, 0xA3, 0xAF);
pub const ROUTE_PURPLE: Color32 = Color32::from_rgb(0xA8, 0x55, 0xF7);

pub fn orbitron_family() -> &'static FontFamily {
    static ORBITRON: OnceLock<FontFamily> = OnceLock::new();
    ORBITRON.get_or_init(|| FontFamily::Name("Orbitron".into()))
}

pub fn apply_angel_cartel_theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Orbitron".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/Orbitron-wght.ttf"
        ))),
    );
    let mut orbitron_fonts = vec!["Orbitron".to_owned()];
    if let Some(proportional) = fonts.families.get(&FontFamily::Proportional) {
        orbitron_fonts.extend(proportional.iter().cloned());
    }
    fonts
        .families
        .insert(orbitron_family().clone(), orbitron_fonts);
    ctx.set_fonts(fonts);

    let mut visuals = Visuals::dark();
    visuals.window_fill = VOID_GRAY;
    visuals.panel_fill = VOID_OBSIDIAN;
    visuals.extreme_bg_color = INPUT_WELL;
    visuals.faint_bg_color = BURNT_IRON_DARK;
    visuals.override_text_color = Some(BONE_WHITE);

    visuals.selection.bg_fill = CARTEL_CRIMSON_DIM;
    visuals.selection.stroke = Stroke::new(1.0_f32, CARTEL_VERMILION);

    visuals.widgets.noninteractive.bg_fill = BURNT_IRON_DARK;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BURNT_IRON_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, BONE_IVORY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);

    visuals.widgets.inactive.bg_fill = VOID_PANEL;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, GRAPHITE_LIGHT);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, BONE_WHITE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = VOID_ELEVATED;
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

/// Uppercase Orbitron section header (e.g. `D-SCAN`, `COMPOSITION`, `ANOKIS`, `FITTING`).
pub fn tab_kicker(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .family(orbitron_family().clone())
            .size(12.0)
            .color(CARTEL_VERMILION)
            .strong(),
    );
}

/// Primary Angel Cartel crimson action button.
pub fn crimson_button(label: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    let text = match label.into() {
        egui::WidgetText::RichText(rt) => egui::WidgetText::RichText(rt.color(BONE_WHITE).strong()),
        other => other,
    };
    egui::Button::new(text)
        .fill(CARTEL_CRIMSON)
        .stroke(Stroke::new(1.0_f32, CARTEL_VERMILION))
        .corner_radius(CornerRadius::same(4))
}

/// Secondary dark slate button.
pub fn slate_button(label: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(label.into())
        .fill(VOID_PANEL)
        .stroke(Stroke::new(1.0_f32, GRAPHITE_LIGHT))
        .corner_radius(CornerRadius::same(4))
}

/// Framed warm burnt-iron card container.
pub fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BURNT_IRON_DARK)
        .stroke(Stroke::new(1.0_f32, BURNT_IRON_BORDER))
        .inner_margin(egui::Margin::same(8))
        .corner_radius(CornerRadius::same(5))
}

/// Deep blackened-metal data/table well.
pub fn well_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BLACKENED_METAL)
        .stroke(Stroke::new(1.0_f32, BURNT_IRON_BORDER))
        .inner_margin(egui::Margin::same(6))
        .corner_radius(CornerRadius::same(4))
}

/// Status pill badge (e.g. `● WATCHING LOGS`, `STATUS: STANDBY`, `CLEAR`).
pub fn status_pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32, border: Color32) {
    egui::Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .corner_radius(CornerRadius::same(4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).strong().small());
        });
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
    if !val.is_finite() {
        return "0 ISK".to_string();
    }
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
