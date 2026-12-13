// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================

//! Tab 2: Combat Threat HUD.
//!
//! Displays live engagement status, rolling and peak DPS telemetry with a 60s
//! sparkline, repair and capacitor warfare rates, incoming damage profile, top
//! hostile attackers, 15s active EWAR table, and a virtualized 7-column combat
//! event stream with async CSV export.

use crate::subsystems::combat::{CombatFeedRow, CombatMetrics, CombatService};
use crate::ui::theme;
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Color32, CornerRadius, Pos2, ProgressBar, RichText, ScrollArea, Sense, Stroke, Vec2};
use std::thread;

const STREAM_ROW_HEIGHT: f32 = 20.0;

pub(crate) const SIMULATED_COMBAT_LOG: &str = "\
[ 2026.11.30 12:00:01 ] (combat) 412 from HostilePilot [Sabre] - 200mm AutoCannon II - Hits\n\
[ 2026.11.30 12:00:02 ] (combat) 285 to You - AngelScout [Dramiel] - Heavy Pulse Laser II - EM - Penetrates\n\
[ 2026.11.30 12:00:03 ] (combat) 510 to HostilePilot - 200mm AutoCannon II - Smashes\n\
[ 2026.11.30 12:00:03 ] (combat) 360 remote shield boosted to you by LogiWing - Large Remote Shield Booster II\n\
[ 2026.11.30 12:00:04 ] (combat) 240 GJ energy neutralized from BhaalgornPilot [Bhaalgorn] - Heavy Energy Neutralizer II\n\
[ 2026.11.30 12:00:04 ] (combat) Warp scramble attempt from HostilePilot [Sabre] to you";

/// Persistent UI state for the Combat Threat HUD tab.
#[derive(Default)]
pub struct CombatTabState {
    /// Single-line gamelog input box for manual test ingestion.
    pub paste_log_input: String,
    /// Status message from the most recent CSV export attempt.
    pub export_status: String,
    export_is_error: bool,
    spark_in_pts: Vec<Pos2>,
    spark_out_pts: Vec<Pos2>,
    csv_export_rx: Option<Receiver<Result<Option<String>, String>>>,
}

/// Render a single labeled damage-channel percentage bar.
fn damage_bar_row(ui: &mut egui::Ui, label: &str, pct: f32, col: Color32) {
    let pct_clean = if pct.is_finite() {
        pct.clamp(0.0, 1.0)
    } else {
        0.0
    };
    ui.horizontal(|ui| {
        ui.add_sized(
            [52., 16.],
            egui::Label::new(RichText::new(label).color(col).small()).truncate(),
        );
        ui.add(
            ProgressBar::new(pct_clean)
                .desired_width((ui.available_width() - 54.).max(28.))
                .desired_height(6.)
                .fill(col),
        );
        ui.label(RichText::new(format!("{:.1}%", pct_clean * 100.)).small());
    });
}

/// Project a DPS time series into screen-space polyline coordinates inside `rect`.
fn fill_sparkline_pts(series: &[f32], rect: egui::Rect, max_val: f32, out: &mut Vec<Pos2>) {
    out.clear();
    if series.len() < 2 || rect.width() < 8.0 || !max_val.is_finite() || max_val <= 0.0 {
        return;
    }
    let step_x = (rect.width() - 8.0) / (series.len() - 1) as f32;
    let plot_h = (rect.height() - 10.0).max(1.0);
    for (i, &v) in series.iter().enumerate() {
        let x = rect.min.x + 4.0 + i as f32 * step_x;
        let clean = if v.is_finite() { v } else { 0.0 };
        let norm = (clean / max_val).clamp(0.0, 1.0);
        let y = rect.max.y - 4.0 - norm * plot_h;
        out.push(Pos2::new(x, y));
    }
}

/// Draw the 60-second incoming/outgoing DPS sparkline canvas.
fn draw_dps_sparkline(
    ui: &mut egui::Ui,
    in_series: &[f32],
    out_series: &[f32],
    in_buf: &mut Vec<Pos2>,
    out_buf: &mut Vec<Pos2>,
) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(
            ui.available_width(),
            (ui.available_height() * 0.10).clamp(24., 72.),
        ),
        Sense::hover(),
    );
    if rect.width() < 8.0 || rect.height() < 12.0 {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), theme::BLACKENED_METAL);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT),
        egui::StrokeKind::Inside,
    );

    let max_val = in_series
        .iter()
        .chain(out_series.iter())
        .fold(
            10.0f32,
            |acc, &v| if v.is_finite() { acc.max(v) } else { acc },
        );

    fill_sparkline_pts(in_series, rect, max_val, in_buf);
    let in_stroke = Stroke::new(1.8_f32, theme::CARTEL_ALERT);
    for w in in_buf.windows(2) {
        painter.line_segment([w[0], w[1]], in_stroke);
    }

    fill_sparkline_pts(out_series, rect, max_val, out_buf);
    let out_stroke = Stroke::new(1.8_f32, theme::STATUS_ONLINE);
    for w in out_buf.windows(2) {
        painter.line_segment([w[0], w[1]], out_stroke);
    }

    painter.text(
        Pos2::new(rect.min.x + 6.0, rect.min.y + 8.0),
        egui::Align2::LEFT_TOP,
        format!(
            "60s DPS Sparkline (Peak {:.0} DPS) — Red: IN | Green: OUT",
            max_val
        ),
        egui::FontId::proportional(12.0),
        theme::BONE_MUTED,
    );
}

/// Poll the background CSV export worker and update export status when finished.
fn poll_csv_export(state: &mut CombatTabState) {
    let Some(ref rx) = state.csv_export_rx else {
        return;
    };
    match rx.try_recv() {
        Ok(Ok(Some(msg))) => {
            state.export_status = msg;
            state.export_is_error = false;
            state.csv_export_rx = None;
        }
        Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {
            state.csv_export_rx = None;
        }
        Ok(Err(err)) => {
            state.export_status = err;
            state.export_is_error = true;
            state.csv_export_rx = None;
        }
        Err(TryRecvError::Empty) => {}
    }
}

/// Launch a background save-file dialog to write the combat session CSV.
fn spawn_csv_export(ctx: egui::Context, state: &mut CombatTabState, combat: &CombatService) {
    let csv = combat.export_session_csv();
    let (tx, rx) = bounded(1);
    state.csv_export_rx = Some(rx);
    thread::spawn(move || {
        let res = match rfd::FileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name("aura_combat_session.csv")
            .save_file()
        {
            Some(path) => match std::fs::write(&path, csv) {
                Ok(()) => Ok(Some(format!("Saved {}", path.display()))),
                Err(err) => Err(format!("CSV export failed: {}", err)),
            },
            None => Ok(None),
        };
        let _ = tx.send(res);
        ctx.request_repaint();
    });
}

/// Render engagement status and the gamelog monitor toggle.
fn render_monitor(ui: &mut egui::Ui, m: &CombatMetrics, combat: &mut CombatService) {
    let (eng_txt, eng_fg, eng_bg) = if m.is_engaged {
        (
            "HOSTILE ENGAGEMENT",
            theme::CARTEL_ALERT,
            Color32::from_rgb(0x2E, 0x10, 0x10),
        )
    } else {
        ("STANDBY", theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG)
    };
    theme::status_pill(ui, eng_txt, eng_fg, eng_bg, eng_fg);

    let (mon_txt, mon_fg, mon_bg) = if combat.monitoring_active {
        (
            "Stop watching logs",
            theme::STATUS_ONLINE,
            theme::STATUS_ONLINE_BG,
        )
    } else {
        ("Start watching logs", theme::BONE_MUTED, theme::VOID_PANEL)
    };
    let mon_btn = egui::Button::new(RichText::new(mon_txt).color(mon_fg).strong())
        .fill(mon_bg)
        .stroke(Stroke::new(1.0_f32, mon_fg));
    if ui.add(mon_btn).clicked() {
        combat.monitoring_active = !combat.monitoring_active;
    }
}

fn render_metrics(ui: &mut egui::Ui, m: &CombatMetrics) {
    let metrics = [
        (
            "IN DPS",
            m.in_dps_10s,
            m.peak_in_dps,
            theme::CARTEL_ALERT,
            "Incoming DPS · 10 seconds / peak",
        ),
        (
            "OUT DPS",
            m.out_dps_10s,
            m.peak_out_dps,
            theme::STATUS_ONLINE,
            "Outgoing DPS · 10 seconds / peak",
        ),
        (
            "Total",
            m.total_out_dmg as f64,
            m.total_in_dmg as f64,
            theme::BONE_WHITE,
            "Total damage · dealt / taken",
        ),
        (
            "Rep",
            m.in_rep_10s,
            m.out_rep_10s,
            theme::HUD_CYAN,
            "HP/s · incoming / outgoing · 10 seconds",
        ),
        (
            "Cap",
            m.in_neut_10s,
            m.out_neut_10s,
            theme::HUD_AMBER,
            "GJ/s · incoming / outgoing neutralization · 10 seconds",
        ),
    ];
    ui.columns(metrics.len(), |cols| {
        for (col, (label, a, b, color, hint)) in cols.iter_mut().zip(metrics) {
            let text = format!("{label}  {a:.0} / {b:.0}");
            col.add_sized(
                [col.available_width(), theme::CONTROL_HEIGHT],
                egui::Button::new(RichText::new(&text).size(12.).color(color))
                    .sense(Sense::hover())
                    .fill(theme::VOID_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
                    .truncate(),
            )
            .on_hover_text(format!("{hint}\n{text}"));
        }
    });
}
/// Render the right-aligned RESET, Export CSV, and SIMULATE toolbar controls.
fn render_telemetry_actions(
    ui: &mut egui::Ui,
    state: &mut CombatTabState,
    combat: &mut CombatService,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui.add(theme::slate_button("RESET")).clicked() {
            combat.clear();
            state.export_status.clear();
            state.export_is_error = false;
        }
        let exporting = state.csv_export_rx.is_some();
        let export_lbl = if exporting {
            "Exporting..."
        } else {
            "Export CSV"
        };
        if ui
            .add_enabled(!exporting, theme::slate_button(export_lbl))
            .clicked()
        {
            spawn_csv_export(ui.ctx().clone(), state, combat);
        }
        if ui.add(theme::slate_button("SIMULATE")).clicked() {
            combat.ingest_text_block(SIMULATED_COMBAT_LOG);
        }
    });
}

/// Render the top telemetry card with status pills, controls, DPS sparkline, and export status.
fn render_telemetry_bar(
    ui: &mut egui::Ui,
    state: &mut CombatTabState,
    combat: &mut CombatService,
    m: &CombatMetrics,
) {
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            render_monitor(ui, m, combat);
            render_telemetry_actions(ui, state, combat);
        });
        render_metrics(ui, m);

        draw_dps_sparkline(
            ui,
            &m.dps_series_in,
            &m.dps_series_out,
            &mut state.spark_in_pts,
            &mut state.spark_out_pts,
        );
        if !state.export_status.is_empty() {
            let status_col = if state.export_is_error {
                theme::CARTEL_ALERT
            } else {
                theme::HUD_CYAN
            };
            ui.label(
                RichText::new(&state.export_status)
                    .color(status_col)
                    .small(),
            );
        }
    });
}

/// Render the 60-second incoming elemental damage profile card.
fn render_damage_profile_card(ui: &mut egui::Ui, m: &CombatMetrics) {
    theme::card_frame().show(ui, |ui| {
        let h = (ui.available_height() * 0.46).clamp(104., 170.);
        ui.set_min_height(h);
        ui.label(
            RichText::new("DAMAGE PROFILE (60s)")
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );
        ui.separator();
        ui.spacing_mut().interact_size.y = 16.;
        ui.spacing_mut().item_spacing.y = 2.;
        damage_bar_row(ui, "EM", m.em_pct, theme::HUD_CYAN);
        damage_bar_row(ui, "Thermal", m.thermal_pct, theme::ARMOR_ORANGE);
        damage_bar_row(ui, "Kinetic", m.kinetic_pct, theme::HULL_GRAY);
        damage_bar_row(ui, "Explosive", m.explosive_pct, theme::CARTEL_ALERT);
    });
}

/// Render the top hostile attackers table card.
fn render_top_attackers_card(ui: &mut egui::Ui, m: &CombatMetrics) {
    theme::card_frame().show(ui, |ui| {
        let h = (ui.available_height() * 0.46).clamp(104., 170.);
        ui.set_min_height(h);
        ui.label(
            RichText::new("TOP HOSTILE ATTACKERS")
                .color(theme::BONE_WHITE)
                .strong()
                .small(),
        );
        ui.separator();
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), h - 44.));
            ScrollArea::both()
                .id_salt("combat_attackers")
                .min_scrolled_height(40.)
                .max_height(h - 44.)
                .show(ui, |ui| {
                    egui::Grid::new("attackers_grid")
                        .striped(true)
                        .min_col_width(58.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Pilot").strong().small());
                            ui.label(RichText::new("Hull").strong().small());
                            ui.label(RichText::new("Total").strong().small());
                            ui.label(RichText::new("DPS").strong().small());
                            ui.end_row();
                            for a in &m.top_attackers {
                                ui.label(RichText::new(&a.attacker).small());
                                ui.label(RichText::new(&a.ship).color(theme::HUD_AMBER).small());
                                ui.label(RichText::new(a.total_dmg.to_string()).small());
                                ui.label(
                                    RichText::new(format!("{:.0}", a.dps_60s))
                                        .color(theme::CARTEL_ALERT)
                                        .small(),
                                );
                                ui.end_row();
                            }
                        });
                });
        });
    });
}

/// Render the 15-second deduplicated active incoming EWAR table card.
fn render_active_ewar_card(ui: &mut egui::Ui, m: &CombatMetrics) {
    theme::card_frame().show(ui, |ui| {
        let h = (ui.available_height() * 0.46).clamp(104., 170.);
        ui.set_min_height(h);
        ui.label(
            RichText::new(format!(
                "INCOMING EWAR (15s) [{}]",
                m.active_ewar_rows.len()
            ))
            .color(theme::HUD_AMBER)
            .strong()
            .small(),
        );
        ui.separator();
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), h - 44.));
            ScrollArea::both()
                .id_salt("combat_ewar_table")
                .min_scrolled_height(40.)
                .max_height(h - 44.)
                .show(ui, |ui| {
                    egui::Grid::new("ewar_grid")
                        .striped(true)
                        .min_col_width(48.0)
                        .show(ui, |ui| {
                            ui.label(RichText::new("Attacker").strong().small());
                            ui.label(RichText::new("Ship").strong().small());
                            ui.label(RichText::new("Type").strong().small());
                            ui.label(RichText::new("Intensity").strong().small());
                            ui.label(RichText::new("Age").strong().small());
                            ui.end_row();
                            for row in &m.active_ewar_rows {
                                ui.label(RichText::new(&row.attacker).small());
                                ui.label(RichText::new(&row.ship).color(theme::HUD_AMBER).small());
                                ui.label(
                                    RichText::new(&row.ewar_type)
                                        .color(theme::CARTEL_ALERT)
                                        .strong()
                                        .small(),
                                );
                                ui.label(RichText::new(&row.intensity).small());
                                ui.label(
                                    RichText::new(format!("{}s", row.age_secs))
                                        .color(theme::BONE_MUTED)
                                        .small(),
                                );
                                ui.end_row();
                            }
                        });
                });
        });
    });
}

/// Render the middle 3-column split: damage profile, top attackers, and active EWAR.
fn render_mid_panels(ui: &mut egui::Ui, m: &CombatMetrics) {
    ui.columns(3, |cols| {
        render_damage_profile_card(&mut cols[0], m);
        render_top_attackers_card(&mut cols[1], m);
        render_active_ewar_card(&mut cols[2], m);
    });
}

/// Determine the accent color for a combat event stream row based on event kind.
fn stream_row_color(r: &CombatFeedRow) -> Color32 {
    if r.is_ewar {
        theme::HUD_AMBER
    } else if r.is_repair {
        theme::HUD_CYAN
    } else if r.is_incoming {
        theme::CARTEL_ALERT
    } else {
        theme::STATUS_ONLINE
    }
}

/// Render a single 7-column row inside the virtualized combat event stream.
fn render_event_stream_row(
    ui: &mut egui::Ui,
    idx: usize,
    r: &CombatFeedRow,
    col_widths: &[f32; 7],
    table_w: f32,
) {
    let row_col = stream_row_color(r);
    let (row_rect, _) =
        ui.allocate_exact_size(egui::vec2(table_w, STREAM_ROW_HEIGHT), Sense::hover());
    if idx % 2 == 1 {
        ui.painter()
            .rect_filled(row_rect, 0.0, theme::BURNT_IRON_DARK);
    }

    ui.scope_builder(egui::UiBuilder::new().max_rect(row_rect), |ui| {
        ui.horizontal(|ui| {
            ui.add_sized(
                [col_widths[0], STREAM_ROW_HEIGHT],
                egui::Label::new(
                    RichText::new(&r.time_str)
                        .monospace()
                        .color(theme::BONE_MUTED)
                        .small(),
                )
                .truncate(),
            );
            ui.add_sized(
                [col_widths[1], STREAM_ROW_HEIGHT],
                egui::Label::new(
                    RichText::new(&r.direction)
                        .monospace()
                        .color(row_col)
                        .strong()
                        .small(),
                )
                .truncate(),
            );
            ui.add_sized(
                [col_widths[2], STREAM_ROW_HEIGHT],
                egui::Label::new(RichText::new(&r.amount).monospace().color(row_col).small())
                    .truncate(),
            );
            ui.add_sized(
                [col_widths[3], STREAM_ROW_HEIGHT],
                egui::Label::new(RichText::new(&r.source).small()).truncate(),
            )
            .on_hover_text(&r.source);
            ui.add_sized(
                [col_widths[4], STREAM_ROW_HEIGHT],
                egui::Label::new(RichText::new(&r.weapon).small()).truncate(),
            )
            .on_hover_text(&r.weapon);
            ui.add_sized(
                [col_widths[5], STREAM_ROW_HEIGHT],
                egui::Label::new(RichText::new(&r.kind).color(theme::BONE_IVORY).small())
                    .truncate(),
            );
            ui.add_sized(
                [col_widths[6], STREAM_ROW_HEIGHT],
                egui::Label::new(RichText::new(&r.quality).color(theme::BONE_MUTED).small())
                    .truncate(),
            );
        });
    });
}

/// Render the horizontally scrollable, vertically virtualized 7-column event table.
fn render_event_stream_table(ui: &mut egui::Ui, combat: &CombatService, stream_h: f32) {
    let avail_w = ui.available_width();
    let base_cols = [72.0_f32, 46.0, 80.0, 210.0, 200.0, 74.0, 108.0];
    let min_total: f32 = base_cols.iter().sum::<f32>() + 24.0;
    let extra = (avail_w - min_total).max(0.0);
    let col_widths = [
        base_cols[0],
        base_cols[1],
        base_cols[2],
        base_cols[3] + extra * 0.5,
        base_cols[4] + extra * 0.5,
        base_cols[5],
        base_cols[6],
    ];
    let table_w = avail_w.max(min_total);

    ScrollArea::horizontal()
        .id_salt("combat_stream_hscroll")
        .show(ui, |ui| {
            ui.set_min_width(table_w);
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.horizontal(|ui| {
                let headers = [
                    "Time",
                    "Dir",
                    "Amount",
                    "Source / Target",
                    "Weapon / Info",
                    "Type",
                    "Quality",
                ];
                for (hdr, w) in headers.iter().zip(col_widths) {
                    ui.add_sized(
                        [w, STREAM_ROW_HEIGHT],
                        egui::Label::new(RichText::new(*hdr).strong().small()).truncate(),
                    );
                }
            });
            ui.separator();

            let v_h = (stream_h - 32.0).max(16.0);
            let total_rows = combat.structured_feed.len();
            ScrollArea::vertical()
                .id_salt("combat_stream_grid")
                .min_scrolled_height(16.)
                .max_height(v_h)
                .show_rows(ui, STREAM_ROW_HEIGHT, total_rows, |ui, row_range| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for idx in row_range {
                        if let Some(r) = combat.structured_feed.get(idx) {
                            render_event_stream_row(ui, idx, r, &col_widths, table_w);
                        }
                    }
                });
        });
}

/// Render the bottom full-width live combat and gamelog event stream card.
fn render_event_stream(ui: &mut egui::Ui, state: &mut CombatTabState, combat: &mut CombatService) {
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("LIVE COMBAT & GAMELOG EVENT STREAM")
                    .color(theme::BONE_WHITE)
                    .strong()
                    .small(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(theme::slate_button("Parse Line")).clicked()
                    && !state.paste_log_input.trim().is_empty()
                {
                    combat.ingest_text_block(&state.paste_log_input);
                    state.paste_log_input.clear();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut state.paste_log_input)
                        .desired_width(ui.available_width().clamp(80., 300.))
                        .hint_text(theme::placeholder("Paste gamelog line to test...")),
                );
            });
        });
        ui.separator();

        let stream_h = (ui.available_height() - 14.0).max(36.0);
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), stream_h));
            if combat.structured_feed.is_empty() {
                ui.label(
                    RichText::new(
                        "Waiting for EVE Gamelog events. Click Start watching logs or SIMULATE to test.",
                    )
                    .color(theme::BONE_MUTED)
                    .italics()
                    .small(),
                );
            } else {
                render_event_stream_table(ui, combat, stream_h);
            }
        });
    });
}

/// Render Tab 2 (Combat Threat HUD).
pub fn show(ui: &mut egui::Ui, state: &mut CombatTabState, combat: &mut CombatService) {
    poll_csv_export(state);
    let m = combat.metrics();
    render_telemetry_bar(ui, state, combat, &m);
    render_mid_panels(ui, &m);
    render_event_stream(ui, state, combat);
}
