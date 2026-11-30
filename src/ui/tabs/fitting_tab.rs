// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Tab 8: Fitting Lab & Dogma Engine (v1.0-beta 3-column visual slot rack layout,
// zero AI buttons)

use crate::core::eve_data::eve_data;
use crate::subsystems::fitting::{
    calculate_fit_stats, export_eft, parse_eft, FitStats, FittedModule, ShipFit,
};
use crate::ui::theme;
use egui::{Color32, ProgressBar, RichText, ScrollArea, Stroke};

pub struct FittingTabState {
    pub eft_input: String,
    pub fit: ShipFit,
    pub stats: FitStats,
    pub ship_search: String,
    pub module_search: String,
    pub slot_filter: String,
    pub selected_module: Option<String>,
    pub drone_input: String,
}

impl Default for FittingTabState {
    fn default() -> Self {
        let sample = "[Cynabal, Angel Recon]\n\nDamage Control II\nGyrostabilizer II\nNanofiber Internal Structure II\n\n50MN Y-T8 Compact Microwarpdrive\nWarp Disruptor II\nLarge Shield Extender II\n\n425mm AutoCannon II\n425mm AutoCannon II\n425mm AutoCannon II\n425mm AutoCannon II\n\nWarrior II x5";
        let fit = parse_eft(sample);
        let stats = calculate_fit_stats(&fit);
        Self {
            eft_input: sample.to_string(),
            ship_search: fit.hull.clone(),
            fit,
            stats,
            module_search: String::new(),
            slot_filter: "All slots".to_string(),
            selected_module: None,
            drone_input: "Warrior II x5".to_string(),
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
        self.ship_search = self.fit.hull.clone();
        self.stats = calculate_fit_stats(&self.fit);
    }

    pub fn sync_from_fit(&mut self) {
        self.eft_input = export_eft(&self.fit);
        self.stats = calculate_fit_stats(&self.fit);
    }

    pub fn fit_module_by_name(&mut self, mod_name: &str) {
        let slot_kind = eve_data()
            .lookup_module(mod_name)
            .map(|(_, m)| match m.slot.to_lowercase().as_str() {
                "high" => "High",
                "med" | "medium" | "mid" => "Med",
                "low" => "Low",
                "rig" => "Rig",
                _ => "Low",
            })
            .unwrap_or("Low");
        let fm = FittedModule {
            name: mod_name.to_string(),
            charge: None,
            online: true,
            slot_kind: slot_kind.to_string(),
        };
        match slot_kind {
            "High" => self.fit.high_slots.push(fm),
            "Med" => self.fit.med_slots.push(fm),
            "Low" => self.fit.low_slots.push(fm),
            _ => self.fit.rig_slots.push(fm),
        }
        self.sync_from_fit();
    }
}

fn slot_rack_row(
    ui: &mut egui::Ui,
    label: &str,
    accent: Color32,
    slots: &mut Vec<FittedModule>,
    max_slots: usize,
) -> bool {
    let mut changed = false;
    let count = max_slots.max(slots.len()).clamp(3, 8);
    let mut remove_idx: Option<usize> = None;

    ui.horizontal(|ui| {
        // Left rack badge (HIGH / MED / LOW / RIG)
        egui::Frame::NONE
            .fill(theme::BURNT_IRON_DARK)
            .stroke(Stroke::new(1.0_f32, accent))
            .inner_margin(egui::Margin::symmetric(6, 12))
            .corner_radius(egui::CornerRadius::same(4))
            .show(ui, |ui| {
                ui.set_min_width(38.0);
                ui.label(RichText::new(label).color(accent).strong().small());
            });

        for i in 0..count {
            let mod_opt = slots.get(i);
            let display = mod_opt
                .map(|m| {
                    let short: String = m.name.chars().take(12).collect();
                    short
                })
                .unwrap_or_default();
            let fill = if mod_opt.is_some() {
                theme::VOID_ELEVATED
            } else {
                theme::VOID_PANEL
            };
            let btn = egui::Button::new(RichText::new(display).color(theme::BONE_WHITE).small())
                .fill(fill)
                .stroke(Stroke::new(1.0_f32, if mod_opt.is_some() { accent } else { theme::GRAPHITE_LIGHT }))
                .min_size(egui::vec2(62.0, 40.0));
            let resp = ui.add(btn);
            if let Some(m) = mod_opt {
                let r = resp.on_hover_text(format!("{} (click to unfit)", m.name));
                if r.clicked() {
                    remove_idx = Some(i);
                }
            }
        }
    });

    if let Some(idx) = remove_idx {
        slots.remove(idx);
        changed = true;
    }
    changed
}

pub fn show(ui: &mut egui::Ui, state: &mut FittingTabState) {
    // Top Header: FITTING <Hull> | Fit Name
    ui.horizontal(|ui| {
        theme::tab_kicker(ui, "FITTING");
        ui.label(RichText::new(&state.fit.hull).color(theme::BONE_WHITE).size(14.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::TextEdit::singleline(&mut state.fit.fit_name).desired_width(180.0).hint_text("Custom Fit"));
        });
    });

    let avail_w = ui.available_width();
    let left_w = (avail_w * 0.24).clamp(210.0, 280.0);
    let right_w = (avail_w * 0.28).clamp(240.0, 320.0);

    // Left Sidebar: SHIP + MARKET / MODULES browser
    egui::SidePanel::left("fit_left_browser")
        .resizable(false)
        .exact_width(left_w)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 0, right: 8, top: 0, bottom: 0 }))
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ui.label(RichText::new("SHIP").color(theme::BONE_MUTED).small().strong());
                let r_ship = ui.add(
                    egui::TextEdit::singleline(&mut state.ship_search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Hull name (e.g. Cynabal)"),
                );
                if r_ship.changed() && eve_data().lookup_ship_profile(&state.ship_search).is_some() {
                    state.fit.hull = state.ship_search.trim().to_string();
                    state.sync_from_fit();
                }

                if let Some((_, info)) = eve_data().lookup_ship(&state.fit.hull) {
                    ui.label(
                        RichText::new(format!("{} · {}", info.ship_class, info.role))
                            .color(theme::BONE_MUTED)
                            .small(),
                    );
                }
                ui.label(
                    RichText::new(format!(
                        "Turrets {}/{} · Launchers {}/{}",
                        state.stats.turrets_used,
                        state.stats.turrets_max,
                        state.stats.launchers_used,
                        state.stats.launchers_max
                    ))
                    .color(theme::BONE_MUTED)
                    .small(),
                );

                ui.add_space(6.0);
                ui.label(RichText::new("MARKET / MODULES").color(theme::BONE_MUTED).small().strong());
                ui.add(
                    egui::TextEdit::singleline(&mut state.module_search)
                        .desired_width(f32::INFINITY)
                        .hint_text("Search modules..."),
                );
                egui::ComboBox::from_id_salt("fit_slot_filter")
                    .selected_text(&state.slot_filter)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for f in ["All slots", "High", "Med", "Low", "Rig"] {
                            ui.selectable_value(&mut state.slot_filter, f.to_string(), f);
                        }
                    });

                let list_h = (ui.available_height() - 36.0).max(120.0);
                let q = state.module_search.trim().to_lowercase();
                let mut mods: Vec<&String> = eve_data()
                    .modules
                    .canonical_modules
                    .iter()
                    .filter(|(name, m)| {
                        let slot_ok = state.slot_filter == "All slots"
                            || m.slot.eq_ignore_ascii_case(&state.slot_filter);
                        let q_ok = q.is_empty() || name.to_lowercase().contains(&q);
                        slot_ok && q_ok
                    })
                    .map(|(n, _)| n)
                    .collect();
                mods.sort();
                mods.truncate(80);

                let mut double_clicked_mod: Option<String> = None;
                theme::well_frame().show(ui, |ui| {
                    ui.set_min_size(egui::vec2(ui.available_width(), list_h));
                    ScrollArea::vertical().id_salt("fit_mod_list").max_height(list_h).show(ui, |ui| {
                        for m_name in mods {
                            let sel = state.selected_module.as_deref() == Some(m_name.as_str());
                            let resp = ui.selectable_label(sel, RichText::new(m_name).small());
                            if resp.clicked() {
                                state.selected_module = Some(m_name.clone());
                            }
                            if resp.double_clicked() {
                                double_clicked_mod = Some(m_name.clone());
                            }
                        }
                    });
                });

                if let Some(m) = double_clicked_mod {
                    state.fit_module_by_name(&m);
                }

                if ui
                    .add_sized(
                        egui::vec2(ui.available_width(), 26.0),
                        theme::slate_button("Fit to next empty slot"),
                    )
                    .clicked()
                {
                    if let Some(m) = state.selected_module.clone() {
                        state.fit_module_by_name(&m);
                    }
                }
            });
        });

    // Right Sidebar: FITTING Resources, CAPACITOR, NAVIGATION, EFT Import/Export (no AI button)
    egui::SidePanel::right("fit_right_telemetry")
        .resizable(false)
        .exact_width(right_w)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin { left: 8, right: 0, top: 0, bottom: 0 }))
        .show_inside(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                ScrollArea::vertical().id_salt("fit_right_scroll").show(ui, |ui| {
                    let s = &state.stats;
                    ui.label(RichText::new("FITTING").color(theme::BONE_MUTED).small().strong());
                    let cpu_p = (s.cpu_used / s.cpu_max.max(1.0)) as f32;
                    let pg_p = (s.pg_used / s.pg_max.max(1.0)) as f32;
                    let cal_p = (s.cal_used / s.cal_max.max(1.0)) as f32;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("CPU").small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.0} / {:.0} tf", s.cpu_used, s.cpu_max)).small());
                        });
                    });
                    ui.add(ProgressBar::new(cpu_p.min(1.0)).desired_height(5.0));

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Powergrid").small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.0} / {:.0} MW", s.pg_used, s.pg_max)).small());
                        });
                    });
                    ui.add(ProgressBar::new(pg_p.min(1.0)).desired_height(5.0));

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Calibration").small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(format!("{:.0} / {:.0}", s.cal_used, s.cal_max)).small());
                        });
                    });
                    ui.add(ProgressBar::new(cal_p.min(1.0)).desired_height(5.0));

                    ui.add_space(8.0);
                    ui.label(RichText::new("CAPACITOR SIMULATION").color(theme::BONE_MUTED).small().strong());
                    let cap_txt = if s.cap_stable {
                        format!("CAP STABLE ({:.1}%)", s.cap_stable_pct)
                    } else {
                        format!("DEPLETES IN {:.0}s", s.cap_lasts_seconds.unwrap_or(0.0))
                    };
                    let cap_col = if s.cap_stable { theme::STATUS_ONLINE } else { theme::CARTEL_ALERT };
                    theme::status_pill(
                        ui,
                        &cap_txt,
                        cap_col,
                        if s.cap_stable { theme::STATUS_ONLINE_BG } else { theme::CARTEL_CRIMSON_DIM },
                        cap_col,
                    );
                    ui.label(
                        RichText::new(format!(
                            "Peak +{:.1} GJ/s · Drain -{:.1} GJ/s",
                            s.cap_peak_gj_s, s.cap_drain_gj_s
                        ))
                        .color(theme::BONE_MUTED)
                        .small(),
                    );

                    ui.add_space(8.0);
                    ui.label(RichText::new("OFFENSE & MOBILITY").color(theme::BONE_MUTED).small().strong());
                    ui.label(
                        RichText::new(format!(
                            "DPS: {:.0} (Wpn {:.0} + Drn {:.0}) · Alpha: {:.0}",
                            s.total_dps, s.weapon_dps, s.drone_dps, s.alpha_volley
                        ))
                        .small(),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Speed: {:.0} m/s · Align: {:.2} s · Sig: {:.0} m",
                            s.max_velocity, s.align_time_s, s.sig_radius
                        ))
                        .small(),
                    );

                    if s.warnings.is_empty() {
                        ui.label(RichText::new("Fit is legal (Dogma verified)").color(theme::STATUS_ONLINE).small());
                    } else {
                        for w in &s.warnings {
                            ui.label(RichText::new(format!("⚠ {}", w)).color(theme::CARTEL_ALERT).small());
                        }
                    }

                    ui.add_space(8.0);
                    ui.label(RichText::new("IMPLANTS / WEATHER").color(theme::BONE_MUTED).small().strong());
                    let implants = ["None", "High-grade Amulet", "High-grade Nirvana", "High-grade Crystal", "High-grade Snake", "High-grade Nomad"];
                    egui::ComboBox::from_id_salt("fit_implants_cb")
                        .selected_text(&state.fit.implant_set)
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for imp in implants {
                                if ui.selectable_label(state.fit.implant_set == imp, imp).clicked() {
                                    state.fit.implant_set = imp.to_string();
                                    state.stats = calculate_fit_stats(&state.fit);
                                }
                            }
                        });
                    let weathers = ["None", "Wolf-Rayet", "Pulsar", "Magnetar", "Black Hole", "Cataclysmic Variable", "Red Giant"];
                    egui::ComboBox::from_id_salt("fit_weather_cb")
                        .selected_text(format!("Weather: {}", state.fit.weather_effect))
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for w in weathers {
                                if ui.selectable_label(state.fit.weather_effect == w, w).clicked() {
                                    state.fit.weather_effect = w.to_string();
                                    state.stats = calculate_fit_stats(&state.fit);
                                }
                            }
                        });

                    ui.add_space(8.0);
                    ui.label(RichText::new("EFT IMPORT / EXPORT").color(theme::BONE_MUTED).small().strong());
                    ui.add(
                        egui::TextEdit::multiline(&mut state.eft_input)
                            .desired_width(f32::INFINITY)
                            .desired_rows(4)
                            .code_editor(),
                    );
                    ui.horizontal(|ui| {
                        let bw = (ui.available_width() - 8.0) * 0.5;
                        if ui.add_sized(egui::vec2(bw, 26.0), theme::crimson_button("Import")).clicked() {
                            let txt = state.eft_input.clone();
                            state.load_eft(&txt);
                        }
                        if ui.add_sized(egui::vec2(bw, 26.0), theme::slate_button("Export")).clicked() {
                            let exp = export_eft(&state.fit);
                            state.eft_input = exp.clone();
                            ui.ctx().copy_text(exp);
                        }
                    });
                });
            });
        });

    // Center Panel: Visual Slot Rack (HIGH/MED/LOW/RIG) + STRUCTURE bars + 4x3 Resist Matrix
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show_inside(ui, |ui| {
            let prof = eve_data().lookup_ship_profile(&state.fit.hull).map(|(_, p)| p);
            let (mh, mm, ml, mr) = prof
                .map(|p| (p.high_slots, p.med_slots, p.low_slots, p.rig_slots))
                .unwrap_or((5, 5, 5, 3));

            // Visual Slot Rack well
            theme::well_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut changed = false;
                changed |= slot_rack_row(ui, "HIGH", theme::CARTEL_VERMILION, &mut state.fit.high_slots, mh);
                changed |= slot_rack_row(ui, "MED", theme::HUD_CYAN, &mut state.fit.med_slots, mm);
                changed |= slot_rack_row(ui, "LOW", theme::HUD_AMBER, &mut state.fit.low_slots, ml);
                changed |= slot_rack_row(ui, "RIG", theme::STATUS_ONLINE, &mut state.fit.rig_slots, mr);
                if changed {
                    state.sync_from_fit();
                }
            });

            // STRUCTURE & Resist Matrix card (matching v1.0-beta screenshot!)
            let s = &state.stats;
            theme::card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("STRUCTURE").color(theme::BONE_MUTED).small().strong());
                let max_hp = s.shield_hp.max(s.armor_hp).max(s.hull_hp).max(1.0);
                for (lbl, hp, col) in [
                    ("Shield", s.shield_hp, theme::SHIELD_BLUE),
                    ("Armor", s.armor_hp, theme::ARMOR_ORANGE),
                    ("Hull", s.hull_hp, theme::HULL_GRAY),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{:<7}", lbl)).small());
                        ui.add(
                            ProgressBar::new((hp / max_hp) as f32)
                                .desired_width((ui.available_width() - 68.0).max(80.0))
                                .desired_height(8.0)
                                .fill(col),
                        );
                        ui.label(RichText::new(format!("{:.0}", hp)).small());
                    });
                }

                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("Omni EHP: {:.0}", s.total_ehp))
                        .color(theme::BONE_WHITE)
                        .strong(),
                );

                // 4x3 EM / THM / KIN / EXP Resistance Matrix
                egui::Grid::new("fit_resist_matrix")
                    .striped(true)
                    .min_col_width(64.0)
                    .show(ui, |ui| {
                        ui.label("");
                        ui.label(RichText::new("EM").color(theme::HUD_CYAN).strong().small());
                        ui.label(RichText::new("THM").color(theme::CARTEL_ALERT).strong().small());
                        ui.label(RichText::new("KIN").color(theme::HULL_GRAY).strong().small());
                        ui.label(RichText::new("EXP").color(theme::HUD_AMBER).strong().small());
                        ui.end_row();

                        for (name, col, r) in [
                            ("SHIELD", theme::SHIELD_BLUE, &s.shield_resists),
                            ("ARMOR", theme::ARMOR_ORANGE, &s.armor_resists),
                            ("HULL", theme::HULL_GRAY, &s.hull_resists),
                        ] {
                            ui.label(RichText::new(name).color(col).strong().small());
                            ui.label(RichText::new(format!("{:.0}%", r.em * 100.0)).small());
                            ui.label(RichText::new(format!("{:.0}%", r.thermal * 100.0)).small());
                            ui.label(RichText::new(format!("{:.0}%", r.kinetic * 100.0)).small());
                            ui.label(RichText::new(format!("{:.0}%", r.explosive * 100.0)).small());
                            ui.end_row();
                        }
                    });
            });

            // Bottom Drone Bay quick bar
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.drone_input)
                        .desired_width((ui.available_width() - 90.0).max(140.0))
                        .hint_text("Drone bay (e.g. Warrior II x5)"),
                );
                if ui.add(theme::slate_button("Set Drones")).clicked() {
                    let line = state.drone_input.trim();
                    state.fit.drones.clear();
                    if let Some((name, qty)) = line.rsplit_once(" x") {
                        if let Ok(q) = qty.trim().parse::<usize>() {
                            state.fit.drones.push(crate::subsystems::fitting::DroneStack {
                                name: name.trim().to_string(),
                                qty: q,
                            });
                        }
                    }
                    state.sync_from_fit();
                }
            });
        });
}
