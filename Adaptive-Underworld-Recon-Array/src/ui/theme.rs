// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

//! Angel Cartel tactical color tokens, Orbitron font setup, and reusable `egui` widgets.

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke,
    TextStyle, Visuals,
};
use std::sync::{Arc, OnceLock};

// --- Angel Cartel tactical design tokens ---

/// Deepest obsidian background used for main content panels.
pub const VOID_OBSIDIAN: Color32 = Color32::from_rgb(0x0D, 0x0E, 0x12);
/// Dark slate gray used for top/bottom chrome and window backgrounds.
pub const VOID_GRAY: Color32 = Color32::from_rgb(0x14, 0x17, 0x1D);
/// Panel fill for inactive controls and secondary surfaces.
pub const VOID_PANEL: Color32 = Color32::from_rgb(0x1A, 0x1F, 0x26);
/// Elevated surface fill for hovered interactive controls.
pub const VOID_ELEVATED: Color32 = Color32::from_rgb(0x22, 0x28, 0x31);
/// Subtle graphite border for unselected tabs and dividers.
pub const GRAPHITE: Color32 = Color32::from_rgb(0x2A, 0x32, 0x3D);
/// Lighter graphite border for inactive buttons and window frames.
pub const GRAPHITE_LIGHT: Color32 = Color32::from_rgb(0x3A, 0x45, 0x53);

/// Deep blackened metal background for data tables and wells.
pub const BLACKENED_METAL: Color32 = Color32::from_rgb(0x0B, 0x0A, 0x09);
/// Warm burnt-iron surface used for active tab panes and header pills.
pub const BURNT_IRON: Color32 = Color32::from_rgb(0x26, 0x22, 0x1F);
/// Dark burnt-iron fill for framed cards and non-interactive containers.
pub const BURNT_IRON_DARK: Color32 = Color32::from_rgb(0x1D, 0x1A, 0x18);
/// Highlighted burnt-iron fill for selected sub-tabs.
pub const BURNT_IRON_LIGHT: Color32 = Color32::from_rgb(0x34, 0x2F, 0x2B);
/// Warm metallic border stroke for cards, wells, and panes.
pub const BURNT_IRON_BORDER: Color32 = Color32::from_rgb(0x4A, 0x41, 0x3A);
/// Recessed dark well background for text inputs.
pub const INPUT_WELL: Color32 = Color32::from_rgb(0x18, 0x16, 0x14);

/// Primary Angel Cartel crimson fill for active/primary action buttons.
pub const CARTEL_CRIMSON: Color32 = Color32::from_rgb(0x9E, 0x2B, 0x20);
/// Bright vermilion accent for active tab bars, headers, and hover strokes.
pub const CARTEL_VERMILION: Color32 = Color32::from_rgb(0xD9, 0x3E, 0x30);
/// High-visibility red used for critical threats, nullsec, and error states.
pub const CARTEL_ALERT: Color32 = Color32::from_rgb(0xFF, 0x4B, 0x4B);
/// Dimmed crimson background used for text selection highlights.
pub const CARTEL_CRIMSON_DIM: Color32 = Color32::from_rgb(0x4E, 0x18, 0x13);

/// Primary high-contrast off-white text color.
pub const BONE_WHITE: Color32 = Color32::from_rgb(0xEC, 0xE8, 0xE0);
/// Secondary ivory text color for telemetry and inactive tab labels.
pub const BONE_IVORY: Color32 = Color32::from_rgb(0xD4, 0xCE, 0xC4);
/// Muted warm gray text color for secondary metadata and hints.
pub const BONE_MUTED: Color32 = Color32::from_rgb(0x94, 0x8C, 0x82);

/// Tactical amber accent for warnings, summaries, and headings.
pub const HUD_AMBER: Color32 = Color32::from_rgb(0xF3, 0x9C, 0x12);
/// Emerald green indicator for online/active status and positive values.
pub const STATUS_ONLINE: Color32 = Color32::from_rgb(0x34, 0xD3, 0x99);
/// Dark emerald pill background paired with [`STATUS_ONLINE`].
pub const STATUS_ONLINE_BG: Color32 = Color32::from_rgb(0x13, 0x3A, 0x2C);
/// Bright cyan accent for live telemetry and P0/mining indicators.
pub const HUD_CYAN: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);
/// Shield layer indicator blue.
pub const SHIELD_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);
/// Armor layer indicator orange.
pub const ARMOR_ORANGE: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
/// Hull/structure layer indicator gray.
pub const HULL_GRAY: Color32 = Color32::from_rgb(0x9C, 0xA3, 0xAF);
/// Route/jump-bridge accent purple.
pub const ROUTE_PURPLE: Color32 = Color32::from_rgb(0xA8, 0x55, 0xF7);

/// Returns the cached `Orbitron` display [`FontFamily`] handle.
pub fn orbitron_family() -> &'static FontFamily {
    static ORBITRON: OnceLock<FontFamily> = OnceLock::new();
    ORBITRON.get_or_init(|| FontFamily::Name("Orbitron".into()))
}

/// Registers the embedded Orbitron display font with proportional fallbacks.
fn configure_orbitron_fonts(ctx: &egui::Context) {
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
}

/// Builds the dark Angel Cartel [`Visuals`] palette for all widget states.
fn build_angel_cartel_visuals() -> Visuals {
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
    visuals
}

/// Installs the Orbitron display font and Angel Cartel dark visuals on `ctx`.
pub fn apply_angel_cartel_theme(ctx: &egui::Context) {
    configure_orbitron_fonts(ctx);
    ctx.set_visuals(build_angel_cartel_visuals());
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(15.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
            (TextStyle::Button, FontId::proportional(14.5)),
            (TextStyle::Heading, FontId::proportional(21.0)),
        ]
        .into_iter()
        .collect();
    });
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
        .inner_margin(egui::Margin::symmetric(9, 4))
        .corner_radius(CornerRadius::same(4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(fg).strong().size(12.0));
        });
}

/// Maps an EVE Online system security rating (`-1.0..=1.0`) to its HUD color.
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

/// Formats an ISK amount with `K`, `M`, or `B` suffixes, defaulting non-finite values to `"0 ISK"`.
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
