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

// --- Khizriel night palette: dark umber plating, sand lettering and copper trim ---

/// Deepest obsidian background used for main content panels.
pub const VOID_OBSIDIAN: Color32 = Color32::from_rgb(0x0d, 0x0a, 0x08);
/// Dark bronze used for top/bottom chrome and window backgrounds.
pub const VOID_GRAY: Color32 = Color32::from_rgb(0x1a, 0x15, 0x11);
/// Panel fill for inactive controls and secondary surfaces.
pub const VOID_PANEL: Color32 = Color32::from_rgb(0x33, 0x29, 0x1f);
/// Elevated surface fill for hovered interactive controls.
pub const VOID_ELEVATED: Color32 = Color32::from_rgb(0x48, 0x39, 0x2a);
/// Subtle graphite border for unselected tabs and dividers.
pub const GRAPHITE: Color32 = Color32::from_rgb(0x40, 0x34, 0x28);
/// Lighter graphite border for inactive buttons and window frames.
pub const GRAPHITE_LIGHT: Color32 = Color32::from_rgb(0x64, 0x51, 0x3d);

/// Deep blackened metal background for data tables and wells.
pub const BLACKENED_METAL: Color32 = Color32::from_rgb(0x11, 0x0e, 0x0b);
/// Warm burnt-iron surface used for active tab panes and header pills.
pub const BURNT_IRON: Color32 = Color32::from_rgb(0x21, 0x1a, 0x14);
/// Dark burnt-iron fill for framed cards and non-interactive containers.
pub const BURNT_IRON_DARK: Color32 = Color32::from_rgb(0x27, 0x1f, 0x18);
/// Highlighted burnt-iron fill for selected sub-tabs.
pub const BURNT_IRON_LIGHT: Color32 = Color32::from_rgb(0x42, 0x2e, 0x21);
/// Warm metallic border stroke for cards, wells, and panes.
pub const BURNT_IRON_BORDER: Color32 = Color32::from_rgb(0x51, 0x41, 0x31);
/// Recessed dark well background for text inputs.
pub const INPUT_WELL: Color32 = Color32::from_rgb(0x15, 0x10, 0x0d);

/// Primary Angel Cartel crimson fill for active/primary action buttons.
pub const CARTEL_CRIMSON: Color32 = Color32::from_rgb(0x86, 0x29, 0x1c);
/// Bright vermilion accent for active tab bars, headers, and hover strokes.
pub const CARTEL_VERMILION: Color32 = Color32::from_rgb(0xe4, 0x77, 0x51);
/// High-visibility red used for critical threats, nullsec, and error states.
pub const CARTEL_ALERT: Color32 = Color32::from_rgb(0xFF, 0x4B, 0x4B);
/// Dimmed crimson background used for text selection highlights.
pub const CARTEL_CRIMSON_DIM: Color32 = Color32::from_rgb(0x4E, 0x18, 0x13);

/// Primary warm sand text color.
pub const BONE_WHITE: Color32 = Color32::from_rgb(0xe0, 0xd2, 0xba);
/// Secondary ivory text color for telemetry and inactive tab labels.
pub const BONE_IVORY: Color32 = Color32::from_rgb(0xcb, 0xbb, 0x9f);
/// Muted tan text color for secondary metadata and hints.
pub const BONE_MUTED: Color32 = Color32::from_rgb(0xb0, 0x9f, 0x87);

/// Tactical amber accent for warnings, summaries, and headings.
pub const HUD_AMBER: Color32 = Color32::from_rgb(0xe8, 0xa6, 0x4e);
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
    visuals.code_bg_color = INPUT_WELL;
    visuals.faint_bg_color = BURNT_IRON_DARK;
    visuals.override_text_color = Some(BONE_WHITE);

    visuals.selection.stroke = Stroke::new(1.0_f32, CARTEL_VERMILION);

    visuals.widgets.noninteractive.bg_fill = BURNT_IRON_DARK;
    visuals.widgets.noninteractive.weak_bg_fill = BURNT_IRON_DARK;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BURNT_IRON_BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, BONE_IVORY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(2);

    visuals.widgets.inactive.bg_fill = VOID_PANEL;
    visuals.widgets.inactive.weak_bg_fill = VOID_PANEL;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, GRAPHITE_LIGHT);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, BONE_WHITE);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(2);

    visuals.widgets.hovered.bg_fill = VOID_ELEVATED;
    visuals.widgets.hovered.weak_bg_fill = VOID_ELEVATED;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, CARTEL_VERMILION);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, BONE_WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(2);

    visuals.widgets.active.bg_fill = CARTEL_CRIMSON;
    visuals.widgets.active.weak_bg_fill = CARTEL_CRIMSON;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, CARTEL_ALERT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, BONE_WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(2);

    visuals.widgets.open = visuals.widgets.hovered;
    visuals.window_stroke = Stroke::new(1.0_f32, GRAPHITE_LIGHT);
    visuals.window_corner_radius = CornerRadius {
        nw: 2,
        ne: 9,
        sw: 2,
        se: 2,
    };
    visuals.menu_corner_radius = CornerRadius::same(2);
    visuals.hyperlink_color = COPPER;
    visuals.selection.bg_fill = Color32::from_rgb(94, 48, 27);
    visuals
}

/// Installs the Orbitron display font and Angel Cartel dark visuals on `ctx`.
pub fn apply_angel_cartel_theme(ctx: &egui::Context) {
    configure_orbitron_fonts(ctx);
    ctx.set_visuals(build_angel_cartel_visuals());
    ctx.all_styles_mut(|style| {
        style.spacing.menu_margin = egui::Margin::same(5);
        style.spacing.interact_size.y = CONTROL_HEIGHT;
        style.spacing.button_padding = egui::vec2(7., 3.);
        style.spacing.item_spacing = egui::vec2(5., 4.);
        style.spacing.icon_width = 14.;
        style.spacing.icon_width_inner = 9.;
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.5)),
            (TextStyle::Body, FontId::proportional(13.5)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::proportional(17.0)),
        ]
        .into_iter()
        .collect();
    });
}

pub const COPPER: Color32 = Color32::from_rgb(0xd3, 0x9b, 0x63);

/// Twin cuts mark the start of a new readout without adding a toolbar row.
pub fn readout(ui: &mut egui::Ui, title: &str) {
    // Reserve a fixed gutter so font metrics and truncation cannot move text over the cuts.
    const GUTTER: i8 = 16;
    let label = egui::Label::new(RichText::new(title).size(12.).color(COPPER).strong()).truncate();
    let response = egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: GUTTER,
            ..Default::default()
        })
        .show(ui, |ui| ui.add(label))
        .inner;
    let mut marks = response.rect;
    marks.max.x = marks.min.x;
    marks.min.x -= f32::from(GUTTER);
    let p = ui.painter_at(marks);
    for (dx, color) in [(1., CARTEL_CRIMSON), (6., CARTEL_VERMILION)] {
        let start = marks.left_center() + egui::vec2(dx, 4.);
        p.line_segment(
            [start, start + egui::vec2(3., -8.)],
            Stroke::new(2_f32, color),
        );
    }
    response.on_hover_text(title);
}

/// Shared Cartel window frame. The title text also supplies the persistent window ID.
pub fn dialog(ctx: &egui::Context, title: &'static str) -> egui::Window<'static> {
    let title = RichText::new(title)
        .family(orbitron_family().clone())
        .size(14.)
        .color(COPPER);
    let frame = egui::Frame::window(&ctx.style())
        .fill(VOID_GRAY)
        .stroke(Stroke::new(1_f32, Color32::from_rgb(145, 94, 56)))
        .inner_margin(egui::Margin::same(9));
    egui::Window::new(title).frame(frame)
}

/// Uppercase Orbitron section header (e.g. `D-SCAN`, `COMPOSITION`, `ANOKIS`, `FITTING`).
pub fn tab_kicker(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .family(orbitron_family().clone())
            .size(12.0)
            .color(COPPER)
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
        .corner_radius(CornerRadius::same(2))
}

/// Secondary bronze button.
pub fn slate_button(label: impl Into<egui::WidgetText>) -> egui::Button<'static> {
    egui::Button::new(label.into())
        .fill(VOID_PANEL)
        .stroke(Stroke::new(1.0_f32, GRAPHITE_LIGHT))
        .corner_radius(CornerRadius::same(2))
}

/// Framed warm burnt-iron card container.
pub fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BURNT_IRON_DARK)
        .stroke(Stroke::new(1.0_f32, BURNT_IRON_BORDER))
        .inner_margin(egui::Margin::same(6))
        .corner_radius(CornerRadius {
            nw: 1,
            ne: 8,
            sw: 1,
            se: 1,
        })
}

/// Deep blackened-metal data/table well.
pub fn well_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(BLACKENED_METAL)
        .stroke(Stroke::new(1.0_f32, BURNT_IRON_BORDER))
        .inner_margin(egui::Margin::same(6))
        .corner_radius(CornerRadius::same(2))
}

/// Status pill badge (e.g. `● WATCHING LOGS`, `STATUS: STANDBY`, `CLEAR`).
pub fn status_pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32, border: Color32) {
    ui.add(
        egui::Button::new(RichText::new(text).color(fg).strong().size(12.0))
            .sense(egui::Sense::hover())
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(2)
            .min_size(egui::vec2(0., CONTROL_HEIGHT))
            .truncate(),
    );
}

/// Draw connection indicators independently of font coverage.
pub fn presence_dot(ui: &mut egui::Ui, color: Color32, online: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10., CONTROL_HEIGHT), egui::Sense::hover());
    if online {
        ui.painter().circle_filled(rect.center(), 3.5, color);
    } else {
        ui.painter()
            .circle_stroke(rect.center(), 3.5, Stroke::new(1.4_f32, color));
    }
}

/// Shared log watcher state and action for radar and combat.
pub fn log_watcher_controls(ui: &mut egui::Ui, active: &mut bool) {
    let (status, fg, bg, action) = if *active {
        (
            "ACTIVE",
            STATUS_ONLINE,
            STATUS_ONLINE_BG,
            "Stop watching logs",
        )
    } else {
        (
            "STANDBY",
            HUD_AMBER,
            BURNT_IRON_LIGHT,
            "Start watching logs",
        )
    };
    status_pill(ui, status, fg, bg, fg);
    let button = if *active {
        slate_button(action)
    } else {
        crimson_button(action)
    };
    if ui.add(button).clicked() {
        *active = !*active;
    }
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

pub const CONTROL_HEIGHT: f32 = 24.;

/// Keep the editor viewport independent of the number of pasted lines.
/// Return the edit response so debounce and focus handling stay with the caller.
pub fn bounded_editor(
    ui: &mut egui::Ui,
    key: &str,
    rows: usize,
    width: f32,
    editor: egui::TextEdit<'_>,
) -> egui::Response {
    let line = ui.text_style_height(&TextStyle::Monospace);
    let budget = ui.ctx().screen_rect().height();
    let rows = if budget < 620. {
        rows.min(3)
    } else if budget < 800. {
        rows.min(5)
    } else {
        rows
    };
    editor_at_height(ui, key, line * rows as f32 + 8., width, editor)
}

/// Fixed viewport shared by paired editors, with independent vertical scrolling.
pub(crate) fn editor_at_height(
    ui: &mut egui::Ui,
    key: &str,
    height: f32,
    width: f32,
    editor: egui::TextEdit<'_>,
) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, height),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt(key)
                .auto_shrink([false, false])
                .min_scrolled_height(height)
                .max_height(height)
                .show(ui, |ui| {
                    ui.add(
                        editor
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .min_size(egui::vec2(0., height)),
                    )
                })
                .inner
        },
    )
    .inner
}

#[cfg(test)]
mod compact_layout_tests {
    use super::*;
    use crate::subsystems::combat::CombatService;
    use crate::ui::tabs::{combat_tab, composition_tab};

    fn measure(size: egui::Vec2, mut draw: impl FnMut(&mut egui::Ui)) -> egui::Vec2 {
        let ctx = egui::Context::default();
        apply_angel_cartel_theme(&ctx);
        let mut used = egui::Vec2::ZERO;
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        let bounds = egui::vec2(size.x - 40., size.y - 156.);
                        let mut tab = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, bounds)),
                        );
                        draw(&mut tab);
                        used = tab.min_rect().size();
                    });
            });
        }
        used
    }

    #[test]
    fn navigation_fits_compact_and_full_widths() {
        let items = [
            "Live Intel Radar",
            "Combat Threat HUD",
            "D-Scan",
            "Composition",
            "Map",
            "Anokis",
            "Utilities",
            "Fitting",
            "XMPP",
            "VOIP",
        ]
        .map(|name| (name, name));
        let mut selected = items[9].0;
        for w in [420., 600., 760., 960., 1060., 1360.] {
            let used = measure(egui::vec2(w, 500.), |ui| {
                crate::ui::instruments::tabs(ui, items, &mut selected)
            });
            assert!(
                (used.x - (w - 40.)).abs() < 2. && used.y <= 35.,
                "{w}: {used:?}"
            );
        }
    }
    #[test]
    fn large_pastes_keep_editor_bounds() {
        for screen in [egui::vec2(760., 500.), egui::vec2(1360., 840.)] {
            let editor = |mut text: String| {
                measure(screen, |ui| {
                    bounded_editor(
                        ui,
                        "paste_test",
                        5,
                        ui.available_width(),
                        egui::TextEdit::multiline(&mut text).code_editor(),
                    );
                })
            };
            assert_eq!(
                editor(String::new()),
                editor("Tritanium 1000\n".repeat(1000))
            );
        }
    }

    #[test]
    fn composition_and_combat_fit_client_area() {
        for size in [
            egui::vec2(760., 500.),
            egui::vec2(960., 640.),
            egui::vec2(1360., 840.),
        ] {
            let mut comp = composition_tab::CompositionTabState::default();
            comp.friendly_input = "Caracal\n".repeat(100);
            comp.hostile_input = "Sabre\n".repeat(100);
            let mut hud = combat_tab::CombatTabState::default();
            let mut combat = CombatService::default();
            combat.ingest_text_block(combat_tab::SIMULATED_COMBAT_LOG);
            let composition = measure(size, |ui| composition_tab::show(ui, &mut comp));
            let combat = measure(size, |ui| combat_tab::show(ui, &mut hud, &mut combat));
            let avail = size - egui::vec2(40., 156.);
            for used in [composition, combat] {
                assert!(
                    used.x <= avail.x + 1. && used.y <= avail.y + 1.,
                    "Panel {used:?} exceeds {avail:?}"
                );
            }
        }
    }
}

/// Dim only empty-field hints. Actual input retains the normal foreground.
pub fn placeholder(text: &str) -> RichText {
    RichText::new(text)
        .italics()
        .color(BONE_IVORY.gamma_multiply(0.68))
}
