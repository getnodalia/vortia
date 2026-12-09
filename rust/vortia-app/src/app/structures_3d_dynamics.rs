// SPDX-License-Identifier: GPL-3.0-or-later
//! The Modes and Seismic views of a space frame: the frame swinging in one of its natural modes
//! or at the combined peak of a ground motion, in the same orbiting view as its diagrams, with the
//! shared player to run the swing and the column beside it for the numbers. The engines are
//! `vortia_struct::space_modal` and `space_seismic`; the geometry is in `space3d`.

use super::structures::{heading, nothing_to_draw, number, placeholder, short};
use super::structures_3d::{
    FILL, camera_buttons, draw_gizmo, draw_ground, draw_supports, pos, steer,
};
use super::structures_seismic::{self as quake, ModeRow, Totals};
use crate::i18n::{tr, trf};
use crate::seismic;
use crate::space3d::{self, Camera};
use crate::structures::{Outcome, Structures};
use eframe::egui::{self, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, for_egui, space};
use vortia_struct::{SpaceModal, SpaceModel, SpaceSeismic};

/// The frames in one swing: a picture of the motion, not its pace.
const FRAMES: usize = 60;
/// The height of the spectrum plot under the drawing.
const PLOT_HEIGHT: f32 = 176.0;
/// Segments a bent member is drawn with.
const SEGMENTS: usize = 16;

/// The modes view: which mode, and the frame swinging in it.
pub(super) fn modes(ui: &mut egui::Ui, look: &Look, state: &mut Structures, height: f32) {
    let p = &look.palette;
    state.ensure_space_modes();
    let mut mode = state.space_mode;
    let mut swing = state.swing.clone();
    match (&state.outcome, &state.space_modal) {
        (Outcome::Space(both), Some(Ok(found))) => {
            ui.horizontal_wrapped(|ui| {
                for (i, m) in found.modes.iter().enumerate() {
                    let text = format!("{} · {} Hz", m.number, short(m.frequency));
                    if ui.selectable_label(mode == i, text).clicked() {
                        mode = i;
                    }
                }
            });
            ui.add_space(space::SM);
            let dt = ui.input(|i| i.stable_dt);
            swing.tick(dt, FRAMES);
            let phase = (swing.frame as f64 / FRAMES as f64) * std::f64::consts::TAU;
            if let Some(m) = found.modes.get(mode) {
                let title = format!(
                    "{} {} · {} Hz · {} s",
                    tr("Mode"),
                    m.number,
                    short(m.frequency),
                    short(m.period)
                );
                shaken(
                    ui,
                    p,
                    &both.0,
                    &m.shape,
                    phase.sin(),
                    &mut state.camera,
                    height - 112.0,
                    &title,
                );
            }
            ui.add_space(space::SM);
            let degrees = format!("{}°", swing.frame * 360 / FRAMES);
            crate::player::bar(ui, p, &mut swing, FRAMES, &degrees);
        }
        (Outcome::Space(_), Some(Err(why))) => {
            placeholder(ui, p, crate::engine_es::message(why), height);
        }
        _ => placeholder(ui, p, nothing_to_draw(state), height),
    }
    state.space_mode = mode;
    state.swing = swing;
}

/// The seismic view: the frame shaken in one mode or at the combined peak, the spectrum beneath
/// it with the modes marked on it, and the player.
pub(super) fn quake_view(ui: &mut egui::Ui, look: &Look, state: &mut Structures, height: f32) {
    let p = &look.palette;
    state.ensure_space_quake();
    let mut mode = state.space_quake_mode;
    let mut shake = state.shake.clone();
    match (&state.outcome, &state.space_quake) {
        (Outcome::Space(both), Some(Ok(found))) => {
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
            let shape = match mode.and_then(|i| found.modes.get(i)) {
                Some(m) => m.shape.clone(),
                None => seismic::space_envelope_shape(found),
            };
            let title = match mode.and_then(|i| found.modes.get(i)) {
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
            let canvas = (height - PLOT_HEIGHT - 150.0).max(160.0);
            shaken(
                ui,
                p,
                &both.0,
                &shape,
                phase.sin(),
                &mut state.camera,
                canvas,
                &title,
            );
            ui.add_space(space::SM);
            let points: Vec<[f64; 2]> = found
                .modes
                .iter()
                .map(|m| [m.period, m.acceleration])
                .collect();
            quake::spectrum_plot(ui, p, &state.quake_setup, &points, mode, PLOT_HEIGHT);
            ui.add_space(space::SM);
            let degrees = format!("{}°", shake.frame * 360 / FRAMES);
            crate::player::bar(ui, p, &mut shake, FRAMES, &degrees);
        }
        (Outcome::Space(_), Some(Err(why))) => {
            placeholder(ui, p, crate::engine_es::message(why), height);
        }
        _ => placeholder(ui, p, nothing_to_draw(state), height),
    }
    state.space_quake_mode = mode;
    state.shake = shake;
}

/// The frame at rest, faint, with the shape swinging over it, in the orbiting view.
#[allow(clippy::too_many_arguments)]
fn shaken(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &SpaceModel,
    shape: &[[f64; 6]],
    swing: f64,
    camera: &mut Camera,
    height: f32,
    title: &str,
) {
    let width = ui.available_width().max(320.0);
    let (response, painter) =
        ui.allocate_painter(Vec2::new(width, height), egui::Sense::click_and_drag());
    let rect = response.rect;
    painter.rect_filled(rect, 12.0, for_egui::color(p.surface_sunken));
    let painter = painter.with_clip_rect(rect);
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
    painter.text(
        rect.left_top() + Vec2::new(14.0, 12.0),
        egui::Align2::LEFT_TOP,
        format!("{title} · {} × {}", tr("enlarged"), short(k)),
        eng::caption(),
        for_egui::color(p.text_secondary),
    );
    painter.text(
        rect.right_bottom() - Vec2::new(14.0, 12.0),
        egui::Align2::RIGHT_BOTTOM,
        tr("Drag to turn, Shift-drag to slide, scroll to zoom, double-click to reset."),
        egui::FontId::proportional(nodalia_theme::font_size::SMALL),
        for_egui::color(p.text_tertiary),
    );
    camera_buttons(ui, rect, camera);
}

fn screen(proj: &space3d::Projection, points: &[space3d::V3]) -> Vec<Pos2> {
    points.iter().map(|q| pos(proj.point(*q).0)).collect()
}

// --- the column beside the drawing -------------------------------------------------------------

/// The frequencies and the share of the mass each mode moves.
pub(super) fn modes_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    state.ensure_space_modes();
    let p = &look.palette;
    let selected = state.space_mode;
    let Some(Ok(modal)) = &state.space_modal else {
        return;
    };
    super::module_bar::section(ui, look, "st-modes", tr("Natural modes"), |ui| {
        mode_table(ui, p, modal, selected);
    });
    ui.add_space(space::SM);
    ui.add(
        egui::Label::new(
            RichText::new(trf(
                "Mass of the structure: {} kg. These modes move {} % of it along X, {} % along Y and {} % along Z.",
                &[
                    &short(modal.total_mass),
                    &format!("{:.0}", modal.cumulative[0] * 100.0),
                    &format!("{:.0}", modal.cumulative[1] * 100.0),
                    &format!("{:.0}", modal.cumulative[2] * 100.0),
                ],
            ))
            .color(for_egui::color(p.text_secondary)),
        )
        .wrap(),
    );
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                "Only the form of a mode and its frequency mean anything: the shape is drawn enlarged, and its swing is a picture of the motion, not its speed.",
            ))
            .size(nodalia_theme::font_size::SMALL)
            .color(for_egui::color(p.text_tertiary)),
        )
        .wrap(),
    );
    notes_of(ui, p, &modal.notes);
}

fn mode_table(ui: &mut egui::Ui, p: &Palette, modal: &SpaceModal, selected: usize) {
    egui::ScrollArea::horizontal()
        .id_salt("vortia_space_modes_scroll")
        .show(ui, |ui| {
            egui::Grid::new("vortia_space_modes")
                .num_columns(7)
                .spacing([22.0, 2.0])
                .show(ui, |ui| {
                    for head in [
                        "Mode",
                        "Frequency (Hz)",
                        "Period (s)",
                        "ω (rad/s)",
                        "Mass x (%)",
                        "Mass y (%)",
                        "Mass z (%)",
                    ] {
                        heading(ui, p, head);
                    }
                    ui.end_row();
                    for (i, m) in modal.modes.iter().enumerate() {
                        let name = RichText::new(m.number.to_string()).font(eng::value_font());
                        ui.label(if i == selected {
                            name.color(for_egui::color(p.accent_default)).strong()
                        } else {
                            name
                        });
                        number(ui, format!("{:.3}", m.frequency));
                        number(ui, format!("{:.4}", m.period));
                        number(ui, format!("{:.2}", m.omega));
                        for share in m.mass_ratio {
                            number(ui, format!("{:.1}", share * 100.0));
                        }
                        ui.end_row();
                    }
                });
        });
}

fn notes_of(ui: &mut egui::Ui, p: &Palette, notes: &[String]) {
    quake::notes(ui, p, notes);
}

/// The ground motion's choices and what came of them.
pub(super) fn quake_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    state.ensure_space_quake();
    let p = &look.palette;
    let before = (state.quake_setup.clone(), state.space_axis);
    super::module_bar::section(ui, look, "st-quake", tr("Ground motion"), |ui| {
        quake::controls(
            ui,
            look,
            &mut state.quake_setup,
            Some(&mut state.space_axis),
        );
    });
    ui.add_space(space::SM);
    if (state.quake_setup.clone(), state.space_axis) != before {
        state.quake_setup.clamp();
        state.space_quake = None;
        state.shake.rewind();
        state.shake.playing = true;
        state.ensure_space_quake();
    }
    let (names, nodes) = match &state.outcome {
        Outcome::Space(both) => (
            both.0.members.iter().map(|m| m.name.clone()).collect(),
            both.0.nodes.iter().map(|n| n.name.clone()).collect(),
        ),
        _ => (Vec::new(), Vec::new()),
    };
    let selected = state.space_quake_mode;
    match &state.space_quake {
        Some(Ok(found)) => {
            super::module_bar::section(ui, look, "st-quake-result", tr("Peak response"), |ui| {
                quake::results(ui, look, &totals(found), &nodes);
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
                quake::mode_table(ui, p, &rows, found.mass_captured, selected);
            });
            ui.add_space(space::SM);
            super::module_bar::section(ui, look, "st-quake-members", tr("Peak forces"), |ui| {
                member_table(ui, p, found, &names);
            });
            notes_of(ui, p, &found.notes);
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

fn totals(found: &SpaceSeismic) -> Totals {
    Totals {
        base_shear: found.base_shear,
        weight: found.weight,
        largest: found.largest_displacement,
        captured: found.mass_captured,
        mass: found.total_mass,
    }
}

fn member_table(ui: &mut egui::Ui, p: &Palette, found: &SpaceSeismic, names: &[String]) {
    egui::ScrollArea::horizontal()
        .id_salt("vortia_space_quake_members_scroll")
        .show(ui, |ui| {
            egui::Grid::new("vortia_space_quake_members")
                .num_columns(7)
                .spacing([22.0, 2.0])
                .show(ui, |ui| {
                    for head in [
                        "Member",
                        "N (kN)",
                        "Vy (kN)",
                        "Vz (kN)",
                        "T (kN·m)",
                        "My (kN·m)",
                        "Mz (kN·m)",
                    ] {
                        heading(ui, p, head);
                    }
                    ui.end_row();
                    for (i, m) in found.members.iter().enumerate() {
                        ui.label(
                            RichText::new(names.get(i).map_or("?", String::as_str))
                                .font(eng::value_font()),
                        );
                        for v in m.largest {
                            number(ui, short(v / 1e3));
                        }
                        ui.end_row();
                    }
                });
        });
}
