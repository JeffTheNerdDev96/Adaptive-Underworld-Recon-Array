// SPDX-License-Identifier: AGPL-3.0-or-later
//! Vector navigation and shared tactical displays.
use super::theme::*;
use egui::{Color32, FontId, Rect, Stroke, Ui, pos2, vec2};

pub fn sky(ui: &Ui, rect: Rect, dim: bool) {
    if !rect.is_positive() {
        return;
    }
    let id = egui::Id::new("curse_horizon");
    let texture = ui
        .ctx()
        .data(|d| d.get_temp::<egui::TextureHandle>(id))
        .unwrap_or_else(|| {
            let pixels = include_bytes!(concat!(env!("OUT_DIR"), "/curse.rgb"));
            let t = ui.ctx().load_texture(
                "Curse",
                egui::ColorImage::from_rgb([1024, 512], pixels),
                Default::default(),
            );
            ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
            t
        });
    let aspect = rect.aspect_ratio() / 2.;
    let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(aspect.min(1.), (1. / aspect).min(1.)));
    ui.painter_at(rect).image(
        texture.id(),
        rect,
        uv,
        if dim {
            Color32::from_rgb(54, 74, 108)
        } else {
            Color32::WHITE
        },
    );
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
        _ => {
            for (x, h) in [(-6., 2.), (-3., 5.), (0., 8.), (3., 4.), (6., 2.)] {
                path(&[(x, -h), (x, h)]);
            }
        }
    }
}

pub fn tabs<T: Copy + PartialEq>(ui: &mut Ui, items: [(T, &str); 10], current: &mut T) {
    let short = [
        "Radar", "Combat", "D-Scan", "Fleets", "Map", "Anokis", "Tools", "Fitting", "XMPP", "VOIP",
    ];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        let available = ui.available_width() - 18.;
        let compact = available < 1000.;
        let icons_only = available < 480.;
        let icons = available > 770. || icons_only;
        let font = FontId::proportional(if available < 670. { 12. } else { 14. });
        let labels = std::array::from_fn::<_, 10, _>(|i| {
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
        let padding = (available - labels.iter().map(|g| g.size().x).sum::<f32>()) / 10.;
        for (i, (tab, title)) in items.into_iter().enumerate() {
            let label = &labels[i];
            let selected = *current == tab;
            let (r, response) =
                ui.allocate_exact_size(vec2(label.size().x + padding, 34.), egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, title)
            });
            let focus = response.hovered() || response.has_focus();
            let (fill, border, text) = if selected {
                (CARTEL_CRIMSON, CARTEL_VERMILION, Color32::WHITE)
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
                    Stroke::new(2_f32, Color32::from_rgb(255, 146, 87)),
                );
            }
            let mut origin = r.center() - label.size() / 2.;
            if icons_only {
                emblem(p, r.center(), i, text);
            } else if icons && padding >= 30. {
                emblem(
                    p,
                    pos2(origin.x - 5., r.center().y),
                    i,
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
