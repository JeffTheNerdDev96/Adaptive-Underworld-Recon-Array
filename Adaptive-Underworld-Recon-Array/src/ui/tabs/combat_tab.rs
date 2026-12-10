// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 2: Combat Threat HUD (Engagement Status, Peak/Rolling DPS, Sparkline,
// Repairs, Cap Warfare, Top Attackers, 15s Active EWAR, 7-Col Event Stream)

use crate::subsystems::combat::CombatService;
use crate::ui::theme;
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use egui::{Color32, CornerRadius, Pos2, ProgressBar, RichText, ScrollArea, Sense, Stroke, Vec2};
use std::thread;

const STREAM_ROW_HEIGHT: f32 = 20.0;

#[derive(Default)]
pub struct CombatTabState {
    pub paste_log_input: String,
    pub export_status: String,
    export_is_error: bool,
    spark_in_pts: Vec<Pos2>,
    spark_out_pts: Vec<Pos2>,
    csv_export_rx: Option<Receiver<Result<Option<String>, String>>>,
}

fn damage_bar_row(ui: &mut egui::Ui, label: &str, pct: f32, col: Color32) {
    let pct_clean = if pct.is_finite() {
        pct.clamp(0.0, 1.0)
    } else {
        0.0
    };
    ui.horizontal(|ui| {
        egui::Frame::NONE
            .fill(theme::VOID_PANEL)
            .stroke(Stroke::new(1.0_f32, theme::GRAPHITE_LIGHT))
            .inner_margin(egui::Margin::symmetric(8, 2))
            .corner_radius(CornerRadius::same(4))
            .show(ui, |ui| {
                ui.label(RichText::new(label).color(col).strong().small());
            });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{:.1}%", pct_clean * 100.0))
                    .color(theme::BONE_WHITE)
                    .small(),
            );
        });
    });
    ui.add(ProgressBar::new(pct_clean).desired_height(5.0).fill(col));
    ui.add_space(2.0);
}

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

fn draw_dps_sparkline(
    ui: &mut egui::Ui,
    in_series: &[f32],
    out_series: &[f32],
    in_buf: &mut Vec<Pos2>,
    out_buf: &mut Vec<Pos2>,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 72.0), Sense::hover());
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
        egui::FontId::proportional(10.0),
        theme::BONE_MUTED,
    );
}

pub fn show(ui: &mut egui::Ui, state: &mut CombatTabState, combat: &mut CombatService) {
    // Poll async CSV export worker if running
    if let Some(ref rx) = state.csv_export_rx {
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

    let m = combat.metrics();

    // Top telemetry bar: engagement badge, monitor toggle, rolling/peak DPS, totals, rep/cap
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let (eng_txt, eng_fg, eng_bg) = if m.is_engaged {
                (
                    "STATUS: HOSTILE ENGAGEMENT",
                    theme::CARTEL_ALERT,
                    Color32::from_rgb(0x2E, 0x10, 0x10),
                )
            } else {
                ("STATUS: STANDBY", theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG)
            };
            theme::status_pill(ui, eng_txt, eng_fg, eng_bg, eng_fg);

            let (mon_txt, mon_fg, mon_bg) = if combat.monitoring_active {
                ("● WATCHING GAMELOGS", theme::STATUS_ONLINE, theme::STATUS_ONLINE_BG)
            } else {
                ("○ GAMELOGS PAUSED", theme::BONE_MUTED, theme::VOID_PANEL)
            };
            let mon_btn = egui::Button::new(RichText::new(mon_txt).color(mon_fg).strong().small())
                .fill(mon_bg)
                .stroke(Stroke::new(1.0_f32, mon_fg));
            if ui.add(mon_btn).clicked() {
                combat.monitoring_active = !combat.monitoring_active;
            }

            theme::status_pill(
                ui,
                &format!("IN DPS (10s/Peak): {:.0} / {:.0}", m.in_dps_10s, m.peak_in_dps),
                theme::CARTEL_ALERT,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            theme::status_pill(
                ui,
                &format!("OUT DPS (10s/Peak): {:.0} / {:.0}", m.out_dps_10s, m.peak_out_dps),
                theme::STATUS_ONLINE,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            theme::status_pill(
                ui,
                &format!("TOTAL (Dealt/Taken): {} / {}", m.total_out_dmg, m.total_in_dmg),
                theme::BONE_WHITE,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            theme::status_pill(
                ui,
                &format!("REP (10s): +{:.0} / {:.0} HP/s", m.in_rep_10s, m.out_rep_10s),
                theme::HUD_CYAN,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );
            theme::status_pill(
                ui,
                &format!("CAP (10s): -{:.0} / {:.0} GJ/s", m.in_neut_10s, m.out_neut_10s),
                theme::HUD_AMBER,
                theme::VOID_PANEL,
                theme::GRAPHITE_LIGHT,
            );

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
                    let csv = combat.export_session_csv();
                    let (tx, rx) = bounded(1);
                    let repaint_ctx = ui.ctx().clone();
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
                        repaint_ctx.request_repaint();
                    });
                }
                if ui.add(theme::slate_button("SIMULATE")).clicked() {
                    let demo = "[ 2026.11.30 12:00:01 ] (combat) 412 from HostilePilot [Sabre] - 200mm AutoCannon II - Hits\n\
                                [ 2026.11.30 12:00:02 ] (combat) 285 to You - AngelScout [Dramiel] - Heavy Pulse Laser II - EM - Penetrates\n\
                                [ 2026.11.30 12:00:03 ] (combat) 510 to HostilePilot - 200mm AutoCannon II - Smashes\n\
                                [ 2026.11.30 12:00:03 ] (combat) 360 remote shield boosted to you by LogiWing - Large Remote Shield Booster II\n\
                                [ 2026.11.30 12:00:04 ] (combat) 240 GJ energy neutralized from BhaalgornPilot [Bhaalgorn] - Heavy Energy Neutralizer II\n\
                                [ 2026.11.30 12:00:04 ] (combat) Warp scramble attempt from HostilePilot [Sabre] to you";
                    combat.ingest_text_block(demo);
                }
            });
        });

        ui.add_space(4.0);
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
            ui.label(RichText::new(&state.export_status).color(status_col).small());
        }
    });

    // Middle 3-column split: Damage Profile + Top Attackers + Live 15s Active EWAR
    ui.columns(3, |cols| {
        theme::card_frame().show(&mut cols[0], |ui| {
            ui.set_min_height(170.0);
            ui.label(
                RichText::new("INCOMING DAMAGE PROFILE (60s)")
                    .color(theme::BONE_WHITE)
                    .strong()
                    .small(),
            );
            ui.separator();
            damage_bar_row(ui, "EM", m.em_pct, theme::HUD_CYAN);
            damage_bar_row(ui, "Thermal", m.thermal_pct, theme::ARMOR_ORANGE);
            damage_bar_row(ui, "Kinetic", m.kinetic_pct, theme::HULL_GRAY);
            damage_bar_row(ui, "Explosive", m.explosive_pct, theme::CARTEL_ALERT);
        });

        theme::card_frame().show(&mut cols[1], |ui| {
            ui.set_min_height(170.0);
            ui.label(
                RichText::new("TOP HOSTILE ATTACKERS")
                    .color(theme::BONE_WHITE)
                    .strong()
                    .small(),
            );
            ui.separator();
            theme::well_frame().show(ui, |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), 125.0));
                ScrollArea::both()
                    .id_salt("combat_attackers")
                    .max_height(125.0)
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
                                    ui.label(
                                        RichText::new(&a.ship).color(theme::HUD_AMBER).small(),
                                    );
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

        theme::card_frame().show(&mut cols[2], |ui| {
            ui.set_min_height(170.0);
            ui.label(
                RichText::new(format!(
                    "⚠ ACTIVE INCOMING EWAR (15s) [{}]",
                    m.active_ewar_rows.len()
                ))
                .color(theme::HUD_AMBER)
                .strong()
                .small(),
            );
            ui.separator();
            theme::well_frame().show(ui, |ui| {
                ui.set_min_size(egui::vec2(ui.available_width(), 125.0));
                ScrollArea::both()
                    .id_salt("combat_ewar_table")
                    .max_height(125.0)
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
                                    ui.label(
                                        RichText::new(&row.ship).color(theme::HUD_AMBER).small(),
                                    );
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
    });

    // Bottom full-width card: 7-column color-coded LIVE COMBAT & GAMELOG EVENT STREAM (virtualized)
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
                        .desired_width(300.0)
                        .hint_text("Paste gamelog line to test..."),
                );
            });
        });
        ui.separator();

        let stream_h = (ui.available_height() - 12.0).max(110.0);
        theme::well_frame().show(ui, |ui| {
            ui.set_min_size(egui::vec2(ui.available_width(), stream_h));
            if combat.structured_feed.is_empty() {
                ui.label(
                    RichText::new("Waiting for EVE Gamelog events. Click WATCHING GAMELOGS or SIMULATE to test.")
                        .color(theme::BONE_MUTED)
                        .italics()
                        .small(),
                );
            } else {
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
                        // Sticky 7-column header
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
                                    egui::Label::new(RichText::new(*hdr).strong().small())
                                        .truncate(),
                                );
                            }
                        });
                        ui.separator();

                        let v_h = (stream_h - 28.0).max(76.0);
                        let total_rows = combat.structured_feed.len();
                        ScrollArea::vertical()
                            .id_salt("combat_stream_grid")
                            .max_height(v_h)
                            .show_rows(ui, STREAM_ROW_HEIGHT, total_rows, |ui, row_range| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for idx in row_range {
                                    let Some(r) = combat.structured_feed.get(idx) else {
                                        continue;
                                    };
                                    let row_col = if r.is_ewar {
                                        theme::HUD_AMBER
                                    } else if r.is_repair {
                                        theme::HUD_CYAN
                                    } else if r.is_incoming {
                                        theme::CARTEL_ALERT
                                    } else {
                                        theme::STATUS_ONLINE
                                    };

                                    let (row_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(table_w, STREAM_ROW_HEIGHT),
                                        Sense::hover(),
                                    );
                                    if idx % 2 == 1 {
                                        ui.painter().rect_filled(
                                            row_rect,
                                            0.0,
                                            theme::BURNT_IRON_DARK,
                                        );
                                    }

                                    ui.scope_builder(
                                        egui::UiBuilder::new().max_rect(row_rect),
                                        |ui| {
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
                                                    egui::Label::new(
                                                        RichText::new(&r.amount)
                                                            .monospace()
                                                            .color(row_col)
                                                            .small(),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.add_sized(
                                                    [col_widths[3], STREAM_ROW_HEIGHT],
                                                    egui::Label::new(
                                                        RichText::new(&r.source).small(),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&r.source);
                                                ui.add_sized(
                                                    [col_widths[4], STREAM_ROW_HEIGHT],
                                                    egui::Label::new(
                                                        RichText::new(&r.weapon).small(),
                                                    )
                                                    .truncate(),
                                                )
                                                .on_hover_text(&r.weapon);
                                                ui.add_sized(
                                                    [col_widths[5], STREAM_ROW_HEIGHT],
                                                    egui::Label::new(
                                                        RichText::new(&r.kind)
                                                            .color(theme::BONE_IVORY)
                                                            .small(),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.add_sized(
                                                    [col_widths[6], STREAM_ROW_HEIGHT],
                                                    egui::Label::new(
                                                        RichText::new(&r.quality)
                                                            .color(theme::BONE_MUTED)
                                                            .small(),
                                                    )
                                                    .truncate(),
                                                );
                                            });
                                        },
                                    );
                                }
                            });
                    });
            }
        });
    });
}
