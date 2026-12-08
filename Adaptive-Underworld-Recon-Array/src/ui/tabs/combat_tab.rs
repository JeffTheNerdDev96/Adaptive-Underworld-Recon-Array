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
use egui::{Color32, CornerRadius, Pos2, ProgressBar, RichText, ScrollArea, Sense, Stroke, Vec2};

#[derive(Default)]
pub struct CombatTabState {
    pub paste_log_input: String,
    pub export_status: String,
}

fn damage_bar_row(ui: &mut egui::Ui, label: &str, pct: f32, col: Color32) {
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
                RichText::new(format!("{:.1}%", pct * 100.0))
                    .color(theme::BONE_WHITE)
                    .small(),
            );
        });
    });
    ui.add(ProgressBar::new(pct).desired_height(5.0).fill(col));
    ui.add_space(2.0);
}

fn draw_dps_sparkline(ui: &mut egui::Ui, in_series: &[f32], out_series: &[f32]) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 72.0), Sense::hover());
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
        .fold(10.0f32, |acc, &v| acc.max(v));

    let plot = |series: &[f32], color: Color32| {
        if series.len() < 2 {
            return;
        }
        let step_x = (rect.width() - 8.0) / (series.len() - 1) as f32;
        let pts: Vec<Pos2> = series
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = rect.min.x + 4.0 + i as f32 * step_x;
                let norm = (v / max_val).clamp(0.0, 1.0);
                let y = rect.max.y - 4.0 - norm * (rect.height() - 10.0);
                Pos2::new(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(pts, Stroke::new(1.8_f32, color)));
    };

    plot(in_series, theme::CARTEL_ALERT);
    plot(out_series, theme::STATUS_ONLINE);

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
    let m = combat.metrics();

    // Top telemetry bar: engagement badge, monitor toggle, rolling/peak DPS, totals, rep/cap
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let (eng_txt, eng_fg, eng_bg) = if m.is_engaged {
                ("STATUS: HOSTILE ENGAGEMENT", theme::CARTEL_ALERT, Color32::from_rgb(0x2E, 0x10, 0x10))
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
                }
                if ui.add(theme::slate_button("Export CSV")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("CSV", &["csv"])
                        .set_file_name("aura_combat_session.csv")
                        .save_file()
                    {
                        let csv = combat.export_session_csv();
                        if std::fs::write(&path, csv).is_ok() {
                            state.export_status = format!("Saved {}", path.display());
                        }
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
        draw_dps_sparkline(ui, &m.dps_series_in, &m.dps_series_out);
        if !state.export_status.is_empty() {
            ui.label(RichText::new(&state.export_status).color(theme::HUD_CYAN).small());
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
                ScrollArea::vertical()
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
                ScrollArea::vertical()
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

    // Bottom full-width card: 7-column color-coded LIVE COMBAT & GAMELOG EVENT STREAM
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
            ScrollArea::vertical()
                .id_salt("combat_stream_grid")
                .max_height(stream_h)
                .show(ui, |ui| {
                    if combat.structured_feed.is_empty() {
                        ui.label(
                            RichText::new("Waiting for EVE Gamelog events. Click WATCHING GAMELOGS or SIMULATE to test.")
                                .color(theme::BONE_MUTED)
                                .italics()
                                .small(),
                        );
                    } else {
                        egui::Grid::new("combat_feed_7col")
                            .striped(true)
                            .min_col_width(56.0)
                            .show(ui, |ui| {
                                ui.label(RichText::new("Time").strong().small());
                                ui.label(RichText::new("Dir").strong().small());
                                ui.label(RichText::new("Amount").strong().small());
                                ui.label(RichText::new("Source / Target").strong().small());
                                ui.label(RichText::new("Weapon / Info").strong().small());
                                ui.label(RichText::new("Type").strong().small());
                                ui.label(RichText::new("Quality").strong().small());
                                ui.end_row();
                                for r in combat.structured_feed.iter().take(120) {
                                    let row_col = if r.is_ewar {
                                        theme::HUD_AMBER
                                    } else if r.is_repair {
                                        theme::HUD_CYAN
                                    } else if r.is_incoming {
                                        theme::CARTEL_ALERT
                                    } else {
                                        theme::STATUS_ONLINE
                                    };
                                    ui.label(RichText::new(&r.time_str).monospace().color(theme::BONE_MUTED).small());
                                    ui.label(RichText::new(&r.direction).monospace().color(row_col).strong().small());
                                    ui.label(RichText::new(&r.amount).monospace().color(row_col).small());
                                    ui.label(RichText::new(&r.source).small());
                                    ui.label(RichText::new(&r.weapon).small());
                                    ui.label(RichText::new(&r.kind).color(theme::BONE_IVORY).small());
                                    ui.label(RichText::new(&r.quality).color(theme::BONE_MUTED).small());
                                    ui.end_row();
                                }
                            });
                    }
                });
        });
    });
}
