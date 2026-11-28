// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 8: Fitting Lab & Dogma Mathematical Engine (Zero AI)

use crate::subsystems::fitting::{calculate_fit_stats, export_eft, parse_eft, FitStats, ShipFit};
use crate::ui::theme;
use egui::{ProgressBar, RichText, ScrollArea};

pub struct FittingTabState {
    pub eft_input: String,
    pub fit: ShipFit,
    pub stats: FitStats,
}

impl Default for FittingTabState {
    fn default() -> Self {
        let sample = "[Dramiel, Angel Recon]\n\nDamage Control II\nGyrostabilizer II\nNanofiber Internal Structure II\n\n5MN Y-T8 Compact Microwarpdrive\nWarp Disruptor II\nMedium Shield Extender II\n\n200mm AutoCannon II\n200mm AutoCannon II\n\nHobgoblin II x3";
        let fit = parse_eft(sample);
        let stats = calculate_fit_stats(&fit);
        Self {
            eft_input: sample.to_string(),
            fit,
            stats,
        }
    }
}

impl FittingTabState {
    pub fn load_eft(&mut self, eft: &str) {
        self.eft_input = eft.to_string();
        let impl_set = self.fit.implant_set.clone();
        let booster = self.fit.booster.clone();
        let weather = self.fit.weather_effect.clone();
        let wclass = self.fit.weather_class.clone();
        self.fit = parse_eft(eft);
        self.fit.implant_set = impl_set;
        self.fit.booster = booster;
        self.fit.weather_effect = weather;
        self.fit.weather_class = wclass;
        self.stats = calculate_fit_stats(&self.fit);
    }

    pub fn recalculate(&mut self) {
        self.stats = calculate_fit_stats(&self.fit);
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut FittingTabState) {
    ui.horizontal_wrapped(|ui| {
        theme::section_heading(ui, "FITTING LAB & DOGMA ENGINE");
        ui.separator();
        if ui.button("Recalculate").clicked() {
            let txt = state.eft_input.clone();
            state.load_eft(&txt);
        }
        if ui.button("Copy EFT").clicked() {
            let exported = export_eft(&state.fit);
            ui.ctx().copy_text(exported);
        }

        ui.separator();
        let implants = [
            "None",
            "High-grade Amulet",
            "High-grade Nirvana",
            "High-grade Crystal",
            "High-grade Asklepian",
            "High-grade Snake",
            "High-grade Nomad",
        ];
        egui::ComboBox::from_id_salt("fit_implants")
            .selected_text(format!("Implants: {}", state.fit.implant_set))
            .show_ui(ui, |ui| {
                for imp in implants {
                    if ui.selectable_label(state.fit.implant_set == imp, imp).clicked() {
                        state.fit.implant_set = imp.to_string();
                        state.recalculate();
                    }
                }
            });

        let boosters = [
            "None",
            "Blue Pill (Improved)",
            "Exile (Improved)",
            "Drop (Improved)",
            "Quafe Zero",
        ];
        egui::ComboBox::from_id_salt("fit_boosters")
            .selected_text(format!("Booster: {}", state.fit.booster))
            .show_ui(ui, |ui| {
                for b in boosters {
                    if ui.selectable_label(state.fit.booster == b, b).clicked() {
                        state.fit.booster = b.to_string();
                        state.recalculate();
                    }
                }
            });

        let weathers = [
            "None",
            "Wolf-Rayet",
            "Pulsar",
            "Magnetar",
            "Black Hole",
            "Cataclysmic Variable",
            "Red Giant",
        ];
        egui::ComboBox::from_id_salt("fit_weather")
            .selected_text(format!("Weather: {}", state.fit.weather_effect))
            .show_ui(ui, |ui| {
                for w in weathers {
                    if ui.selectable_label(state.fit.weather_effect == w, w).clicked() {
                        state.fit.weather_effect = w.to_string();
                        state.recalculate();
                    }
                }
            });
    });

    ui.separator();

    ui.columns(2, |cols| {
        cols[0].label(RichText::new("EFT Fitting Text:").color(theme::HUD_AMBER).strong());
        let resp = cols[0].add(
            egui::TextEdit::multiline(&mut state.eft_input)
                .desired_width(f32::INFINITY)
                .desired_rows(22)
                .code_editor(),
        );
        if resp.changed() {
            let txt = state.eft_input.clone();
            state.load_eft(&txt);
        }

        // Right column: Dogma Telemetry & Slot Summary
        let s = &state.stats;
        ScrollArea::vertical().id_salt("fit_stats_scroll").show(&mut cols[1], |ui| {
            ui.label(
                RichText::new(format!("{} — {}", state.fit.hull, state.fit.fit_name))
                    .size(17.0)
                    .color(theme::HUD_AMBER)
                    .strong(),
            );
            if !s.hull_found {
                ui.label(RichText::new("Note: Hull not in exact_ship_profiles; using baseline class estimates.").color(theme::BONE_MUTED).small());
            }

            for w in &s.warnings {
                ui.label(RichText::new(format!("⚠ {}", w)).color(theme::CARTEL_ALERT).strong());
            }

            ui.add_space(6.0);
            ui.label(RichText::new("FITTING RESOURCES").color(theme::HUD_AMBER).strong());
            let cpu_pct = (s.cpu_used / s.cpu_max.max(1.0)) as f32;
            let pg_pct = (s.pg_used / s.pg_max.max(1.0)) as f32;
            let cal_pct = (s.cal_used / s.cal_max.max(1.0)) as f32;
            ui.add(ProgressBar::new(cpu_pct.min(1.0)).text(format!("CPU: {:.1} / {:.1} tf", s.cpu_used, s.cpu_max)));
            ui.add(ProgressBar::new(pg_pct.min(1.0)).text(format!("PG: {:.1} / {:.1} MW", s.pg_used, s.pg_max)));
            ui.add(ProgressBar::new(cal_pct.min(1.0)).text(format!("Calibration: {:.0} / {:.0}", s.cal_used, s.cal_max)));

            ui.add_space(8.0);
            ui.label(RichText::new("DEFENSE & RESISTANCES (OMNI EHP)").color(theme::HUD_AMBER).strong());
            ui.label(
                RichText::new(format!("Total EHP: {:.0}", s.total_ehp))
                    .size(16.0)
                    .color(theme::STATUS_ONLINE)
                    .strong(),
            );
            egui::Grid::new("fit_def_grid").striped(true).show(ui, |ui| {
                ui.label("Layer"); ui.label("HP"); ui.label("EHP"); ui.label("EM / TH / KI / EX"); ui.end_row();
                ui.label("Shield");
                ui.label(format!("{:.0}", s.shield_hp));
                ui.label(format!("{:.0}", s.shield_ehp));
                ui.label(format!("{:.0}% / {:.0}% / {:.0}% / {:.0}%",
                    s.shield_resists.em * 100.0, s.shield_resists.thermal * 100.0,
                    s.shield_resists.kinetic * 100.0, s.shield_resists.explosive * 100.0));
                ui.end_row();
                ui.label("Armor");
                ui.label(format!("{:.0}", s.armor_hp));
                ui.label(format!("{:.0}", s.armor_ehp));
                ui.label(format!("{:.0}% / {:.0}% / {:.0}% / {:.0}%",
                    s.armor_resists.em * 100.0, s.armor_resists.thermal * 100.0,
                    s.armor_resists.kinetic * 100.0, s.armor_resists.explosive * 100.0));
                ui.end_row();
                ui.label("Hull");
                ui.label(format!("{:.0}", s.hull_hp));
                ui.label(format!("{:.0}", s.hull_ehp));
                ui.label(format!("{:.0}% / {:.0}% / {:.0}% / {:.0}%",
                    s.hull_resists.em * 100.0, s.hull_resists.thermal * 100.0,
                    s.hull_resists.kinetic * 100.0, s.hull_resists.explosive * 100.0));
                ui.end_row();
            });

            ui.add_space(8.0);
            ui.label(RichText::new("OFFENSE, CAPACITOR & MOBILITY").color(theme::HUD_AMBER).strong());
            egui::Grid::new("fit_off_grid").striped(true).show(ui, |ui| {
                ui.label("Total DPS:");
                ui.label(format!("{:.1} (Weapons {:.1} + Drones {:.1})", s.total_dps, s.weapon_dps, s.drone_dps));
                ui.end_row();
                ui.label("Alpha Volley:");
                ui.label(format!("{:.0}", s.alpha_volley));
                ui.end_row();
                ui.label("Active Repair:");
                ui.label(format!("{:.1} HP/s", s.active_rep_hps));
                ui.end_row();
                ui.label("Capacitor:");
                if s.cap_stable {
                    ui.label(RichText::new(format!("STABLE at {:.1}% (+{:.1} / -{:.1} GJ/s)", s.cap_stable_pct, s.cap_peak_gj_s, s.cap_drain_gj_s)).color(theme::STATUS_ONLINE));
                } else {
                    ui.label(RichText::new(format!("Lasts {:.0}s (+{:.1} / -{:.1} GJ/s)", s.cap_lasts_seconds.unwrap_or(0.0), s.cap_peak_gj_s, s.cap_drain_gj_s)).color(theme::CARTEL_ALERT));
                }
                ui.end_row();
                ui.label("Max Velocity:");
                ui.label(format!("{:.0} m/s", s.max_velocity));
                ui.end_row();
                ui.label("Align Time:");
                ui.label(format!("{:.2} s", s.align_time_s));
                ui.end_row();
                ui.label("Signature Radius:");
                ui.label(format!("{:.0} m", s.sig_radius));
                ui.end_row();
            });
        });
    });
}
