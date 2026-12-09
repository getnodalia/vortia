// SPDX-License-Identifier: GPL-3.0-or-later
//! The Seismic view of the Structures page: the structure shaken in one of its modes or at the
//! combined peak, the response spectrum beneath it with the modes marked on it, and the shared
//! player to run the swing. The column beside holds the ground motion's choices and what came of
//! them, in the same foldable sections as every other module page.

use super::plate_view::{number, scaled};
use super::structures::{
    Fit, draw_supports, heading, nothing_to_draw, number as cell, placeholder, short,
};
use crate::i18n::{tr, trf};
use crate::seismic::{self, Rule};
use crate::structures::{Pt, Structures, extent, mode_curve};
use eframe::egui::{self, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, for_egui, space};
use vortia_struct::spectral::{Direction, G, Ground, Kind, Seismic};
use vortia_struct::{Model, SpaceDirection};

/// The height of the spectrum plot under the drawing.
const PLOT_HEIGHT: f32 = 176.0;
/// How much of the structure's size its largest movement is drawn as.
const SHARE: f64 = 0.12;
/// The frames of one swing.
const FRAMES: usize = 60;

/// The drawing, the spectrum and the player.
pub(super) fn show(ui: &mut egui::Ui, look: &Look, state: &mut Structures, height: f32) {
    let p = &look.palette;
    state.ensure_quake();
    let mut mode = state.quake_mode;
    let mut shake = state.shake.clone();
    match (state.solved(), &state.quake) {
        (Some((model, _)), Some(Ok(found))) => {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(mode.is_none(), tr("Combined"))
                    .clicked()
                {
                    mode = None;
                }
                for (i, m) in found.modes.iter().enumerate() {
                    // A mode that moves no mass in this direction is not worth a chip of its own.
                    if m.mass_ratio < 0.001 && mode != Some(i) {
                        continue;
                    }
                    let text = format!("{} · {} s", m.number, short(m.period));
                    if ui.selectable_label(mode == Some(i), text).clicked() {
                        mode = Some(i);
                    }
                }
            });
            ui.add_space(space::SM);
            let dt = ui.input(|i| i.stable_dt);
            shake.tick(dt, FRAMES);
            let phase = (shake.frame as f64 / FRAMES as f64) * std::f64::consts::TAU;
            let canvas = (height - PLOT_HEIGHT - 150.0).max(160.0);
            drawing(ui, p, model, found, mode, phase.sin(), canvas);
            ui.add_space(space::SM);
            let points: Vec<[f64; 2]> = found
                .modes
                .iter()
                .map(|m| [m.period, m.acceleration])
                .collect();
            spectrum_plot(ui, p, &state.quake_setup, &points, mode, PLOT_HEIGHT);
            ui.add_space(space::SM);
            let degrees = format!("{}°", shake.frame * 360 / FRAMES);
            crate::player::bar(ui, p, &mut shake, FRAMES, &degrees);
        }
        (Some(_), Some(Err(why))) => {
            placeholder(ui, p, crate::engine_es::message(why), height);
        }
        _ => placeholder(ui, p, nothing_to_draw(state), height),
    }
    state.quake_mode = mode;
    state.shake = shake;
}

/// The structure shaken: the rest position faint, the shape swinging over it.
fn drawing(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    found: &Seismic,
    mode: Option<usize>,
    swing: f64,
    height: f32,
) {
    let width = ui.available_width().max(320.0);
    let (response, painter) = ui.allocate_painter(Vec2::new(width, height), egui::Sense::hover());
    painter.rect_filled(response.rect, 12.0, for_egui::color(p.surface_sunken));
    let shape = match mode.and_then(|i| found.modes.get(i)) {
        Some(m) => m.shape.clone(),
        None => seismic::envelope_shape(found),
    };
    let biggest = shape
        .iter()
        .map(|d| d[0].hypot(d[1]))
        .fold(0.0_f64, f64::max);
    let magnification = if biggest > 0.0 {
        extent(model) * SHARE / biggest
    } else {
        0.0
    };
    let mut cloud: Vec<Pt> = model.nodes.iter().map(|n| [n.x, n.y]).collect();
    for i in 0..model.members.len() {
        for sign in [1.0, -1.0] {
            cloud.extend(mode_curve(model, &shape, i, magnification * sign, 24));
        }
    }
    let fit = Fit::new(response.rect, cloud.into_iter());
    let faint = Stroke::new(1.5, for_egui::color(p.text_tertiary).gamma_multiply(0.7));
    let line = Stroke::new(3.5, for_egui::color(p.accent_default));
    for i in 0..model.members.len() {
        let at_rest: Vec<Pos2> = mode_curve(model, &shape, i, 0.0, 2)
            .into_iter()
            .map(|q| fit.to_screen(q))
            .collect();
        painter.add(egui::Shape::line(at_rest, faint));
        let moved: Vec<Pos2> = mode_curve(model, &shape, i, magnification * swing, 24)
            .into_iter()
            .map(|q| fit.to_screen(q))
            .collect();
        painter.add(egui::Shape::line(moved, line));
    }
    for (n, d) in model.nodes.iter().zip(&shape) {
        let at = fit.to_screen([
            n.x + d[0] * magnification * swing,
            n.y + d[1] * magnification * swing,
        ]);
        painter.circle_filled(at, 3.5, for_egui::color(p.accent_default));
    }
    draw_supports(&painter, p, model, &fit);
    let title = match mode.and_then(|i| found.modes.get(i)) {
        Some(m) => format!(
            "{} {} · {} Hz · Sa {} g · {} {} mm",
            tr("Mode"),
            m.number,
            short(m.frequency),
            short(m.acceleration / G),
            tr("peak"),
            short(m.displacement * 1e3)
        ),
        None => format!(
            "{} · {} {} mm",
            tr("Combined peak"),
            tr("largest movement"),
            short(found.largest_displacement.1 * 1e3)
        ),
    };
    painter.text(
        response.rect.left_top() + Vec2::new(14.0, 12.0),
        egui::Align2::LEFT_TOP,
        format!("{title} · {} × {}", tr("enlarged"), short(magnification)),
        eng::caption(),
        for_egui::color(p.text_secondary),
    );
}

/// The response spectrum in units of gravity against the period, with every mode marked on it at
/// its period (s) and spectral acceleration (m/s²) and the one on show ringed.
pub(super) fn spectrum_plot(
    ui: &mut egui::Ui,
    p: &Palette,
    setup: &seismic::Setup,
    modes: &[[f64; 2]],
    mode: Option<usize>,
    height: f32,
) {
    let width = ui.available_width().max(320.0);
    let (response, painter) = ui.allocate_painter(Vec2::new(width, height), egui::Sense::hover());
    painter.rect_filled(response.rect, 12.0, for_egui::color(p.surface_sunken));
    let reach = seismic::plot_reach(modes.iter().map(|m| m[0]));
    let curve: Vec<[f64; 2]> = setup
        .spectrum()
        .curve(reach, 240, setup.direction)
        .into_iter()
        .map(|[t, a]| [t, a / G])
        .collect();
    let top = curve
        .iter()
        .map(|c| c[1])
        .chain(modes.iter().map(|m| m[1] / G))
        .fold(0.0_f64, f64::max)
        .max(1e-6)
        * 1.12;
    let area = egui::Rect::from_min_max(
        response.rect.min + Vec2::new(54.0, 34.0),
        response.rect.max - Vec2::new(16.0, 24.0),
    );
    let x = |t: f64| area.left() + (t / reach) as f32 * area.width();
    let y = |a: f64| area.bottom() - (a / top) as f32 * area.height();
    let grid = Stroke::new(1.0, for_egui::color(p.border_subtle));
    let ink = for_egui::color(p.text_tertiary);
    for value in [0.0, top / 1.12] {
        painter.line_segment(
            [
                Pos2::new(area.left(), y(value)),
                Pos2::new(area.right(), y(value)),
            ],
            grid,
        );
        painter.text(
            Pos2::new(area.left() - 8.0, y(value)),
            egui::Align2::RIGHT_CENTER,
            if value == 0.0 {
                "0".to_owned()
            } else {
                format!("{:.2}", value)
            },
            eng::value_font(),
            ink,
        );
    }
    for (t, label) in [
        (0.0, "0 s".to_owned()),
        (reach, format!("{} s", short(reach))),
    ] {
        painter.text(
            Pos2::new(x(t), area.bottom() + 6.0),
            if t == 0.0 {
                egui::Align2::LEFT_TOP
            } else {
                egui::Align2::RIGHT_TOP
            },
            label,
            eng::value_font(),
            ink,
        );
    }
    let points: Vec<Pos2> = curve.iter().map(|c| Pos2::new(x(c[0]), y(c[1]))).collect();
    painter.add(egui::Shape::line(
        points,
        Stroke::new(2.5, for_egui::color(p.accent_default)),
    ));
    for (i, m) in modes.iter().enumerate() {
        let (at_x, at_y) = (x(m[0]), y(m[1] / G));
        let on = mode == Some(i);
        let colour = if on {
            for_egui::color(p.text_primary)
        } else {
            for_egui::color(p.text_secondary)
        };
        painter.line_segment(
            [Pos2::new(at_x, at_y), Pos2::new(at_x, area.bottom())],
            Stroke::new(if on { 1.5 } else { 1.0 }, colour.gamma_multiply(0.6)),
        );
        painter.circle_filled(Pos2::new(at_x, at_y), if on { 5.0 } else { 3.5 }, colour);
        if on {
            painter.circle_stroke(Pos2::new(at_x, at_y), 9.0, Stroke::new(1.5, colour));
        }
    }
    painter.text(
        response.rect.left_top() + Vec2::new(14.0, 12.0),
        egui::Align2::LEFT_TOP,
        tr("Response spectrum: acceleration (g) against period"),
        eng::caption(),
        for_egui::color(p.text_secondary),
    );
    painter.text(
        response.rect.right_top() + Vec2::new(-14.0, 12.0),
        egui::Align2::RIGHT_TOP,
        tr("The dots are the modes of the structure."),
        eng::caption(),
        ink,
    );
}

/// The column beside the drawing: the ground motion's choices, and what came of them.
pub(super) fn panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    state.ensure_quake();
    let p = &look.palette;
    let before = state.quake_setup.clone();
    super::module_bar::section(ui, look, "st-quake", tr("Ground motion"), |ui| {
        controls(ui, look, &mut state.quake_setup, None);
    });
    ui.add_space(space::SM);
    if state.quake_setup != before {
        state.quake_setup.clamp();
        state.quake = None;
        state.shake.rewind();
        state.shake.playing = true;
        state.ensure_quake();
    }
    let names: Vec<String> = state
        .solved()
        .map(|(model, _)| model.members.iter().map(|m| m.name.clone()).collect())
        .unwrap_or_default();
    let nodes: Vec<String> = state
        .solved()
        .map(|(model, _)| model.nodes.iter().map(|n| n.name.clone()).collect())
        .unwrap_or_default();
    let selected = state.quake_mode;
    match &state.quake {
        Some(Ok(found)) => {
            super::module_bar::section(ui, look, "st-quake-result", tr("Peak response"), |ui| {
                results(ui, look, &Totals::from(found), &nodes);
            });
            ui.add_space(space::SM);
            super::module_bar::section(ui, look, "st-quake-modes", tr("Modes"), |ui| {
                let rows: Vec<ModeRow> = found
                    .modes
                    .iter()
                    .map(|m| ModeRow {
                        number: m.number,
                        period: m.period,
                        acceleration: m.acceleration,
                        mass_ratio: m.mass_ratio,
                        base_shear: m.base_shear,
                    })
                    .collect();
                mode_table(ui, p, &rows, found.mass_captured, selected);
            });
            ui.add_space(space::SM);
            super::module_bar::section(ui, look, "st-quake-members", tr("Peak forces"), |ui| {
                member_table(ui, p, found, &names);
            });
            notes(ui, p, &found.notes);
        }
        Some(Err(why)) => {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::engine_es::message(why))
                        .color(for_egui::color(p.status_danger_fg)),
                )
                .wrap(),
            );
        }
        None => {}
    }
}

/// The ground motion's choices. A space frame is shaken along an axis, a plane one along the
/// horizontal or the vertical.
pub(super) fn controls(
    ui: &mut egui::Ui,
    look: &Look,
    setup: &mut seismic::Setup,
    axis: Option<&mut SpaceDirection>,
) {
    eng::properties(ui, "st-quake", |ui| {
        eng::property(ui, look, tr("Ground type"), |ui| {
            egui::ComboBox::from_id_salt("vortia_quake_ground")
                .width(190.0)
                .truncate()
                .selected_text(tr(seismic::ground_title(setup.ground)))
                .show_ui(ui, |ui| {
                    for g in Ground::ALL {
                        if ui
                            .selectable_label(setup.ground == g, tr(seismic::ground_title(g)))
                            .clicked()
                        {
                            setup.ground = g;
                        }
                    }
                });
        });
        eng::property(ui, look, tr("Spectrum"), |ui| {
            egui::ComboBox::from_id_salt("vortia_quake_kind")
                .width(190.0)
                .truncate()
                .selected_text(tr(seismic::kind_title(setup.kind)))
                .show_ui(ui, |ui| {
                    for k in [Kind::One, Kind::Two] {
                        if ui
                            .selectable_label(setup.kind == k, tr(seismic::kind_title(k)))
                            .clicked()
                        {
                            setup.kind = k;
                        }
                    }
                });
        });
        eng::property(ui, look, tr("Direction"), |ui| {
            if let Some(axis) = axis {
                egui::ComboBox::from_id_salt("vortia_quake_axis")
                    .width(190.0)
                    .selected_text(tr(seismic::axis_title(*axis)))
                    .show_ui(ui, |ui| {
                        for a in seismic::AXES {
                            if ui
                                .selectable_label(*axis == a, tr(seismic::axis_title(a)))
                                .clicked()
                            {
                                *axis = a;
                            }
                        }
                    });
                setup.direction = seismic::axis_direction(*axis);
                return;
            }
            egui::ComboBox::from_id_salt("vortia_quake_direction")
                .selected_text(tr(seismic::direction_title(setup.direction)))
                .show_ui(ui, |ui| {
                    for d in [Direction::Horizontal, Direction::Vertical] {
                        if ui
                            .selectable_label(setup.direction == d, tr(seismic::direction_title(d)))
                            .clicked()
                        {
                            setup.direction = d;
                        }
                    }
                });
        });
        eng::property(ui, look, tr("Ground acceleration"), |ui| {
            number(ui, &mut setup.acceleration, 0.005, " g");
        });
        eng::property(ui, look, tr("Damping"), |ui| {
            scaled(ui, &mut setup.damping, 0.01, 0.1, " %");
        });
        eng::property(ui, look, tr("Behaviour factor q"), |ui| {
            number(ui, &mut setup.behaviour, 0.05, "");
        });
        eng::property(ui, look, tr("Combination"), |ui| {
            egui::ComboBox::from_id_salt("vortia_quake_rule")
                .width(190.0)
                .truncate()
                .selected_text(tr(setup.rule.title()))
                .show_ui(ui, |ui| {
                    for r in Rule::ALL {
                        if ui
                            .selectable_label(setup.rule == r, tr(r.title()))
                            .clicked()
                        {
                            setup.rule = r;
                        }
                    }
                });
        });
    });
}

/// What the engineer should know, in the warning colour, one line each.
pub(super) fn notes(ui: &mut egui::Ui, p: &Palette, notes: &[String]) {
    for note in notes {
        ui.add_space(space::XS);
        ui.add(
            egui::Label::new(
                RichText::new(crate::engine_es::message(note))
                    .font(eng::caption())
                    .color(for_egui::color(p.status_warning_fg)),
            )
            .wrap(),
        );
    }
}

/// What the peak response comes to as a whole, the same for a plane and a space frame.
pub(super) struct Totals {
    /// The combined base shear (N).
    pub base_shear: f64,
    /// The weight of the structure (N).
    pub weight: f64,
    /// The node that moves most, and by how much (m).
    pub largest: (usize, f64),
    /// The share of the mass the modes carry.
    pub captured: f64,
    /// The mass of the structure (kg).
    pub mass: f64,
}

impl From<&Seismic> for Totals {
    fn from(f: &Seismic) -> Self {
        Self {
            base_shear: f.base_shear,
            weight: f.weight,
            largest: f.largest_displacement,
            captured: f.mass_captured,
            mass: f.total_mass,
        }
    }
}

/// One mode's line of the table: what it does under the spectrum.
pub(super) struct ModeRow {
    /// Its number, from 1.
    pub number: usize,
    /// Period (s).
    pub period: f64,
    /// Spectral acceleration (m/s²).
    pub acceleration: f64,
    /// The share of the mass it moves in the direction of the motion.
    pub mass_ratio: f64,
    /// Its base shear (N).
    pub base_shear: f64,
}

pub(super) fn results(ui: &mut egui::Ui, look: &Look, found: &Totals, nodes: &[String]) {
    let name = |i: usize| nodes.get(i).map_or("?", String::as_str);
    eng::properties(ui, "st-quake-result", |ui| {
        eng::property(ui, look, tr("Base shear"), |ui| {
            eng::value(ui, look, &format!("{} kN", short(found.base_shear / 1e3)));
        });
        eng::property(ui, look, tr("Share of the weight"), |ui| {
            let share = if found.weight > 0.0 {
                100.0 * found.base_shear / found.weight
            } else {
                0.0
            };
            eng::value(ui, look, &format!("{} %", short(share)));
        });
        eng::property(ui, look, tr("Largest movement"), |ui| {
            eng::value(
                ui,
                look,
                &format!(
                    "{} mm · {} {}",
                    short(found.largest.1 * 1e3),
                    tr("node"),
                    name(found.largest.0)
                ),
            );
        });
        eng::property(ui, look, tr("Mass in the modes"), |ui| {
            eng::value(ui, look, &format!("{} %", short(found.captured * 100.0)));
        });
        eng::property(ui, look, tr("Mass of the structure"), |ui| {
            eng::value(ui, look, &format!("{} kg", short(found.mass)));
        });
    });
}

pub(super) fn mode_table(
    ui: &mut egui::Ui,
    p: &Palette,
    rows: &[ModeRow],
    captured: f64,
    selected: Option<usize>,
) {
    egui::ScrollArea::horizontal()
        .id_salt("vortia_quake_modes_scroll")
        .show(ui, |ui| {
            egui::Grid::new("vortia_quake_modes")
                .num_columns(5)
                .spacing([22.0, 2.0])
                .show(ui, |ui| {
                    for head in ["Mode", "Period (s)", "Sa (g)", "Mass (%)", "Shear (kN)"] {
                        heading(ui, p, head);
                    }
                    ui.end_row();
                    for (i, m) in rows.iter().enumerate() {
                        let n = RichText::new(m.number.to_string()).font(eng::value_font());
                        ui.label(if selected == Some(i) {
                            n.color(for_egui::color(p.accent_default)).strong()
                        } else {
                            n
                        });
                        cell(ui, format!("{:.3}", m.period));
                        cell(ui, format!("{:.3}", m.acceleration / G));
                        cell(ui, format!("{:.1}", m.mass_ratio * 100.0));
                        cell(ui, format!("{:.1}", m.base_shear / 1e3));
                        ui.end_row();
                    }
                });
        });
    ui.add_space(space::XS);
    ui.add(
        egui::Label::new(
            RichText::new(trf(
                "{} modes carry {} % of the mass in this direction.",
                &[&rows.len(), &short(captured * 100.0)],
            ))
            .font(eng::caption())
            .color(for_egui::color(p.text_secondary)),
        )
        .wrap(),
    );
}

fn member_table(ui: &mut egui::Ui, p: &Palette, found: &Seismic, names: &[String]) {
    egui::ScrollArea::horizontal()
        .id_salt("vortia_quake_members_scroll")
        .show(ui, |ui| {
            egui::Grid::new("vortia_quake_members")
                .num_columns(4)
                .spacing([22.0, 2.0])
                .show(ui, |ui| {
                    for head in ["Member", "N (kN)", "V (kN)", "M (kN·m)"] {
                        heading(ui, p, head);
                    }
                    ui.end_row();
                    for (i, m) in found.members.iter().enumerate() {
                        ui.label(
                            RichText::new(names.get(i).map_or("?", String::as_str))
                                .font(eng::value_font()),
                        );
                        cell(ui, short(m.largest[0] / 1e3));
                        cell(ui, short(m.largest[1] / 1e3));
                        cell(ui, short(m.largest[2] / 1e3));
                        ui.end_row();
                    }
                });
        });
}
