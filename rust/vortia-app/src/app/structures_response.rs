// SPDX-License-Identifier: GPL-3.0-or-later
//! The Response view of the Structures page: the structure moving under a load that changes in
//! time, the history of one node beneath it, and the shared player to run it. The column beside
//! it holds the load's choices, or what came of them.

use super::module_frame;
use super::plate_view::{number, scaled};
use super::structures::{Fit, Room, draw_supports, notes, nothing_to_draw, short};
use super::workspace::figure;
use crate::i18n::{tr, trf};
use crate::response::{Kind, Setup};
use crate::structures::{Pt, Structures, extent, mode_curve};
use eframe::egui::{self, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, for_egui, space};
use vortia_struct::{Dynamic, Model};

/// How much of the structure's size its largest movement is drawn as.
const SHARE: f64 = 0.12;

/// The structure at the moment on show.
pub(super) fn show(ui: &mut egui::Ui, p: &Palette, state: &mut Structures, room: Room) {
    let dt = ui.input(|i| i.stable_dt);
    if let Some(Ok(d)) = &state.response {
        state.playback.tick(dt, d.times.len());
    }
    let (Some((model, _)), Some(Ok(d))) = (state.solved(), &state.response) else {
        let why = match &state.response {
            Some(Err(why)) => crate::engine_es::message(why),
            _ => nothing_to_draw(state),
        };
        return room.say(ui, p, why);
    };
    let frame = state.playback.frame.min(d.times.len().saturating_sub(1));
    drawing(ui, p, model, d, frame, followed(state, model, d), room);
}

/// The node whose motion is plotted.
fn followed(state: &Structures, model: &Model, d: &Dynamic) -> usize {
    state
        .response_node
        .unwrap_or(d.peak.0)
        .min(model.nodes.len().saturating_sub(1))
}

/// The history of the node followed, and the player under it.
pub(super) fn history_bar(ui: &mut egui::Ui, p: &Palette, state: &mut Structures, height: f32) {
    let mut play = state.playback.clone();
    if let (Some((model, _)), Some(Ok(d))) = (state.solved(), &state.response) {
        let frames = d.times.len();
        let frame = play.frame.min(frames.saturating_sub(1));
        history(ui, p, model, d, followed(state, model, d), frame, height);
        let time = format!("{} s", short(d.times.get(frame).copied().unwrap_or(0.0)));
        module_frame::player(ui, p, &mut play, frames, &time);
    }
    state.playback = play;
}

/// The structure at one moment: the rest position faint, the moving one over it, the node the
/// history follows ringed.
fn drawing(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    d: &Dynamic,
    frame: usize,
    node: usize,
    room: Room,
) {
    let (_, painter) = room.surface(ui, egui::Sense::hover());
    let Some(row) = d.displacements.get(frame) else {
        return;
    };
    let magnification = if d.peak.2 > 0.0 {
        extent(model) * SHARE / d.peak.2
    } else {
        0.0
    };
    // The box leaves room for every position the nodes reach.
    let mut cloud: Vec<Pt> = model.nodes.iter().map(|n| [n.x, n.y]).collect();
    for at in d.displacements.iter().step_by(4) {
        for (n, u) in model.nodes.iter().zip(at) {
            cloud.push([n.x + u[0] * magnification, n.y + u[1] * magnification]);
        }
    }
    let fit = Fit::new(room.clear, cloud.into_iter());
    let faint = Stroke::new(1.5, for_egui::color(p.text_tertiary).gamma_multiply(0.7));
    let line = Stroke::new(3.5, for_egui::color(p.accent_default));
    let zero = vec![[0.0; 3]; model.nodes.len()];
    for i in 0..model.members.len() {
        let at_rest: Vec<Pos2> = mode_curve(model, &zero, i, 0.0, 2)
            .into_iter()
            .map(|q| fit.to_screen(q))
            .collect();
        painter.add(egui::Shape::line(at_rest, faint));
        let moved: Vec<Pos2> = mode_curve(model, row, i, magnification, 24)
            .into_iter()
            .map(|q| fit.to_screen(q))
            .collect();
        painter.add(egui::Shape::line(moved, line));
    }
    for (i, (n, u)) in model.nodes.iter().zip(row).enumerate() {
        let at = fit.to_screen([n.x + u[0] * magnification, n.y + u[1] * magnification]);
        painter.circle_filled(at, 3.5, for_egui::color(p.accent_default));
        if i == node {
            painter.circle_stroke(at, 8.0, Stroke::new(1.5, for_egui::color(p.accent_default)));
        }
    }
    draw_supports(&painter, p, model, &fit);
    let words = format!(
        "{} {} s · {} × {}",
        tr("Time"),
        short(d.times.get(frame).copied().unwrap_or(0.0)),
        tr("movement enlarged"),
        short(magnification)
    );
    room.caption(&painter, p, words);
}

/// What a node does over time, in millimetres: its movement, the load as the movement it would
/// cause if it acted slowly, and a cursor at the moment on show.
fn history(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    d: &Dynamic,
    node: usize,
    frame: usize,
    height: f32,
) {
    let size = Vec2::new(ui.available_width(), height);
    let (response, painter) = ui.allocate_painter(size, egui::Sense::hover());
    let steps = d.times.len();
    if steps < 2 {
        return;
    }
    let column = {
        let across = |c: usize| {
            d.displacements
                .iter()
                .filter_map(|row| row.get(node).and_then(|u| u.get(c)).map(|v| v.abs()))
                .fold(0.0_f64, f64::max)
        };
        usize::from(across(1) >= across(0))
    };
    let at = |row: &Vec<[f64; 3]>| {
        row.get(node)
            .and_then(|u| u.get(column))
            .map_or(0.0, |v| *v)
            * 1e3
    };
    let values: Vec<f64> = d.displacements.iter().map(at).collect();
    let statics = d
        .statics
        .get(node)
        .and_then(|u| u.get(column))
        .map_or(0.0, |v| *v)
        * 1e3;
    let load: Vec<f64> = d.load.iter().map(|g| g * statics).collect();
    let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
    for v in values.iter().chain(&load).chain([&statics]) {
        lo = lo.min(*v);
        hi = hi.max(*v);
    }
    if hi - lo < 1e-12 {
        hi = lo + 1.0;
    }
    let pad = 0.08 * (hi - lo);
    let (lo, hi) = (lo - pad, hi + pad);
    let area = egui::Rect::from_min_max(
        response.rect.min + Vec2::new(54.0, 34.0),
        response.rect.max - Vec2::new(16.0, 24.0),
    );
    let t_end = d.times.last().copied().unwrap_or(1.0).max(1e-12);
    let x = |t: f64| area.left() + (t / t_end) as f32 * area.width();
    let y = |v: f64| area.bottom() - ((v - lo) / (hi - lo)) as f32 * area.height();
    let grid = Stroke::new(1.0, for_egui::color(p.border_subtle));
    let ink = for_egui::color(p.text_tertiary);
    // The zero line, and the static value the motion settles around.
    painter.line_segment(
        [
            Pos2::new(area.left(), y(0.0)),
            Pos2::new(area.right(), y(0.0)),
        ],
        grid,
    );
    // The labels stay apart: the zero is left out when it would sit on the lowest.
    let mut labels = vec![hi, lo];
    if (y(0.0) - y(lo)).abs() > 14.0 && (y(0.0) - y(hi)).abs() > 14.0 {
        labels.push(0.0);
    }
    for value in labels {
        painter.text(
            Pos2::new(area.left() - 8.0, y(value)),
            egui::Align2::RIGHT_CENTER,
            if value == 0.0 {
                "0".to_owned()
            } else {
                short(value)
            },
            eng::value_font(),
            ink,
        );
    }
    let load_line: Vec<Pos2> = d
        .times
        .iter()
        .zip(&load)
        .map(|(&t, &v)| Pos2::new(x(t), y(v)))
        .collect();
    painter.add(egui::Shape::line(
        load_line,
        Stroke::new(1.5, ink.gamma_multiply(0.8)),
    ));
    let curve: Vec<Pos2> = d
        .times
        .iter()
        .zip(&values)
        .map(|(&t, &v)| Pos2::new(x(t), y(v)))
        .collect();
    painter.add(egui::Shape::line(
        curve,
        Stroke::new(2.5, for_egui::color(p.accent_default)),
    ));
    // The cursor at the moment on show.
    let t = d.times.get(frame).copied().unwrap_or(0.0);
    let v = values.get(frame).copied().unwrap_or(0.0);
    painter.line_segment(
        [Pos2::new(x(t), area.top()), Pos2::new(x(t), area.bottom())],
        Stroke::new(1.0, for_egui::color(p.text_secondary)),
    );
    painter.circle_filled(
        Pos2::new(x(t), y(v)),
        4.5,
        for_egui::color(p.accent_default),
    );
    for (t, label) in [
        (0.0, "0 s".to_owned()),
        (t_end, format!("{} s", short(t_end))),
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
    let name = model.nodes.get(node).map_or("?", |n| n.name.as_str());
    let what = if column == 1 {
        tr("vertical movement (mm)")
    } else {
        tr("horizontal movement (mm)")
    };
    let title = format!("{} {name} · {what}", tr("Node"));
    let remark =
        tr("The grey line is the load, as the movement it would cause if it acted slowly.");
    module_frame::plot_words(&painter, p, response.rect, title, remark);
}

/// How the load changes in time, and how long it is followed.
pub(super) fn setup(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let before = state.setup.clone();
    let lowest = state.modal.as_ref().and_then(|m| match m {
        Ok(found) => found.modes.first().map(|mode| mode.frequency),
        Err(_) => None,
    });
    if let Some(setup) = &mut state.setup {
        module_frame::panel(ui, look, tr("Load in time"), |ui| {
            setup_controls(ui, look, setup, lowest);
        });
    }
    if state.setup != before {
        if let Some(setup) = &mut state.setup {
            setup.clamp();
        }
        state.response = None;
        state.playback.rewind();
        state.playback.playing = true;
        state.ensure_response();
    }
}

/// What the structure does under it, and the node that is followed.
pub(super) fn panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let names: Vec<String> = state
        .solved()
        .map(|(model, _)| model.nodes.iter().map(|n| n.name.clone()).collect())
        .unwrap_or_default();
    let mut node = state.response_node;
    if let Some(Ok(d)) = &state.response {
        results(ui, look, d, &names, &mut node);
    }
    state.response_node = node;
}

fn setup_controls(ui: &mut egui::Ui, look: &Look, setup: &mut Setup, lowest: Option<f64>) {
    let p = &look.palette;
    eng::properties(ui, "st-load", |ui| {
        eng::property(ui, look, tr("Load"), |ui| {
            egui::ComboBox::from_id_salt("vortia_response_kind")
                .selected_text(tr(setup.kind.title()))
                .show_ui(ui, |ui| {
                    for kind in Kind::ALL {
                        if ui
                            .selectable_label(setup.kind == kind, tr(kind.title()))
                            .clicked()
                        {
                            setup.kind = kind;
                        }
                    }
                });
        });
        match setup.kind {
            Kind::Ramp => {
                eng::property(ui, look, tr("Rise time"), |ui| {
                    number(ui, &mut setup.rise, 0.01, " s");
                });
            }
            Kind::Harmonic => {
                eng::property(ui, look, tr("Frequency"), |ui| {
                    number(ui, &mut setup.frequency, 0.01, " Hz");
                });
            }
            Kind::HalfSine | Kind::Rectangular => {
                eng::property(ui, look, tr("Pulse length"), |ui| {
                    number(ui, &mut setup.length, 0.01, " s");
                });
            }
            Kind::Step | Kind::Release => {}
        }
        eng::property(ui, look, tr("Damping"), |ui| {
            scaled(ui, &mut setup.damping, 0.01, 0.1, " %");
        });
        eng::property(ui, look, tr("Time followed"), |ui| {
            number(ui, &mut setup.duration, 0.05, " s");
        });
    });
    if let (Kind::Harmonic, Some(f)) = (setup.kind, lowest) {
        ui.add_space(space::XS);
        ui.add(
            egui::Label::new(
                RichText::new(trf(
                    "The lowest mode is at {} Hz: a force at that frequency makes it resonate.",
                    &[&short(f)],
                ))
                .font(eng::caption())
                .color(for_egui::color(p.text_secondary)),
            )
            .wrap(),
        );
    }
}

fn results(
    ui: &mut egui::Ui,
    look: &Look,
    d: &Dynamic,
    names: &[String],
    node: &mut Option<usize>,
) {
    let name = |i: usize| names.get(i).map_or("?", String::as_str);
    eng::panel_header(ui, look, tr("Response"), |_| {});
    let most = format!("{} mm · {}", short(d.peak.2 * 1e3), name(d.peak.0));
    figure(ui, look, tr("Largest movement"), &most);
    figure(ui, look, tr("At"), &format!("{} s", short(d.peak.1)));
    let times = d
        .amplification
        .map_or("–".to_owned(), |a| format!("× {}", short(a)));
    figure(ui, look, tr("Amplification"), &times);
    figure(ui, look, tr("Modes used"), &d.frequencies.len().to_string());
    let [x, y] = d.mass_captured.map(|m| format!("{} %", short(m * 100.0)));
    figure(ui, look, tr("In these modes along x"), &x);
    figure(ui, look, tr("In these modes along y"), &y);
    if let Some(first) = d.frequencies.first() {
        let first = format!("{} Hz", short(*first));
        figure(ui, look, tr("Lowest frequency"), &first);
    }
    eng::panel_header(ui, look, tr("Follow node"), |_| {});
    ui.spacing_mut().item_spacing.y = 1.0;
    let followed = node.unwrap_or(d.peak.0);
    for (i, n) in names.iter().enumerate() {
        if module_frame::pick(ui, look, n, "", followed == i) {
            *node = Some(i);
        }
    }
    notes(ui, look, &d.notes);
}
