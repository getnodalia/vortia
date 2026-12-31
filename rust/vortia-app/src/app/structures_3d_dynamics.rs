// SPDX-License-Identifier: GPL-3.0-or-later
//! The Modes and Seismic views of a space frame: the frame swinging in one of its natural modes
//! or at the combined peak of a ground motion, in the same orbiting view as its diagrams, with the
//! shared player to run the swing and the column beside it for the numbers. The engines are
//! `vortia_struct::space_modal` and `space_seismic`; the geometry is in `space3d`.

use super::module_frame;
use super::structures::{Room, SWING_FRAMES, members, notes, nothing_to_draw, short, swing};
use super::structures_3d::{
    FILL, camera_buttons, draw_gizmo, draw_ground, draw_supports, pos, steer,
};
use super::structures_seismic::{self as quake, ModeRow, Totals};
use super::workspace::{self, figure};
use crate::i18n::tr;
use crate::seismic;
use crate::space3d::{self, Camera};
use crate::structures::{Outcome, Structures};
use eframe::egui::{self, Pos2, Stroke};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::for_egui;
use vortia_struct::{SpaceModel, SpaceSeismic};

/// Segments a bent member is drawn with.
const SEGMENTS: usize = 16;

/// The frame swinging in the mode picked.
pub(super) fn modes(ui: &mut egui::Ui, look: &Look, state: &mut Structures, room: Room) {
    let dt = ui.input(|i| i.stable_dt);
    state.swing.tick(dt, SWING_FRAMES);
    let found = match (&state.outcome, &state.space_modal) {
        (Outcome::Space(both), Some(Ok(found))) => {
            found.modes.get(state.space_mode).map(|m| (&both.0, m))
        }
        (_, Some(Err(why))) => {
            return room.say(ui, &look.palette, crate::engine_es::message(why));
        }
        _ => None,
    };
    let Some((model, m)) = found else {
        return room.say(ui, &look.palette, nothing_to_draw(state));
    };
    let title = format!(
        "{} {} · {} Hz · {} s",
        tr("Mode"),
        m.number,
        short(m.frequency),
        short(m.period)
    );
    let at = swing(&state.swing);
    shaken(
        ui,
        look,
        model,
        &m.shape,
        at,
        &mut state.camera,
        room,
        &title,
    );
}

/// The frame shaken in one mode or at the combined peak of a ground motion.
pub(super) fn quake_view(ui: &mut egui::Ui, look: &Look, state: &mut Structures, room: Room) {
    let dt = ui.input(|i| i.stable_dt);
    state.shake.tick(dt, SWING_FRAMES);
    let (Outcome::Space(both), Some(Ok(found))) = (&state.outcome, &state.space_quake) else {
        let why = match &state.space_quake {
            Some(Err(why)) => crate::engine_es::message(why),
            _ => nothing_to_draw(state),
        };
        return room.say(ui, &look.palette, why);
    };
    let mode = state.space_quake_mode.and_then(|i| found.modes.get(i));
    let shape = match mode {
        Some(m) => m.shape.clone(),
        None => seismic::space_envelope_shape(found),
    };
    let title = match mode {
        Some(m) => format!(
            "{} {} · {} Hz · Sa {} g · {} {} mm",
            tr("Mode"),
            m.number,
            short(m.frequency),
            short(m.acceleration / vortia_struct::spectral::G),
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
    let at = swing(&state.shake);
    shaken(
        ui,
        look,
        &both.0,
        &shape,
        at,
        &mut state.camera,
        room,
        &title,
    );
}

/// Where the modes are on the spectrum: period (s) and acceleration (m/s²).
pub(super) fn spectrum_points(state: &Structures) -> Vec<[f64; 2]> {
    match &state.space_quake {
        Some(Ok(found)) => found
            .modes
            .iter()
            .map(|m| [m.period, m.acceleration])
            .collect(),
        _ => Vec::new(),
    }
}

/// The frame at rest, faint, with the shape swinging over it, in the orbiting view.
#[allow(clippy::too_many_arguments)]
fn shaken(
    ui: &mut egui::Ui,
    look: &Look,
    model: &SpaceModel,
    shape: &[[f64; 6]],
    swing: f64,
    camera: &mut Camera,
    room: Room,
    title: &str,
) {
    let p = &look.palette;
    let (response, painter) = room.surface(ui, egui::Sense::click_and_drag());
    let rect = room.clear;
    let fit = f64::from(rect.width().min(rect.height())) * FILL;
    let middle = [
        f64::from(rect.center().x),
        f64::from(rect.center().y) + f64::from(rect.height()) * 0.04,
    ];
    steer(ui, &response, camera, fit, false);
    let (centre, radius) = space3d::bounds(model.nodes.iter().map(|n| n.position()));
    let proj = camera.projection(centre, radius, middle, fit);
    draw_ground(&painter, p, model, &proj);
    let k = space3d::shake_scale(model, shape);
    let faint = Stroke::new(1.5, for_egui::color(p.text_tertiary).gamma_multiply(0.7));
    let line = Stroke::new(3.5, for_egui::color(p.accent_default));
    for i in 0..model.members.len() {
        let at_rest = space3d::shaken_member(model, shape, i, 0.0, 1);
        painter.add(egui::Shape::line(screen(&proj, &at_rest), faint));
        let moved = space3d::shaken_member(model, shape, i, k * swing, SEGMENTS);
        painter.add(egui::Shape::line(screen(&proj, &moved), line));
    }
    for i in 0..model.nodes.len() {
        if let Some(q) = space3d::shaken_node(model, shape, i, k * swing) {
            painter.circle_filled(pos(proj.point(q).0), 3.5, for_egui::color(p.accent_default));
        }
    }
    draw_supports(&painter, p, model, &proj);
    draw_gizmo(&painter, p, rect, &proj);
    let words = format!("{title} · {} × {}", tr("enlarged"), short(k));
    room.caption(&painter, p, words);
    camera_buttons(ui, look, rect, camera);
}

fn screen(proj: &space3d::Projection, points: &[space3d::V3]) -> Vec<Pos2> {
    points.iter().map(|q| pos(proj.point(*q).0)).collect()
}

// --- the column beside the drawing -------------------------------------------------------------

/// The natural modes, one of them picked, and what it is.
pub(super) fn modes_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let mut mode = state.space_mode;
    if let Some(Ok(modal)) = &state.space_modal {
        eng::panel_header(ui, look, tr("Natural modes"), |_| {});
        ui.spacing_mut().item_spacing.y = 1.0;
        for (i, m) in modal.modes.iter().enumerate() {
            let name = format!("{} {}", tr("Mode"), m.number);
            let value = format!("{} Hz", short(m.frequency));
            if module_frame::pick(ui, look, &name, &value, mode == i) {
                mode = i;
            }
        }
        if let Some(m) = modal.modes.get(mode) {
            workspace::heading(ui, look, &format!("{} {}", tr("Mode"), m.number));
            figure(ui, look, tr("Period"), &format!("{} s", short(m.period)));
            figure(ui, look, "ω", &format!("{} rad/s", short(m.omega)));
            for (name, share) in [
                "Mass moved along x",
                "Mass moved along y",
                "Mass moved along z",
            ]
            .into_iter()
            .zip(m.mass_ratio)
            {
                figure(ui, look, tr(name), &format!("{:.1} %", share * 100.0));
            }
        }
        workspace::heading(ui, look, tr("Structure"));
        let mass = format!("{} kg", short(modal.total_mass));
        figure(ui, look, tr("Mass"), &mass);
        for (name, share) in [
            "In these modes along x",
            "In these modes along y",
            "In these modes along z",
        ]
        .into_iter()
        .zip(modal.cumulative)
        {
            figure(ui, look, tr(name), &format!("{:.0} %", share * 100.0));
        }
        notes(ui, look, &modal.notes);
    }
    state.space_mode = mode;
}

/// The ground motion's choices.
pub(super) fn quake_setup(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let before = (state.quake_setup.clone(), state.space_axis);
    module_frame::panel(ui, look, tr("Ground motion"), |ui| {
        let axis = Some(&mut state.space_axis);
        quake::controls(ui, look, &mut state.quake_setup, axis);
    });
    if (state.quake_setup.clone(), state.space_axis) != before {
        state.quake_setup.clamp();
        state.space_quake = None;
        state.shake.rewind();
        state.shake.playing = true;
        state.ensure_space_quake();
    }
}

/// What came of the ground motion: the whole frame, its modes and its members.
pub(super) fn quake_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let mut mode = state.space_quake_mode;
    let mut picked = state.picked;
    if let (Outcome::Space(both), Some(Ok(found))) = (&state.outcome, &state.space_quake) {
        let model = &both.0;
        let nodes: Vec<&str> = model.nodes.iter().map(|n| n.name.as_str()).collect();
        quake::results(ui, look, &totals(found), &nodes);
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
        quake::modes(ui, look, &rows, &mut mode);
        let list: Vec<(&str, Option<f64>)> = model
            .members
            .iter()
            .map(|m| (m.name.as_str(), None))
            .collect();
        members(ui, look, &list, &mut picked, |ui, i| {
            let Some(m) = found.members.get(i) else {
                return;
            };
            for ((name, unit), value) in [
                ("Axial force", "kN"),
                ("Shear Vy", "kN"),
                ("Shear Vz", "kN"),
                ("Torque", "kN·m"),
                ("Moment My", "kN·m"),
                ("Moment Mz", "kN·m"),
            ]
            .into_iter()
            .zip(m.largest)
            {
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
    state.space_quake_mode = mode;
    state.picked = picked;
}

fn totals(found: &SpaceSeismic) -> Totals {
    Totals {
        base_shear: found.base_shear,
        weight: found.weight,
        largest: found.largest_displacement,
        captured: found.mass_captured,
        mass: found.total_mass,
    }
}
