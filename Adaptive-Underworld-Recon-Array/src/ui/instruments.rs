// SPDX-License-Identifier: AGPL-3.0-or-later
//! Vector navigation and shared tactical displays.
use super::theme::*;
use egui::{Color32, FontId, Rect, Stroke, Ui, pos2, vec2};

enum Scene {
    Horizon,
    Rift,
}
pub fn sky(ui: &Ui, rect: Rect, dim: bool) {
    backdrop(
        ui,
        rect,
        Scene::Horizon,
        if dim {
            Color32::from_rgb(54, 74, 108)
        } else {
            Color32::WHITE
        },
    );
}
pub fn rift(ui: &Ui, rect: Rect) {
    backdrop(ui, rect, Scene::Rift, Color32::from_rgb(146, 146, 169));
}
fn backdrop(ui: &Ui, rect: Rect, scene: Scene, tint: Color32) {
    if !rect.is_positive() {
        return;
    }
    let (name, pixels) = match scene {
        Scene::Horizon => (
            "Curse",
            include_bytes!(concat!(env!("OUT_DIR"), "/curse.rgb")),
        ),
        Scene::Rift => (
            "Anokis",
            include_bytes!(concat!(env!("OUT_DIR"), "/rift.rgb")),
        ),
    };
    let id = egui::Id::new(("local_sky", name));
    let texture = ui
        .ctx()
        .data(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let t = ui.ctx().load_texture(
                name,
                egui::ColorImage::from_rgb([1024, 512], pixels),
                Default::default(),
            );
            ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
            t
        });
    let aspect = rect.aspect_ratio() / 2.;
    let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(aspect.min(1.), (1. / aspect).min(1.)));
    ui.painter_at(rect).image(texture.id(), rect, uv, tint);
}

fn emblem(p: &egui::Painter, c: egui::Pos2, index: usize, color: Color32) {
    let ink = Stroke::new(1.45_f32, color);
    let path = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            pts.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
            ink,
        ));
    };
    let ring = |r| {
        p.circle_stroke(c, r, ink);
    };
    match index {
        0 => {
            ring(7.);
            ring(3.5);
            path(&[(0., 0.), (6., -6.)]);
        }
        1 => path(&[
            (-8., 0.),
            (-4., 0.),
            (-2., -7.),
            (1., 7.),
            (4., -2.),
            (5., 0.),
            (8., 0.),
        ]),
        2 => {
            for k in [-1., 1.] {
                path(&[(k * 3., -7.), (k * 7., -7.), (k * 7., -3.)]);
                path(&[(k * 3., 7.), (k * 7., 7.), (k * 7., 3.)]);
            }
            path(&[(-8., 0.), (8., 0.)]);
        }
        3 => {
            for (x, y) in [(0., -6.), (-5., 1.), (5., 1.)] {
                path(&[(x - 3., y + 5.), (x, y), (x + 3., y + 5.)]);
            }
        }
        4 => {
            path(&[(-6., 5.), (-2., -5.), (6., 1.)]);
            for v in [vec2(-6., 5.), vec2(-2., -5.), vec2(6., 1.)] {
                p.circle_filled(c + v, 2.4, color);
            }
        }
        5 => {
            for k in [0., 2.094, 4.189] {
                p.add(egui::Shape::line(
                    (0..18)
                        .map(|i| {
                            let t = i as f32 / 17.;
                            c + egui::Vec2::angled(k + t * 2.6) * (2. + 6. * t)
                        })
                        .collect(),
                    ink,
                ));
            }
        }
        6 => {
            for y in [-5., 0., 5.] {
                let x = if y == 0. { -3. } else { 3. };
                path(&[(-7., y), (7., y)]);
                p.circle_filled(c + vec2(x, y), 2., color);
            }
        }
        7 => {
            path(&[
                (0., -8.),
                (7., -4.),
                (7., 4.),
                (0., 8.),
                (-7., 4.),
                (-7., -4.),
                (0., -8.),
            ]);
            ring(3.);
        }
        8 => path(&[
            (-7., -6.),
            (7., -6.),
            (7., 4.),
            (0., 4.),
            (-5., 8.),
            (-5., 4.),
            (-7., 4.),
            (-7., -6.),
        ]),
        // Cargo, refining, survey, killmail, planetary industry and price index.
        10..=15 => utility_emblem(p, c, index, ink),
        _ => {
            for (x, h) in [(-6., 2.), (-3., 5.), (0., 8.), (3., 4.), (6., 2.)] {
                path(&[(x, -h), (x, h)]);
            }
        }
    }
}

fn utility_emblem(p: &egui::Painter, c: egui::Pos2, index: usize, ink: Stroke) {
    let path = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            pts.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
            ink,
        ));
    };
    let ring = |r| {
        p.circle_stroke(c, r, ink);
    };
    match index {
        10 => {
            path(&[
                (0., -7.),
                (7., -4.),
                (7., 4.),
                (0., 7.),
                (-7., 4.),
                (-7., -4.),
                (0., -7.),
            ]);
            path(&[(-7., -4.), (0., 0.), (7., -4.)]);
            path(&[(0., 0.), (0., 7.)]);
        }
        11 => {
            path(&[
                (-7., -6.),
                (7., -6.),
                (2., 1.),
                (2., 6.),
                (-2., 6.),
                (-2., 1.),
                (-7., -6.),
            ]);
            path(&[(-4., -2.), (4., -2.)]);
        }
        12 => {
            ring(5.);
            for d in [vec2(1., 0.), vec2(0., 1.), vec2(-1., 0.), vec2(0., -1.)] {
                p.line_segment([c + d * 3., c + d * 8.], ink);
            }
        }
        13 => {
            path(&[
                (-5., -7.),
                (2., -7.),
                (6., -3.),
                (6., 7.),
                (-5., 7.),
                (-5., -7.),
            ]);
            path(&[(-2., -1.), (3., -1.)]);
            path(&[(-2., 3.), (3., 3.)]);
        }
        14 => {
            ring(6.);
            path(&[(-6., 0.), (6., 0.)]);
            path(&[
                (0., -6.),
                (2., -2.),
                (2., 2.),
                (0., 6.),
                (-2., 2.),
                (-2., -2.),
                (0., -6.),
            ]);
        }
        _ => {
            path(&[(-7., -6.), (-7., 6.), (7., 6.)]);
            path(&[(-5., 2.), (-1., -2.), (2., 0.), (7., -6.)]);
        }
    }
}

pub fn tabs<T: Copy + PartialEq>(ui: &mut Ui, items: [(T, &str); 10], current: &mut T) {
    let short = [
        "Radar", "Combat", "D-Scan", "Fleets", "Map", "Anokis", "Tools", "Fitting", "XMPP", "VOIP",
    ];
    tab_row(ui, items, current, short, false);
}
pub(crate) fn tab_row<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    items: [(T, &str); N],
    current: &mut T,
    short: [&str; N],
    secondary: bool,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        let available = ui.available_width() - 2. * (N - 1) as f32;
        let compact = available < if secondary { 1100. } else { 1000. };
        let icons_only = available < if secondary { 360. } else { 480. };
        let icons = available > if secondary { 550. } else { 770. } || icons_only;
        let font = FontId::proportional(if secondary || available < 670. {
            12.
        } else {
            14.
        });
        let labels = std::array::from_fn::<_, N, _>(|i| {
            ui.painter().layout_no_wrap(
                if icons_only {
                    ""
                } else if compact {
                    short[i]
                } else {
                    items[i].1
                }
                .to_owned(),
                font.clone(),
                Color32::WHITE,
            )
        });
        let padding = (available - labels.iter().map(|g| g.size().x).sum::<f32>()) / N as f32;
        for (i, (tab, title)) in items.into_iter().enumerate() {
            let label = &labels[i];
            let icon = if secondary { 10 + i } else { i };
            let selected = *current == tab;
            let (r, response) = ui.allocate_exact_size(
                vec2(label.size().x + padding, if secondary { 28. } else { 34. }),
                egui::Sense::click(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, title)
            });
            let focus = response.hovered() || response.has_focus();
            let (fill, border, text) = if secondary && selected {
                (BURNT_IRON_LIGHT, COPPER, BONE_WHITE)
            } else if selected {
                (CARTEL_CRIMSON, CARTEL_VERMILION, BONE_WHITE)
            } else if focus {
                (VOID_ELEVATED, HUD_AMBER, BONE_WHITE)
            } else {
                (VOID_GRAY, GRAPHITE, BONE_IVORY)
            };
            let p = ui.painter();
            p.add(egui::Shape::convex_polygon(
                vec![
                    r.left_bottom(),
                    r.left_top(),
                    r.right_top() - vec2(8., 0.),
                    r.right_top() + vec2(0., 8.),
                    r.right_bottom(),
                ],
                fill,
                Stroke::new(1_f32, border),
            ));
            if selected {
                p.line_segment(
                    [r.min + vec2(1., 1.), r.right_top() + vec2(-8., 1.)],
                    Stroke::new(2_f32, COPPER),
                );
            }
            let mut origin = r.center() - label.size() / 2.;
            if icons_only {
                emblem(p, r.center(), icon, text);
            } else if icons && padding >= 30. {
                emblem(
                    p,
                    pos2(origin.x - 5., r.center().y),
                    icon,
                    if selected || focus { text } else { COPPER },
                );
                origin.x += 11.;
            }
            p.galley_with_override_text_color(origin, label.clone(), text);
            if response.on_hover_text(title).clicked() {
                *current = tab;
            }
        }
    });
}

/// A segmented resource scale with the exact value still provided in the label.
pub fn meter(ui: &mut Ui, frac: f32, over: bool) {
    let frac = if frac.is_finite() {
        frac.clamp(0., 1.)
    } else {
        0.
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.), egui::Sense::hover());
    let p = ui.painter();
    let color = if over {
        CARTEL_ALERT
    } else if frac >= 0.9 {
        HUD_AMBER
    } else {
        HUD_CYAN
    };
    p.rect_filled(rect, 0., INPUT_WELL);
    let end = rect.left() + frac * rect.width();
    p.rect_filled(
        Rect::from_min_max(rect.min, pos2(end, rect.bottom())),
        0.,
        color,
    );
    for tick in 1..20 {
        p.vline(
            rect.left() + rect.width() * tick as f32 / 20.,
            rect.y_range(),
            Stroke::new(if tick % 5 == 0 { 3_f32 } else { 1_f32 }, BURNT_IRON_DARK),
        );
    }
}

/// Fine edge marks on the instrument housing, outside the text rows.
pub fn rail(ui: &Ui, y: f32, direction: f32) {
    let p = ui.painter();
    for side in [-1., 1.] {
        let pt = |x: f32, h: f32| pos2(ui.max_rect().center().x + x * side, y + h * direction);
        let width = (ui.available_width() * 0.12).min(144.);
        p.add(egui::Shape::line(
            vec![pt(3., 3.), pt(width, 3.), pt(width + 5., 0.)],
            Stroke::new(1_f32, CARTEL_VERMILION),
        ));
        for i in 0..5 {
            let x = width + 11. + i as f32 * 6.;
            p.line_segment(
                [pt(x, 3.), pt(x + 3., 0.)],
                Stroke::new(2_f32, if i < 2 { COPPER } else { CARTEL_CRIMSON }),
            );
        }
    }
}

pub fn standby(ui: &Ui, height: f32, index: usize) {
    let rect = Rect::from_min_size(
        ui.available_rect_before_wrap().min,
        vec2(ui.available_width(), height),
    );
    if height < 100. || rect.width() < 260. {
        return;
    }
    // Keep the combat trace clear of the circular rift. Dim voice behind chat hints.
    let voice = index == 9;
    if index != 1 {
        backdrop(
            ui,
            rect,
            Scene::Horizon,
            if voice {
                Color32::from_rgb(46, 58, 80)
            } else {
                Color32::from_rgb(83, 97, 131)
            },
        );
    }
    let accent = if voice {
        COPPER.gamma_multiply(0.62)
    } else {
        COPPER
    };
    let p = ui.painter_at(rect);
    let radius = ((height - 50.) * 0.39).min(rect.width() * 0.18).min(110.);
    let c = rect.center() + vec2(0., 16.);
    let line = Stroke::new(
        1_f32,
        if voice {
            Color32::from_rgb(73, 54, 47)
        } else {
            Color32::from_rgb(129, 87, 65)
        },
    );
    for f in [0.38, 0.88, 1.] {
        p.circle_stroke(c, f * radius, line);
    }
    for n in 0..72 {
        let d = egui::Vec2::angled(n as f32 * std::f32::consts::TAU / 72.);
        let major = n % 6 == 0;
        p.line_segment(
            [
                c + d * (radius + 2.),
                c + d * (radius + if major { 8. } else { 4. }),
            ],
            if major {
                Stroke::new(1_f32, accent)
            } else {
                line
            },
        );
    }
    for sign in [-1., 1.] {
        p.line_segment(
            [
                c + vec2(sign * (radius + 12.), 0.),
                c + vec2(sign * rect.width() * 0.44, 0.),
            ],
            line,
        );
    }
    p.circle_filled(c, 13., VOID_OBSIDIAN);
    emblem(&p, c, index, accent);
}
