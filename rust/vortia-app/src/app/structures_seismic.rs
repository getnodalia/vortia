// SPDX-License-Identifier: GPL-3.0-or-later
//! The Seismic view of the Structures page: the structure shaken in one of its modes or at the
//! combined peak, the response spectrum beneath it with the modes marked on it, and the shared
//! player to run the swing. The column beside holds the ground motion's choices and what came of
//! them, in the same foldable sections as every other module page.

use super::module_frame;
use super::plate_view::{number, scaled};
use super::structures::{
    Fit, Room, SWING_FRAMES, draw_supports, members, notes, nothing_to_draw, short, swing,
};
use super::workspace::figure;
use crate::i18n::tr;
use crate::seismic::{self, Rule};
use crate::structures::{Pt, Structures, extent, mode_curve};
use eframe::egui::{self, Pos2, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, for_egui, space};
use vortia_struct::spectral::{Direction, G, Ground, Kind, Seismic};
use vortia_struct::{Model, SpaceDirection};

/// How much of the structure's size its largest movement is drawn as.
const SHARE: f64 = 0.12;

/// The structure shaken in the mode picked, or at the combined peak.
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, state: &mut Structures, room: Room) {
    let dt = ui.input(|i| i.stable_dt);
    state.shake.tick(dt, SWING_FRAMES);
    let (Some((model, _)), Some(Ok(found))) = (state.solved(), &state.quake) else {
        let why = match &state.quake {
            Some(Err(why)) => crate::engine_es::message(why),
            _ => nothing_to_draw(state),
        };
        return room.say(ui, p, why);
    };
    drawing(
        ui,
        p,
        model,
        found,
        state.quake_mode,
        swing(&state.shake),
        room,
    );
}

/// Where the modes are on the spectrum: period (s) and acceleration (m/s²).
pub(super) fn spectrum_points(state: &Structures) -> Vec<[f64; 2]> {
    match &state.quake {
        Some(Ok(found)) => found
            .modes
            .iter()
            .map(|m| [m.period, m.acceleration])
            .collect(),
        _ => Vec::new(),
    }
}

/// The structure shaken: the rest position faint, the shape swinging over it.
fn drawing(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    found: &Seismic,
    mode: Option<usize>,
    swing: f64,
    room: Room,
) {
    let (_, painter) = room.surface(ui, egui::Sense::hover());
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
    let fit = Fit::new(room.clear, cloud.into_iter());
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
    let words = format!("{title} · {} × {}", tr("enlarged"), short(magnification));
    room.caption(&painter, p, words);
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
    let size = Vec2::new(ui.available_width(), height);
    let (response, painter) = ui.allocate_painter(size, egui::Sense::hover());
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
    let title = tr("Response spectrum: acceleration (g) against period").to_owned();
    let remark = tr("The dots are the modes of the structure.");
    module_frame::plot_words(&painter, p, response.rect, title, remark);
}

/// The ground motion's choices.
pub(super) fn setup(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let before = state.quake_setup.clone();
    module_frame::panel(ui, look, tr("Ground motion"), |ui| {
        controls(ui, look, &mut state.quake_setup, None);
    });
    if state.quake_setup != before {
        state.quake_setup.clamp();
        state.quake = None;
        state.shake.rewind();
        state.shake.playing = true;
        state.ensure_quake();
    }
}

/// What came of the ground motion: the whole structure, its modes and its members.
pub(super) fn panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let mut mode = state.quake_mode;
    let mut picked = state.picked;
    if let (Some((model, _)), Some(Ok(found))) = (state.solved(), &state.quake) {
        let nodes: Vec<&str> = model.nodes.iter().map(|n| n.name.as_str()).collect();
        results(ui, look, &Totals::from(found), &nodes);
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
        modes(ui, look, &rows, &mut mode);
        let list: Vec<(&str, Option<f64>)> = model
            .members
            .iter()
            .map(|m| (m.name.as_str(), None))
            .collect();
        members(ui, look, &list, &mut picked, |ui, i| {
            let Some(m) = found.members.get(i) else {
                return;
            };
            for (name, value, unit) in [
                ("Axial force", m.largest[0], "kN"),
                ("Shear force", m.largest[1], "kN"),
                ("Bending moment", m.largest[2], "kN·m"),
            ] {
                figure(
                    ui,
                    look,
                    tr(name),
                    &format!("{} {unit}", short(value / 1e3)),
                );
            }
        });
        notes(ui, look, &found.notes);
    }
    state.quake_mode = mode;
    state.picked = picked;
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

pub(super) fn results(ui: &mut egui::Ui, look: &Look, found: &Totals, nodes: &[&str]) {
    let name = |i: usize| nodes.get(i).copied().unwrap_or("?");
    eng::panel_header(ui, look, tr("Peak response"), |_| {});
    let shear = format!("{} kN", short(found.base_shear / 1e3));
    figure(ui, look, tr("Base shear"), &shear);
    let share = if found.weight > 0.0 {
        100.0 * found.base_shear / found.weight
    } else {
        0.0
    };
    figure(
        ui,
        look,
        tr("Share of the weight"),
        &format!("{} %", short(share)),
    );
    let moved = format!(
        "{} mm · {}",
        short(found.largest.1 * 1e3),
        name(found.largest.0)
    );
    figure(ui, look, tr("Largest movement"), &moved);
    let captured = format!("{} %", short(found.captured * 100.0));
    figure(ui, look, tr("Mass in the modes"), &captured);
    let mass = format!("{} kg", short(found.mass));
    figure(ui, look, tr("Mass of the structure"), &mass);
}

/// The combined peak and every mode that moves some of the mass, one of them on show.
pub(super) fn modes(ui: &mut egui::Ui, look: &Look, rows: &[ModeRow], mode: &mut Option<usize>) {
    eng::panel_header(ui, look, tr("Modes"), |_| {});
    if module_frame::pick(ui, look, tr("Combined"), "", mode.is_none()) {
        *mode = None;
    }
    for (i, m) in rows.iter().enumerate() {
        let on = *mode == Some(i);
        // A mode that moves no mass in this direction is not worth a row of its own.
        if m.mass_ratio < 0.001 && !on {
            continue;
        }
        let name = format!("{} {}", tr("Mode"), m.number);
        if module_frame::pick(ui, look, &name, &format!("{} s", short(m.period)), on) {
            *mode = Some(i);
        }
        if on {
            ui.indent(("vortia-quake-mode", i), |ui| {
                let acceleration = format!("{:.3} g", m.acceleration / G);
                figure(ui, look, tr("Acceleration"), &acceleration);
                figure(
                    ui,
                    look,
                    tr("Mass"),
                    &format!("{:.1} %", m.mass_ratio * 100.0),
                );
                let shear = format!("{} kN", short(m.base_shear / 1e3));
                figure(ui, look, tr("Base shear"), &shear);
            });
        }
    }
    ui.add_space(space::SM);
}
