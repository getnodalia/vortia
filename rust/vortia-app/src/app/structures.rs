// SPDX-License-Identifier: GPL-3.0-or-later
//! The Structures page of Home: a beam, frame or truss as text on the left; on the right the
//! structure drawn with its supports and loads, the axial, shear, bending-moment or deflection
//! diagram laid over it, and the reactions and member extremes beneath. Everything is solved
//! again after every keystroke.

use super::structures_cad as cad;
use crate::i18n::{tr, trf};
use crate::structures::{
    FileError, Glyph, Outcome, Pt, Structures, View, axes, diagram_points, glyph, mode_amplitude,
    mode_curve, probe, scale,
};
use crate::structures_edit::{Editor, Event, Selection, Tool, grid_step};
use eframe::egui::{self, Color32, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_struct::{LoadKind, Modal, Model, Solution, examples};

/// The least height of the drawing, however short the window.
const CANVAS_MIN: f32 = 420.0;
/// Empty margin around the drawing, in points.
const MARGIN: f32 = 56.0;

/// Draws the page. Returns whether the person asked to leave it.
///
/// Home keeps its pages to a reading column; a drawing wants the whole window, so the page lays
/// itself out in a child that reaches the right edge of what is visible.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Structures) -> bool {
    super::module_bar::wide(ui, |ui| workspace(ui, look, state))
}

fn workspace(ui: &mut egui::Ui, look: &Look, state: &mut Structures) -> bool {
    let p = &look.palette;
    let mut close = false;
    let mut pick = None;
    let mut new = None;
    close |= super::module_bar::header(
        ui,
        look,
        "chart",
        tr("Structures"),
        tr("Beams, frames, trusses and their diagrams"),
        |ui| {
            egui::ComboBox::from_id_salt("vortia_structure_new")
                .selected_text(tr("New"))
                .width(140.0)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(false, tr("Plane model")).clicked() {
                        new = Some(false);
                    }
                    if ui.selectable_label(false, tr("Space model")).clicked() {
                        new = Some(true);
                    }
                });
            egui::ComboBox::from_id_salt("vortia_structure_examples")
                .selected_text(tr("Examples"))
                .width(220.0)
                .show_ui(ui, |ui| {
                    for e in examples::ALL {
                        if ui.selectable_label(false, tr(e.title)).clicked() {
                            pick = Some(e.id);
                        }
                    }
                    ui.separator();
                    ui.label(
                        RichText::new(tr("Space frames"))
                            .size(font_size::SMALL)
                            .color(for_egui::color(p.text_tertiary)),
                    );
                    for e in examples::SPACE {
                        if ui.selectable_label(false, tr(e.title)).clicked() {
                            pick = Some(e.id);
                        }
                    }
                });
        },
    );
    if let Some(id) = pick {
        state.load_example(id);
    }
    if let Some(space) = new {
        state.new_blank(space);
    }
    ui.add_space(space::SM);
    // The drawing takes the rest of the window: the page is a workspace, not a document.
    let height = super::module_bar::fit_height(ui, CANVAS_MIN, 1400.0);
    let total = ui.available_width();
    let panel_width = (total * 0.32).clamp(300.0, 420.0);
    // The row puts its own spacing on both sides of the gap too.
    let between = space::LG + 2.0 * ui.spacing().item_spacing.x;
    let main_width = (total - panel_width - between).max(360.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(main_width);
            solve_prompt(ui, p, state);
            results(ui, look, state, height);
        });
        ui.add_space(space::LG);
        ui.vertical(|ui| {
            ui.set_width(panel_width);
            side_panel(ui, look, state, panel_width, height);
        });
    });
    close
}

/// A model too big to solve on every keystroke says so beside the drawing, with the button.
fn solve_prompt(ui: &mut egui::Ui, p: &Palette, state: &mut Structures) {
    let nodes = match &state.outcome {
        Outcome::Waiting(m) => m.nodes.len(),
        Outcome::SpaceWaiting(m) => m.nodes.len(),
        _ => return,
    };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(trf(
                "This model has {} nodes: it is solved when you ask, not on every keystroke.",
                &[&nodes],
            ))
            .color(for_egui::color(p.text_secondary)),
        );
        if super::accent_button(ui, p, tr("Solve")).clicked() {
            state.solve_now();
        }
    });
}

/// The column beside the drawing: the model as text, or what came of solving it.
fn side_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures, width: f32, height: f32) {
    let body = (height - 8.0).max(240.0);
    egui::ScrollArea::vertical()
        .id_salt("vortia_structure_panel")
        .max_height(body)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if state.editor.on && !state.is_space() && state.draft.is_some() {
                cad::inspector(ui, look, state);
                ui.add_space(space::SM);
            }
            super::structures_build::section(ui, look, state);
            ui.add_space(space::SM);
            if state.is_space() && state.space_view == crate::space3d::SpaceView::Modes {
                super::structures_3d_dynamics::modes_panel(ui, look, state);
            } else if state.is_space() && state.space_view == crate::space3d::SpaceView::Seismic {
                super::structures_3d_dynamics::quake_panel(ui, look, state);
            } else if let Some((model, solution)) = state.solved_space() {
                super::structures_3d::tables(ui, look, model, solution);
            } else if state.view == View::Modes && !state.is_space() {
                if let Some(Ok(modal)) = &state.modal {
                    mode_tables(ui, look, modal, state.mode);
                }
            } else if state.view == View::Buckling && !state.is_space() {
                buckling_tables(ui, look, state);
            } else if state.view == View::Response && !state.is_space() {
                super::structures_response::panel(ui, look, state);
            } else if state.view == View::Seismic && !state.is_space() {
                super::structures_seismic::panel(ui, look, state);
            } else if let Some((model, solution)) = state.solved() {
                tables(ui, look, model, solution);
            } else {
                ui.label(
                    RichText::new(nothing_to_draw(state))
                        .color(for_egui::color(look.palette.text_secondary)),
                );
            }
            ui.add_space(space::MD);
            let broken = matches!(&state.outcome, Outcome::Failed(why) if !why.is_empty());
            super::module_bar::section_with(ui, look, "st-model", tr("Model"), broken, |ui| {
                editor(ui, look, state, width - 36.0)
            });
        });
}

fn editor(ui: &mut egui::Ui, look: &Look, state: &mut Structures, width: f32) {
    let p = &look.palette;
    // The fields of NDL are pills; a block of text wants a gentler corner and some air.
    let edit = ui
        .scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            for state in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
                &mut widgets.open,
            ] {
                state.corner_radius = egui::CornerRadius::same(10);
            }
            ui.visuals_mut().selection.stroke.width = 1.5;
            ui.add(
                egui::TextEdit::multiline(&mut state.text)
                    .code_editor()
                    .desired_rows(18)
                    .desired_width(width)
                    .margin(egui::Margin::same(10))
                    .lock_focus(true),
            )
        })
        .inner;
    if edit.changed() {
        state.notice = None;
        state.edited();
    }
    ui.add_space(space::SM);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.file)
                .hint_text(tr("A .vstruct, .bdf or .inp file"))
                .desired_width((width - 150.0).max(80.0)),
        );
        if ui.button(tr("Open")).clicked() {
            let path = std::path::PathBuf::from(state.file.trim());
            state.notice = state.open_file(&path).err().map(|e| file_message(&e));
        }
        if ui.button(tr("Save")).clicked() {
            state.notice = match state.save_file() {
                Ok(()) => None,
                Err(e) => Some(file_message(&e)),
            };
        }
    });
    if let Some(notice) = &state.notice {
        ui.add(
            egui::Label::new(
                RichText::new(crate::engine_es::message(notice))
                    .color(for_egui::color(p.status_danger_fg)),
            )
            .wrap(),
        );
    }
    ui.add_space(space::SM);
    match &state.outcome {
        Outcome::Failed(message) if !message.is_empty() => {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::engine_es::message(message))
                        .color(for_egui::color(p.status_danger_fg)),
                )
                .wrap(),
            );
        }
        Outcome::Waiting(_) | Outcome::SpaceWaiting(_) => {
            let nodes = match &state.outcome {
                Outcome::Waiting(m) => m.nodes.len(),
                Outcome::SpaceWaiting(m) => m.nodes.len(),
                _ => 0,
            };
            ui.add(
                egui::Label::new(
                    RichText::new(crate::i18n::trf(
                        "This model has {} nodes: it is solved when you ask, not on every keystroke.",
                        &[&nodes],
                    ))
                    .color(for_egui::color(p.text_secondary)),
                )
                .wrap(),
            );
            if super::accent_button(ui, p, tr("Solve")).clicked() {
                state.solve_now();
            }
        }
        _ => {}
    }
    ui.add_space(space::SM);
    let hint = if state.is_space() {
        tr(
            "A space frame starts with the line space. Nodes take x y z with y up; members may be rolled about their axis. Loads are in kN, kN/m and kN·m, along the global axes when a load says global.",
        )
    } else {
        tr(
            "One statement per line: node, member, support, load, section, material, mass. Units are kN, m, GPa, MPa, mm and kg. Member loads follow the member: a downward load on a beam drawn left to right is negative.",
        )
    };
    ui.add(
        egui::Label::new(
            RichText::new(hint)
                .size(font_size::SMALL)
                .color(for_egui::color(p.text_tertiary)),
        )
        .wrap(),
    );
}

/// The sentence for a file that would not open or save.
pub(crate) fn file_message(error: &FileError) -> String {
    match error {
        FileError::Unreadable(path, why) | FileError::Unwritable(path, why) => {
            format!("{path}: {why}")
        }
        FileError::TooLarge(path) => trf("{} is larger than 4 MB: it is not a structure", &[path]),
        FileError::NotText(path) => trf("{} is not text", &[path]),
        FileError::NoName => tr("Say which file to save to.").to_owned(),
        FileError::Foreign(path, why) => format!("{path}: {}", crate::engine_es::message(why)),
    }
}

fn results(ui: &mut egui::Ui, look: &Look, state: &mut Structures, height: f32) {
    let p = &look.palette;
    let top = ui.cursor().top();
    if state.is_space() {
        super::structures_3d::results(ui, look, state, height);
        return;
    }
    ui.horizontal_wrapped(|ui| {
        let items: Vec<(View, &str)> = View::ALL.iter().map(|&v| (v, tr(v.title()))).collect();
        super::module_bar::tabs(ui, look, &items, &mut state.view);
        if state.draft.is_some() {
            ui.separator();
            cad::edit_toggle(ui, state);
            let second = state.second_order;
            if ui.selectable_label(second, tr("Second order")).clicked() {
                state.set_second_order(!second);
            }
        }
    });
    let editing = state.editor.on
        && state.draft.is_some()
        && !matches!(
            state.view,
            View::Modes | View::Buckling | View::Response | View::Seismic
        );
    if editing {
        if cad::has_options(state.editor.tool, false) {
            cad::options(ui, look, state, false);
        } else {
            // The strip keeps its height so the drawing does not jump between tools.
            ui.allocate_space(egui::vec2(0.0, cad::OPTIONS_HEIGHT));
        }
    }
    ui.add_space(space::SM);
    let rest = (height - (ui.cursor().top() - top)).max(300.0);
    let view = state.view;
    if view == View::Modes {
        state.ensure_modes();
        modes_view(ui, look, state, rest);
        return;
    }
    if view == View::Buckling {
        state.ensure_buckling();
        buckling_view(ui, look, state, rest);
        return;
    }
    if view == View::Response {
        super::structures_response::show(ui, look, state, rest);
        return;
    }
    if view == View::Seismic {
        super::structures_seismic::show(ui, look, state, rest);
        return;
    }
    let drawing = if editing { rest - 36.0 } else { rest };
    let out = ui
        .horizontal_top(|ui| {
            if editing {
                cad::palette(ui, look, state, false, drawing);
            }
            let note = match (&state.outcome, &state.notice) {
                (_, Some(notice)) if state.editor.on => Some(crate::engine_es::message(notice)),
                (Outcome::Failed(why), _) if !why.is_empty() => {
                    Some(crate::engine_es::message(why))
                }
                _ => None,
            };
            match (state.solved(), &state.draft) {
                (Some((model, solution)), _) => Some(canvas(
                    ui,
                    p,
                    model,
                    Some(solution),
                    view,
                    drawing,
                    &state.editor,
                    note.filter(|_| state.editor.on),
                )),
                (None, Some(model)) => Some(canvas(
                    ui,
                    p,
                    model,
                    None,
                    view,
                    drawing,
                    &state.editor,
                    note,
                )),
                (None, None) => None,
            }
        })
        .inner;
    if editing {
        cad::status(ui, look, state, false);
    }
    let Some(out) = out else {
        placeholder(ui, p, nothing_to_draw(state), rest);
        return;
    };
    state.editor.cursor = out.cursor;
    for event in out.events {
        state.edit_event(event, out.reach, out.step);
        match event {
            // A grabbed node keeps the drawing's frame still until it is let go.
            Event::Press { .. } if state.editor.dragging.is_some() => {
                state.editor.bounds = Some(out.bounds);
            }
            Event::Release | Event::Cancel => state.editor.bounds = None,
            _ => {}
        }
    }
}

/// Why there is nothing to draw: what the engine said about the text, or that it is not one yet.
pub(super) fn nothing_to_draw(state: &Structures) -> String {
    match &state.outcome {
        Outcome::Failed(why) if !why.is_empty() => crate::engine_es::message(why),
        _ => tr("Nothing to draw yet: the model is not a structure.").to_owned(),
    }
}

/// A sunken panel the size of the drawing with a sentence in it, for when there is nothing to draw.
pub(super) fn placeholder(ui: &mut egui::Ui, p: &Palette, text: String, height: f32) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(320.0), height),
        egui::Sense::hover(),
    );
    ui.painter()
        .rect_filled(rect, 12.0, for_egui::color(p.surface_sunken));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::proportional(font_size::BODY),
        for_egui::color(p.text_secondary),
    );
}

// --- the modes -------------------------------------------------------------------------------

/// The frames in one swing of a mode: a picture of the motion, not its pace.
const SWING_FRAMES: usize = 60;
/// The frame where the shape is at its largest.
pub(crate) const SWING_PEAK: usize = SWING_FRAMES / 4;

/// The modes view: which mode, and the structure swinging in it.
fn modes_view(ui: &mut egui::Ui, look: &Look, state: &mut Structures, height: f32) {
    let p = &look.palette;
    let mut mode = state.mode;
    let mut swing = state.swing.clone();
    match (state.solved(), &state.modal) {
        (Some((model, _)), Some(Ok(modal))) => {
            ui.horizontal_wrapped(|ui| {
                for (i, m) in modal.modes.iter().enumerate() {
                    let text = format!("{} · {} Hz", m.number, short(m.frequency));
                    if ui.selectable_label(mode == i, text).clicked() {
                        mode = i;
                    }
                }
            });
            ui.add_space(space::SM);
            let dt = ui.input(|i| i.stable_dt);
            swing.tick(dt, SWING_FRAMES);
            let phase = (swing.frame as f64 / SWING_FRAMES as f64) * std::f64::consts::TAU;
            let shown = modal.modes.get(mode).map(|m| {
                let title = format!(
                    "{} {} · {} Hz · {} s",
                    tr("Mode"),
                    m.number,
                    short(m.frequency),
                    short(m.period)
                );
                (&m.shape[..], title)
            });
            canvas_shape(ui, p, model, shown, phase.sin(), height - 112.0);
            ui.add_space(space::SM);
            let degrees = format!("{}°", swing.frame * 360 / SWING_FRAMES);
            crate::player::bar(ui, p, &mut swing, SWING_FRAMES, &degrees);
        }
        (Some(_), Some(Err(why))) => {
            placeholder(ui, p, crate::engine_es::message(why), height);
        }
        _ => placeholder(ui, p, nothing_to_draw(state), height),
    }
    state.mode = mode;
    state.swing = swing;
}

/// The Buckling view: the load factors as pills and the buckled shape swinging over the structure.
fn buckling_view(ui: &mut egui::Ui, look: &Look, state: &mut Structures, height: f32) {
    let p = &look.palette;
    let mut mode = state.buckling_mode;
    let mut swing = state.swing.clone();
    match (state.solved(), &state.buckling) {
        (Some((model, _)), Some(Ok(found))) if !found.modes.is_empty() => {
            ui.horizontal_wrapped(|ui| {
                for (i, m) in found.modes.iter().enumerate() {
                    let text = format!("{} · λ {}", m.number, short(m.factor));
                    if ui.selectable_label(mode == i, text).clicked() {
                        mode = i;
                    }
                }
            });
            ui.add_space(space::SM);
            let dt = ui.input(|i| i.stable_dt);
            swing.tick(dt, SWING_FRAMES);
            let phase = (swing.frame as f64 / SWING_FRAMES as f64) * std::f64::consts::TAU;
            let shown = found.modes.get(mode).map(|m| {
                let title = format!(
                    "{} {} · {} {}",
                    tr("Buckling mode"),
                    m.number,
                    tr("load factor"),
                    short(m.factor)
                );
                (&m.shape[..], title)
            });
            canvas_shape(ui, p, model, shown, phase.sin(), height - 112.0);
            ui.add_space(space::SM);
            let degrees = format!("{}°", swing.frame * 360 / SWING_FRAMES);
            crate::player::bar(ui, p, &mut swing, SWING_FRAMES, &degrees);
        }
        (Some(_), Some(Ok(found))) => {
            let why = found.notes.first().cloned().unwrap_or_default();
            placeholder(ui, p, crate::engine_es::message(&why), height);
        }
        (Some(_), Some(Err(why))) => {
            placeholder(ui, p, crate::engine_es::message(why), height);
        }
        _ => placeholder(ui, p, nothing_to_draw(state), height),
    }
    state.buckling_mode = mode;
    state.swing = swing;
}

/// The load factors, what every member carries and what the second-order solution adds.
fn buckling_tables(ui: &mut egui::Ui, look: &Look, state: &Structures) {
    let p = &look.palette;
    let (Some((model, _)), Some(Ok(found))) = (state.solved(), &state.buckling) else {
        return;
    };
    super::module_bar::section(ui, look, "st-buckling", tr("Buckling load factors"), |ui| {
        egui::Grid::new("vortia_structure_buckling")
            .num_columns(3)
            .spacing([28.0, 2.0])
            .show(ui, |ui| {
                for head in ["Mode", "Load factor", "Critical load (%)"] {
                    heading(ui, p, head);
                }
                ui.end_row();
                for (i, m) in found.modes.iter().enumerate() {
                    let name = RichText::new(m.number.to_string()).font(eng::value_font());
                    ui.label(if i == state.buckling_mode {
                        name.color(for_egui::color(p.accent_default)).strong()
                    } else {
                        name
                    });
                    number(ui, format!("{:.4}", m.factor));
                    number(ui, format!("{:.0}", 100.0 * m.factor));
                    ui.end_row();
                }
            });
    });
    super::module_bar::section(ui, look, "st-buckling-members", tr("Members"), |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("vortia_structure_buckling_members")
            .show(ui, |ui| {
                egui::Grid::new("vortia_structure_buckling_axial")
                    .num_columns(3)
                    .spacing([28.0, 2.0])
                    .show(ui, |ui| {
                        for head in ["Member", "Axial force (kN)", "Euler load (kN)"] {
                            heading(ui, p, head);
                        }
                        ui.end_row();
                        for (m, r) in model.members.iter().zip(&found.members) {
                            number(ui, m.name.clone());
                            number(ui, short(r.axial / 1e3));
                            number(ui, r.euler.map_or_else(|| "-".into(), |e| short(e / 1e3)));
                            ui.end_row();
                        }
                    });
            });
    });
    ui.add_space(space::SM);
    for note in &found.notes {
        ui.add(
            egui::Label::new(
                RichText::new(crate::engine_es::message(note))
                    .size(font_size::SMALL)
                    .color(for_egui::color(p.text_secondary)),
            )
            .wrap(),
        );
    }
    ui.add(
        egui::Label::new(
            RichText::new(tr(
                "The loads of the model times the load factor buckle the structure. A load factor under 10 means the second-order effects matter; the Second order switch shows them.",
            ))
            .size(font_size::SMALL)
            .color(for_egui::color(p.text_tertiary)),
        )
        .wrap(),
    );
}

/// The structure in one shape (a natural mode or a buckled one): the undeformed line faint,
/// the shape swinging over it, with `title` in the corner.
fn canvas_shape(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    shape: Option<(&[[f64; 3]], String)>,
    swing: f64,
    height: f32,
) {
    let width = ui.available_width().max(320.0);
    let (response, painter) = ui.allocate_painter(Vec2::new(width, height), egui::Sense::hover());
    painter.rect_filled(response.rect, 12.0, for_egui::color(p.surface_sunken));
    let Some((shape, title)) = shape else {
        return;
    };
    let amplitude = mode_amplitude(model);
    // The box leaves room for the shape at both ends of its swing.
    let mut cloud: Vec<Pt> = model.nodes.iter().map(|n| [n.x, n.y]).collect();
    for i in 0..model.members.len() {
        for sign in [1.0, -1.0] {
            cloud.extend(mode_curve(model, shape, i, amplitude * sign, 24));
        }
    }
    let fit = Fit::new(response.rect, cloud.into_iter());
    let faint = Stroke::new(1.5, for_egui::color(p.text_tertiary).gamma_multiply(0.7));
    let line = Stroke::new(3.5, for_egui::color(p.accent_default));
    for i in 0..model.members.len() {
        let at_rest: Vec<Pos2> = mode_curve(model, shape, i, 0.0, 2)
            .into_iter()
            .map(|q| fit.to_screen(q))
            .collect();
        painter.add(egui::Shape::line(at_rest, faint));
        let bent: Vec<Pos2> = mode_curve(model, shape, i, amplitude * swing, 24)
            .into_iter()
            .map(|q| fit.to_screen(q))
            .collect();
        painter.add(egui::Shape::line(bent, line));
    }
    for (n, d) in model.nodes.iter().zip(shape) {
        let moved = [
            n.x + d[0] * amplitude * swing,
            n.y + d[1] * amplitude * swing,
        ];
        painter.circle_filled(fit.to_screen(moved), 3.5, for_egui::color(p.accent_default));
    }
    draw_supports(&painter, p, model, &fit);
    painter.text(
        response.rect.left_top() + Vec2::new(14.0, 12.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::proportional(font_size::SMALL),
        for_egui::color(p.text_secondary),
    );
}

/// The frequencies and the share of the mass each mode moves.
fn mode_tables(ui: &mut egui::Ui, look: &Look, modal: &Modal, selected: usize) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "st-modes", tr("Natural modes"), |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("vortia_structure_modes_scroll")
            .show(ui, |ui| {
                egui::Grid::new("vortia_structure_modes")
                    .num_columns(6)
                    .spacing([28.0, 2.0])
                    .show(ui, |ui| {
                        for head in [
                            "Mode",
                            "Frequency (Hz)",
                            "Period (s)",
                            "ω (rad/s)",
                            "Mass x (%)",
                            "Mass y (%)",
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
                            number(ui, format!("{:.1}", m.mass_ratio[0] * 100.0));
                            number(ui, format!("{:.1}", m.mass_ratio[1] * 100.0));
                            ui.end_row();
                        }
                    });
            });
    });
    ui.add_space(space::SM);
    ui.add(
        egui::Label::new(
            RichText::new(crate::i18n::trf(
                "Mass of the structure: {} kg. These modes move {} % of it horizontally and {} % vertically.",
                &[
                    &short(modal.total_mass),
                    &format!("{:.0}", modal.cumulative[0] * 100.0),
                    &format!("{:.0}", modal.cumulative[1] * 100.0),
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
            .size(font_size::SMALL)
            .color(for_egui::color(p.text_tertiary)),
        )
        .wrap(),
    );
    for note in &modal.notes {
        ui.add(
            egui::Label::new(
                RichText::new(crate::engine_es::message(note))
                    .color(for_egui::color(p.status_info_fg)),
            )
            .wrap(),
        );
    }
}

// --- the drawing -----------------------------------------------------------------------------

/// World ↔ screen: the structure fitted to the drawing's rectangle, y up.
pub(super) struct Fit {
    rect: egui::Rect,
    lo: Pt,
    scale: f64,
    offset: Vec2,
}

impl Fit {
    pub(super) fn new(rect: egui::Rect, points: impl Iterator<Item = Pt>) -> Self {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in points {
            lo = [lo[0].min(q[0]), lo[1].min(q[1])];
            hi = [hi[0].max(q[0]), hi[1].max(q[1])];
        }
        if lo[0] > hi[0] {
            lo = [0.0; 2];
            hi = [1.0; 2];
        }
        let w = (hi[0] - lo[0]).max(1e-9);
        let h = (hi[1] - lo[1]).max(1e-9);
        let avail = Vec2::new(rect.width() - 2.0 * MARGIN, rect.height() - 2.0 * MARGIN);
        let s = (f64::from(avail.x.max(40.0)) / w).min(f64::from(avail.y.max(40.0)) / h);
        // Centre the drawing in what is left over.
        let used = Vec2::new((w * s) as f32, (h * s) as f32);
        let offset = Vec2::new(
            (rect.width() - used.x) / 2.0,
            (rect.height() - used.y) / 2.0,
        );
        Self {
            rect,
            lo,
            scale: s,
            offset,
        }
    }

    pub(super) fn to_screen(&self, q: Pt) -> Pos2 {
        let x = (q[0] - self.lo[0]) * self.scale;
        let y = (q[1] - self.lo[1]) * self.scale;
        let height = self.rect.height() - 2.0 * self.offset.y;
        Pos2::new(
            self.rect.left() + self.offset.x + x as f32,
            self.rect.top() + self.offset.y + height - y as f32,
        )
    }

    fn to_world(&self, at: Pos2) -> Pt {
        let height = self.rect.height() - 2.0 * self.offset.y;
        let x = f64::from(at.x - self.rect.left() - self.offset.x) / self.scale + self.lo[0];
        let y =
            f64::from(self.rect.top() + self.offset.y + height - at.y) / self.scale + self.lo[1];
        [x, y]
    }
}

/// What the drawing hands back: the pointer events to apply, and what it needs to apply them.
struct CanvasOut {
    events: Vec<Event>,
    /// How close the pointer must be to pick a node or member (m).
    reach: f64,
    /// The grid to snap to (m), or 0 when Shift is held.
    step: f64,
    /// The box the drawing was fitted to this frame.
    bounds: [Pt; 2],
    /// The pointer over the drawing, snapped, in the structure's coordinates (m).
    cursor: Option<Pt>,
}

#[allow(clippy::too_many_arguments)]
fn canvas(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    solution: Option<&Solution>,
    view: View,
    height: f32,
    editor: &Editor,
    note: Option<String>,
) -> CanvasOut {
    let width = ui.available_width().max(320.0);
    let sense = if editor.on {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (response, painter) = ui.allocate_painter(Vec2::new(width, height), sense);
    painter.rect_filled(response.rect, 12.0, for_egui::color(p.surface_sunken));
    let painter = painter.with_clip_rect(response.rect);

    // Without a solution (a structure still being drawn) only the structure itself is drawn.
    let diagrams = solution.filter(|_| view != View::Loads);
    let k = solution.map_or(1.0, |s| scale(view, model, s));
    let curves: Vec<Vec<Pt>> = match diagrams {
        None => Vec::new(),
        Some(solution) => (0..model.members.len())
            .map(|i| {
                // A truss bar carries one force along its length: it is drawn as a coloured bar
                // with its value, not as a diagram.
                if is_bar(model, i) && view != View::Deflection {
                    Vec::new()
                } else {
                    diagram_points(model, solution, i, view, k)
                }
            })
            .collect(),
    };
    // The loads stand out of the structure too, so the box has to leave room for them.
    let reach = crate::structures::extent(model) * 0.12;
    let mut cloud: Vec<Pt> = model.nodes.iter().map(|n| [n.x, n.y]).collect();
    for n in &model.nodes {
        cloud.push([n.x, n.y - reach]);
        cloud.push([n.x, n.y + reach]);
        cloud.push([n.x - reach, n.y]);
    }
    cloud.extend(curves.iter().flatten().copied());
    // A node being dragged must not make the drawing rescale under the pointer.
    if let Some(frozen) = editor.bounds.filter(|_| editor.dragging.is_some()) {
        cloud.extend(frozen);
    }
    let bounds = cloud_bounds(&cloud);
    let fit = Fit::new(response.rect, cloud.into_iter());
    let step = grid_step(crate::structures::extent(model));

    if editor.on && editor.grid {
        draw_grid(&painter, p, &fit, step);
    }
    draw_members(&painter, p, model, &fit);
    match (diagrams, solution) {
        (Some(solution), _) => {
            for (i, curve) in curves.iter().enumerate() {
                if curve.is_empty() {
                    if view == View::Axial {
                        draw_bar(&painter, p, model, solution, &fit, i);
                    }
                    continue;
                }
                draw_diagram(&painter, p, model, solution, &fit, i, curve, view, k);
            }
        }
        _ => draw_loads(&painter, p, model, &fit),
    }
    draw_supports(&painter, p, model, &fit);
    draw_names(&painter, p, model, &fit);
    if solution.is_some() && view != View::Loads {
        let scale_text = if view == View::Deflection {
            format!("×{}", short(k))
        } else {
            tr(view.unit()).to_owned()
        };
        painter.text(
            response.rect.left_top() + Vec2::new(14.0, 12.0),
            egui::Align2::LEFT_TOP,
            format!("{} ({})", tr(view.title()), scale_text),
            egui::FontId::proportional(font_size::SMALL),
            for_egui::color(p.text_secondary),
        );
    }
    if let Some(note) = note {
        banner(&painter, p, response.rect, &note);
    }

    let mut out = CanvasOut {
        events: Vec::new(),
        reach: 14.0 / fit.scale,
        step: if editor.snap { step } else { 0.0 },
        bounds,
        cursor: None,
    };
    match (editor.on, solution) {
        (true, _) => {
            edit_overlay(ui, &response, &painter, p, model, &fit, editor, &mut out);
        }
        (false, Some(solution)) => hover(ui, &response, &painter, p, model, solution, &fit),
        (false, None) => {}
    }
    out
}

fn cloud_bounds(points: &[Pt]) -> [Pt; 2] {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for q in points {
        lo = [lo[0].min(q[0]), lo[1].min(q[1])];
        hi = [hi[0].max(q[0]), hi[1].max(q[1])];
    }
    [lo, hi]
}

/// What is wrong with the structure, along the bottom of the drawing.
pub(super) fn banner(painter: &egui::Painter, p: &Palette, rect: egui::Rect, note: &str) {
    let galley = painter.layout(
        note.to_owned(),
        egui::FontId::proportional(font_size::SMALL),
        for_egui::color(p.status_warning_fg),
        rect.width() - 48.0,
    );
    let size = galley.size() + Vec2::new(20.0, 12.0);
    let at = egui::Rect::from_min_size(
        Pos2::new(
            rect.center().x - size.x / 2.0,
            rect.bottom() - size.y - 36.0,
        ),
        size,
    );
    painter.rect_filled(at, 8.0, for_egui::color(p.surface_panel));
    painter.galley(
        at.min + Vec2::new(10.0, 6.0),
        galley,
        for_egui::color(p.status_warning_fg),
    );
}

/// Faint dots on the grid the nodes snap to.
fn draw_grid(painter: &egui::Painter, p: &Palette, fit: &Fit, step: f64) {
    let lo = fit.to_world(fit.rect.left_bottom());
    let hi = fit.to_world(fit.rect.right_top());
    let (nx, ny) = (
        ((hi[0] - lo[0]) / step).ceil(),
        ((hi[1] - lo[1]) / step).ceil(),
    );
    if !(nx.is_finite() && ny.is_finite()) || nx * ny > 6000.0 {
        return;
    }
    let colour = for_egui::color(p.text_tertiary).gamma_multiply(0.35);
    let (mut x, y0) = ((lo[0] / step).floor() * step, (lo[1] / step).floor() * step);
    while x <= hi[0] {
        let mut y = y0;
        while y <= hi[1] {
            painter.circle_filled(fit.to_screen([x, y]), 1.2, colour);
            y += step;
        }
        x += step;
    }
}

/// The pointer in edit mode: what it would pick, the member being drawn, and the events it makes.
#[allow(clippy::too_many_arguments)]
fn edit_overlay(
    ui: &egui::Ui,
    response: &egui::Response,
    painter: &egui::Painter,
    p: &Palette,
    model: &Model,
    fit: &Fit,
    editor: &Editor,
    out: &mut CanvasOut,
) {
    let accent = for_egui::color(p.accent_default);
    let (shift, escape) = ui.input(|i| (i.modifiers.shift, i.key_pressed(egui::Key::Escape)));
    if shift {
        out.step = 0.0;
    }
    if escape {
        out.events.push(Event::Cancel);
    }
    if let Some(n) = editor.from.and_then(|i| model.nodes.get(i)) {
        painter.circle_stroke(fit.to_screen([n.x, n.y]), 9.0, Stroke::new(2.0, accent));
    }
    match editor.selection {
        Some(Selection::Node(i)) => {
            if let Some(n) = model.nodes.get(i) {
                painter.circle_stroke(fit.to_screen([n.x, n.y]), 10.0, Stroke::new(2.5, accent));
            }
        }
        Some(Selection::Member(i)) => {
            if let Some((a, b)) = model
                .members
                .get(i)
                .and_then(|m| Some((model.nodes.get(m.start)?, model.nodes.get(m.end)?)))
            {
                painter.line_segment(
                    [fit.to_screen([a.x, a.y]), fit.to_screen([b.x, b.y])],
                    Stroke::new(7.0, accent.gamma_multiply(0.35)),
                );
            }
        }
        None => {}
    }
    let Some(pointer) = response.hover_pos().or(response.interact_pointer_pos()) else {
        return;
    };
    let world = fit.to_world(pointer);
    let at = [
        crate::structures_edit::snap(world[0], out.step),
        crate::structures_edit::snap(world[1], out.step),
    ];
    out.cursor = Some(at);
    let node = model.nodes.get(
        model
            .nearest_node(world[0], world[1], out.reach)
            .unwrap_or(usize::MAX),
    );
    let member = model.nearest_member(world[0], world[1], out.reach);
    let wants_member = matches!(
        editor.tool,
        Tool::Load | Tool::Erase | Tool::Hinge | Tool::Select
    );
    let grabs_node = !matches!(editor.tool, Tool::Node | Tool::Hinge);
    let ring = |n: &vortia_struct::Node, colour: Color32| {
        painter.circle_stroke(fit.to_screen([n.x, n.y]), 9.0, Stroke::new(2.0, colour));
    };
    match (node, member) {
        (Some(n), _) if grabs_node => ring(n, accent),
        (None, Some(i)) if wants_member => {
            if let Some((a, b)) = model
                .members
                .get(i)
                .and_then(|m| Some((model.nodes.get(m.start)?, model.nodes.get(m.end)?)))
            {
                painter.line_segment(
                    [fit.to_screen([a.x, a.y]), fit.to_screen([b.x, b.y])],
                    Stroke::new(5.0, accent.gamma_multiply(0.45)),
                );
            }
        }
        _ => {
            if matches!(editor.tool, Tool::Node | Tool::Member) {
                // Where a node would go.
                painter.circle_stroke(
                    fit.to_screen(at),
                    5.0,
                    Stroke::new(1.5, accent.gamma_multiply(0.8)),
                );
            }
        }
    }
    if let (Tool::Member, Some(from)) = (editor.tool, editor.from.and_then(|i| model.nodes.get(i)))
    {
        let to = node.map_or(at, |n| [n.x, n.y]);
        painter.line_segment(
            [fit.to_screen([from.x, from.y]), fit.to_screen(to)],
            Stroke::new(2.0, accent.gamma_multiply(0.7)),
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(match editor.tool {
            Tool::Move | Tool::Select if node.is_some() => egui::CursorIcon::Grab,
            Tool::Move | Tool::Select => egui::CursorIcon::Default,
            Tool::Erase => egui::CursorIcon::NotAllowed,
            _ => egui::CursorIcon::Crosshair,
        });
    }
    let (pressed, down, released) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.primary_released(),
        )
    });
    if pressed && response.hovered() {
        out.events.push(Event::Press {
            x: world[0],
            y: world[1],
        });
    } else if down && editor.dragging.is_some() {
        out.events.push(Event::Drag {
            x: world[0],
            y: world[1],
        });
    }
    if released && editor.dragging.is_some() {
        out.events.push(Event::Release);
    }
}

fn draw_members(painter: &egui::Painter, p: &Palette, model: &Model, fit: &Fit) {
    let stroke = Stroke::new(3.5, for_egui::color(p.text_secondary));
    for m in &model.members {
        let (Some(a), Some(b)) = (model.nodes.get(m.start), model.nodes.get(m.end)) else {
            continue;
        };
        let (pa, pb) = (fit.to_screen([a.x, a.y]), fit.to_screen([b.x, b.y]));
        painter.line_segment([pa, pb], stroke);
        // A hinge is a small open circle just inside the end that is released.
        let toward = |from: Pos2, to: Pos2| {
            let d = to - from;
            let n = d.length().max(1.0);
            from + d / n * 7.0
        };
        let ring = Stroke::new(1.5, for_egui::color(p.text_primary));
        let fill = for_egui::color(p.surface_sunken);
        if m.release_start {
            painter.circle(toward(pa, pb), 4.5, fill, ring);
        }
        if m.release_end {
            painter.circle(toward(pb, pa), 4.5, fill, ring);
        }
    }
    for n in &model.nodes {
        painter.circle_filled(
            fit.to_screen([n.x, n.y]),
            3.0,
            for_egui::color(p.text_primary),
        );
    }
}

fn draw_names(painter: &egui::Painter, p: &Palette, model: &Model, fit: &Fit) {
    if model.nodes.len() > 40 {
        return;
    }
    for n in &model.nodes {
        painter.text(
            fit.to_screen([n.x, n.y]) + Vec2::new(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            &n.name,
            egui::FontId::proportional(font_size::SMALL),
            for_egui::color(p.text_tertiary),
        );
    }
}

/// How many points of a diagram to fill: a station every few pixels is plenty.
fn stride(len: usize, members: usize) -> usize {
    let target = if members > 20 { 60 } else { 160 };
    (len / target).max(1)
}

#[allow(clippy::too_many_arguments)]
fn draw_diagram(
    painter: &egui::Painter,
    p: &Palette,
    model: &Model,
    solution: &Solution,
    fit: &Fit,
    member: usize,
    curve: &[Pt],
    view: View,
    k: f64,
) {
    let Some(m) = model.members.get(member) else {
        return;
    };
    let Some(a) = model.nodes.get(m.start) else {
        return;
    };
    let Some(r) = solution.members.get(member) else {
        return;
    };
    let (ex, _) = axes(r.angle);
    let positive = for_egui::color(p.status_info_fg);
    let negative = for_egui::color(p.status_danger_fg);
    let line = Stroke::new(2.0, for_egui::color(p.accent_default));
    let step = stride(curve.len(), model.members.len());

    if view != View::Deflection {
        // The diagram is filled down to the member, in one colour per sign.
        let base = |i: usize| {
            let s = r.diagram.x.get(i).copied().unwrap_or(0.0);
            fit.to_screen([a.x + ex[0] * s, a.y + ex[1] * s])
        };
        let sign_of = |i: usize| -> f64 {
            let q = curve.get(i).copied().unwrap_or([0.0; 2]);
            let s = r.diagram.x.get(i).copied().unwrap_or(0.0);
            let b = [a.x + ex[0] * s, a.y + ex[1] * s];
            // Which side of the member the curve is on, whatever the member's direction.
            let side = (q[0] - b[0]) * -ex[1] + (q[1] - b[1]) * ex[0];
            if view == View::Moment { -side } else { side }
        };
        let mut mesh = egui::epaint::Mesh::default();
        let mut i = 0;
        while i < curve.len() {
            let j = (i + step).min(curve.len().saturating_sub(1));
            if j <= i {
                break;
            }
            let mean = (sign_of(i) + sign_of(j)) / 2.0;
            let colour = if mean >= 0.0 { positive } else { negative }.gamma_multiply(0.28);
            let corners = [
                base(i),
                base(j),
                fit.to_screen(curve.get(j).copied().unwrap_or([0.0; 2])),
                fit.to_screen(curve.get(i).copied().unwrap_or([0.0; 2])),
            ];
            let at = u32::try_from(mesh.vertices.len()).unwrap_or(0);
            for c in corners {
                mesh.colored_vertex(c, colour);
            }
            mesh.add_triangle(at, at + 1, at + 2);
            mesh.add_triangle(at, at + 2, at + 3);
            i = j;
        }
        painter.add(egui::Shape::mesh(mesh));
    }
    let points: Vec<Pos2> = curve
        .iter()
        .step_by(step)
        .map(|q| fit.to_screen(*q))
        .collect();
    painter.add(egui::Shape::line(points, line));
    if let Some(last) = curve.last() {
        // The last station is always on the curve, whatever the stride.
        let _ = last;
    }
    peak_label(painter, p, fit, r, view, k, curve);
}

/// Whether member `i` is a truss bar.
fn is_bar(model: &Model, i: usize) -> bool {
    model
        .members
        .get(i)
        .is_some_and(|m| m.kind == vortia_struct::Kind::Truss)
}

/// A truss bar in the axial view: blue in tension, red in compression, thicker the more it
/// carries, with its force written at the middle.
fn draw_bar(
    painter: &egui::Painter,
    p: &Palette,
    model: &Model,
    solution: &Solution,
    fit: &Fit,
    member: usize,
) {
    let (Some(m), Some(r)) = (model.members.get(member), solution.members.get(member)) else {
        return;
    };
    let (Some(a), Some(b)) = (model.nodes.get(m.start), model.nodes.get(m.end)) else {
        return;
    };
    let force = r
        .diagram
        .n
        .iter()
        .copied()
        .fold(0.0_f64, |acc, v| if v.abs() > acc.abs() { v } else { acc });
    let biggest = crate::structures::largest(View::Axial, solution).max(1e-9);
    let width = 2.0 + 6.0 * (force.abs() / biggest) as f32;
    let colour = if force.abs() < 1e-6 {
        for_egui::color(p.text_tertiary)
    } else if force > 0.0 {
        for_egui::color(p.status_info_fg)
    } else {
        for_egui::color(p.status_danger_fg)
    };
    let pa = fit.to_screen([a.x, a.y]);
    let pb = fit.to_screen([b.x, b.y]);
    painter.line_segment([pa, pb], Stroke::new(width, colour));
    let mid = pa + (pb - pa) * 0.5;
    // Off the bar, on the side that points away from the structure's middle.
    let d = (pb - pa).normalized();
    let normal = Vec2::new(-d.y, d.x);
    let away = if (mid - fit.rect.center()).dot(normal) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let text = short(force / 1e3);
    let galley = painter.layout_no_wrap(
        text,
        egui::FontId::monospace(font_size::SMALL),
        for_egui::color(p.text_primary),
    );
    let rect = egui::Rect::from_center_size(
        mid + normal * away * 16.0,
        galley.size() + Vec2::new(10.0, 4.0),
    );
    painter.rect_filled(rect, 6.0, for_egui::color(p.surface_panel));
    painter.galley(
        rect.min + Vec2::new(5.0, 2.0),
        galley,
        for_egui::color(p.text_primary),
    );
}

/// The value at the largest station of a member's diagram, written beside it.
fn peak_label(
    painter: &egui::Painter,
    p: &Palette,
    fit: &Fit,
    r: &vortia_struct::MemberResult,
    view: View,
    _k: f64,
    curve: &[Pt],
) {
    let values = match view {
        View::Axial => &r.diagram.n,
        View::Shear => &r.diagram.v,
        View::Moment => &r.diagram.m,
        View::Deflection => &r.diagram.defl,
        View::Loads | View::Modes | View::Buckling | View::Response | View::Seismic => return,
    };
    let Some((at, value)) = values
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
    else {
        return;
    };
    if value.abs() < 1e-9 {
        return;
    }
    let Some(q) = curve.get(at) else { return };
    let text = match view {
        View::Deflection => format!("{} mm", short(value * 1e3)),
        _ => short(value / 1e3),
    };
    let pos = fit.to_screen(*q);
    let font = egui::FontId::monospace(font_size::SMALL);
    let galley = painter.layout_no_wrap(text, font, for_egui::color(p.text_primary));
    // Above the curve for a positive value on the drawn side, below it for the other.
    let rect = egui::Rect::from_center_size(
        pos + Vec2::new(
            0.0,
            if value >= 0.0 && view != View::Moment {
                -14.0
            } else {
                14.0
            },
        ),
        galley.size() + Vec2::new(10.0, 4.0),
    );
    painter.rect_filled(rect, 6.0, for_egui::color(p.surface_panel));
    painter.galley(
        rect.min + Vec2::new(5.0, 2.0),
        galley,
        for_egui::color(p.text_primary),
    );
}

/// A value with the digits an engineer reads: three significant figures, no trailing zeros.
pub(super) fn short(v: f64) -> String {
    if v.abs() < 5e-4 {
        return "0".into();
    }
    let decimals = if v.abs() >= 100.0 {
        0
    } else if v.abs() >= 10.0 {
        1
    } else {
        2
    };
    format!("{v:.decimals$}")
}

fn arrow(painter: &egui::Painter, tail: Pos2, head: Pos2, colour: Color32) {
    let stroke = Stroke::new(1.6, colour);
    painter.line_segment([tail, head], stroke);
    let d = head - tail;
    let n = d.length();
    if n < 3.0 {
        return;
    }
    let u = d / n;
    let side = Vec2::new(-u.y, u.x);
    for s in [1.0f32, -1.0] {
        painter.line_segment([head, head - u * 8.0 + side * 4.0 * s], stroke);
    }
}

fn moment_arc(painter: &egui::Painter, centre: Pos2, counter_clockwise: bool, colour: Color32) {
    let stroke = Stroke::new(1.6, colour);
    let radius = 15.0;
    let steps = 14;
    let mut points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        // Three quarters of a circle, opening to the right.
        let t =
            -0.75 * std::f32::consts::PI + 1.5 * std::f32::consts::PI * (i as f32 / steps as f32);
        let t = if counter_clockwise { t } else { -t };
        // Screen y is down, so a counter-clockwise turn is drawn by flipping the angle.
        points.push(centre + Vec2::new(t.cos(), -t.sin()) * radius);
    }
    if let (Some(&a), Some(&b)) = (points.get(steps.saturating_sub(1)), points.last()) {
        painter.add(egui::Shape::line(points.clone(), stroke));
        arrow(painter, a, b, colour);
    }
}

fn draw_loads(painter: &egui::Painter, p: &Palette, model: &Model, fit: &Fit) {
    let colour = for_egui::color(p.status_warning_fg);
    let font = egui::FontId::monospace(font_size::SMALL);
    let label = |at: Pos2, text: String| {
        painter.text(at, egui::Align2::CENTER_CENTER, text, font.clone(), colour);
    };
    for load in &model.node_loads {
        let Some(n) = model.nodes.get(load.node) else {
            continue;
        };
        let at = fit.to_screen([n.x, n.y]);
        let [fx, fy, mz] = load.f;
        let force = fx.hypot(fy);
        if force > 0.0 {
            let dir = Vec2::new((fx / force) as f32, (-fy / force) as f32);
            arrow(painter, at - dir * 44.0, at - dir * 4.0, colour);
            label(
                at - dir * 44.0 + Vec2::new(0.0, if dir.y > 0.0 { -10.0 } else { 10.0 }),
                format!("{} kN", short(force / 1e3)),
            );
        }
        if mz != 0.0 {
            moment_arc(painter, at, mz > 0.0, colour);
            label(
                at + Vec2::new(0.0, -28.0),
                format!("{} kN·m", short(mz / 1e3)),
            );
        }
    }
    for load in &model.member_loads {
        let Some(m) = model.members.get(load.member) else {
            continue;
        };
        let (Some(a), Some(b)) = (model.nodes.get(m.start), model.nodes.get(m.end)) else {
            continue;
        };
        let (ex, ey) = axes((b.y - a.y).atan2(b.x - a.x));
        let length = (b.x - a.x).hypot(b.y - a.y);
        let at = |s: f64, off: f64| {
            fit.to_screen([a.x + ex[0] * s + ey[0] * off, a.y + ex[1] * s + ey[1] * off])
        };
        // The screen direction of a push along local +y.
        let push = |sign: f64| {
            let q =
                fit.to_screen([a.x + ey[0] * sign, a.y + ey[1] * sign]) - fit.to_screen([a.x, a.y]);
            q / q.length().max(1.0)
        };
        match load.kind {
            LoadKind::Distributed { w1, w2, from, to } => {
                let big = w1.abs().max(w2.abs());
                if big == 0.0 {
                    continue;
                }
                let span = (to - from).max(1e-9);
                let n = (((span * fit.scale) / 18.0).round() as usize).clamp(2, 40);
                let mut tails = Vec::with_capacity(n + 1);
                for i in 0..=n {
                    let t = i as f64 / n as f64;
                    let w = w1 + (w2 - w1) * t;
                    let head = at(from + span * t, 0.0);
                    let len = 10.0 + 26.0 * (w.abs() / big) as f32;
                    let dir = push(w.signum());
                    let tail = head - dir * len;
                    if w != 0.0 {
                        arrow(painter, tail, head - dir * 3.0, colour);
                    }
                    tails.push(tail);
                }
                painter.add(egui::Shape::line(tails, Stroke::new(1.4, colour)));
                let text = if (w1 - w2).abs() < 1e-9 {
                    format!("{} kN/m", short(w1 / 1e3))
                } else {
                    format!("{}…{} kN/m", short(w1 / 1e3), short(w2 / 1e3))
                };
                label(
                    at(from + span / 2.0, 0.0)
                        - push(if w1 + w2 >= 0.0 { 1.0 } else { -1.0 }) * 46.0,
                    text,
                );
            }
            LoadKind::Point { p: force, a: s } => {
                let head = at(s, 0.0);
                let dir = push(force.signum());
                arrow(painter, head - dir * 40.0, head - dir * 3.0, colour);
                label(head - dir * 52.0, format!("{} kN", short(force / 1e3)));
            }
            LoadKind::Moment { m: moment, a: s } => {
                moment_arc(painter, at(s, 0.0), moment > 0.0, colour);
                label(
                    at(s, 0.0) + Vec2::new(0.0, -28.0),
                    format!("{} kN·m", short(moment / 1e3)),
                );
            }
            LoadKind::AxialUniform { q } => {
                let dir = {
                    let d = fit.to_screen([a.x + ex[0], a.y + ex[1]]) - fit.to_screen([a.x, a.y]);
                    d / d.length().max(1.0) * q.signum() as f32
                };
                for i in 1..=4 {
                    let head =
                        at(length * f64::from(i) / 5.0, 0.0) + Vec2::new(dir.y, -dir.x) * 12.0;
                    arrow(painter, head - dir * 16.0, head, colour);
                }
                label(
                    at(length / 2.0, 0.0) + Vec2::new(0.0, -26.0),
                    format!("{} kN/m", short(q / 1e3)),
                );
            }
            LoadKind::AxialPoint { p: force, a: s } => {
                let d = fit.to_screen([a.x + ex[0], a.y + ex[1]]) - fit.to_screen([a.x, a.y]);
                let dir = d / d.length().max(1.0) * force.signum() as f32;
                let head = at(s, 0.0);
                arrow(painter, head - dir * 36.0, head - dir * 3.0, colour);
                label(
                    head - dir * 36.0 + Vec2::new(0.0, -12.0),
                    format!("{} kN", short(force / 1e3)),
                );
            }
        }
    }
}

pub(super) fn draw_supports(painter: &egui::Painter, p: &Palette, model: &Model, fit: &Fit) {
    let stroke = Stroke::new(1.8, for_egui::color(p.text_primary));
    let ground = for_egui::color(p.text_secondary);
    for s in &model.supports {
        let Some(n) = model.nodes.get(s.node) else {
            continue;
        };
        let at = fit.to_screen([n.x, n.y]);
        // The ground lies on the side away from the members that meet here.
        let mut toward = Vec2::ZERO;
        for m in &model.members {
            let other = if m.start == s.node {
                m.end
            } else if m.end == s.node {
                m.start
            } else {
                continue;
            };
            if let Some(o) = model.nodes.get(other) {
                let d = fit.to_screen([o.x, o.y]) - at;
                toward += d / d.length().max(1.0);
            }
        }
        let away = if toward.length() > 0.2 {
            -toward / toward.length()
        } else {
            Vec2::new(0.0, 1.0)
        };
        let kind = glyph(s);
        // A spring that only pushes sideways lies sideways.
        let sideways_spring = kind == Glyph::Spring && s.spring[0] > 0.0 && s.spring[1] == 0.0;
        // Pins and rollers sit below the beam unless the members meet from below.
        let down = match kind {
            Glyph::Spring if sideways_spring => {
                if away.x >= 0.0 {
                    Vec2::new(1.0, 0.0)
                } else {
                    Vec2::new(-1.0, 0.0)
                }
            }
            Glyph::Pin | Glyph::RollerY | Glyph::Spring | Glyph::SlideH if away.y >= -0.2 => {
                Vec2::new(0.0, 1.0)
            }
            Glyph::RollerX | Glyph::SlideV => {
                if away.x >= 0.0 {
                    Vec2::new(1.0, 0.0)
                } else {
                    Vec2::new(-1.0, 0.0)
                }
            }
            _ => away,
        };
        let side = Vec2::new(-down.y, down.x);
        let hatch = |centre: Pos2, half: f32| {
            painter.line_segment(
                [centre - side * half, centre + side * half],
                Stroke::new(2.2, stroke.color),
            );
            for i in 0..=4 {
                let along = -half + 2.0 * half * (i as f32 / 4.0);
                let from = centre + side * along;
                painter.line_segment(
                    [from, from + (down + side * -0.6) * 7.0],
                    Stroke::new(1.2, ground),
                );
            }
        };
        match kind {
            Glyph::Fixed => hatch(at + down * 3.0, 14.0),
            Glyph::Pin => {
                let tip = at + down * 2.0;
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        tip,
                        tip + down * 14.0 + side * 9.0,
                        tip + down * 14.0 - side * 9.0,
                    ],
                    for_egui::color(p.surface_panel),
                    stroke,
                ));
                hatch(tip + down * 14.0, 14.0);
            }
            Glyph::RollerY | Glyph::RollerX => {
                let tip = at + down * 2.0;
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        tip,
                        tip + down * 12.0 + side * 8.0,
                        tip + down * 12.0 - side * 8.0,
                    ],
                    for_egui::color(p.surface_panel),
                    stroke,
                ));
                painter.circle(
                    tip + down * 16.0 + side * 4.0,
                    3.2,
                    for_egui::color(p.surface_panel),
                    stroke,
                );
                painter.circle(
                    tip + down * 16.0 - side * 4.0,
                    3.2,
                    for_egui::color(p.surface_panel),
                    stroke,
                );
                hatch(tip + down * 21.0, 14.0);
            }
            Glyph::SlideH | Glyph::SlideV => {
                // A clamp on rollers: the plate that holds the turn, the rollers that let it
                // slide, and the ground.
                let plate = at + down * 3.0;
                painter.line_segment(
                    [plate - side * 14.0, plate + side * 14.0],
                    Stroke::new(3.4, stroke.color),
                );
                for k in [-1.0_f32, 1.0] {
                    painter.circle(
                        plate + down * 8.0 + side * (5.0 * k),
                        3.2,
                        for_egui::color(p.surface_panel),
                        stroke,
                    );
                }
                hatch(plate + down * 14.0, 14.0);
            }
            Glyph::Guide => {
                painter.rect_stroke(
                    egui::Rect::from_center_size(at + down * 8.0, Vec2::splat(12.0)),
                    2.0,
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
            Glyph::Spring => {
                let mut points = vec![at];
                for i in 0..6 {
                    let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                    points.push(at + down * (4.0 + 3.0 * i as f32) + side * 5.0 * sign);
                }
                let end = at + down * 24.0;
                points.push(end);
                painter.add(egui::Shape::line(points, stroke));
                hatch(end + down * 2.0, 12.0);
            }
        }
    }
}

fn hover(
    ui: &egui::Ui,
    response: &egui::Response,
    painter: &egui::Painter,
    p: &Palette,
    model: &Model,
    solution: &Solution,
    fit: &Fit,
) {
    let Some(pointer) = response.hover_pos() else {
        return;
    };
    let reach = 14.0 / fit.scale;
    let Some(hit) = probe(model, solution, fit.to_world(pointer), reach) else {
        return;
    };
    let (Some(m), Some(r)) = (
        model.members.get(hit.member),
        solution.members.get(hit.member),
    ) else {
        return;
    };
    let Some(a) = model.nodes.get(m.start) else {
        return;
    };
    let (ex, _) = axes(r.angle);
    let on = fit.to_screen([a.x + ex[0] * hit.at, a.y + ex[1] * hit.at]);
    painter.circle(
        on,
        5.0,
        for_egui::color(p.accent_default),
        Stroke::new(1.5, for_egui::color(p.surface_panel)),
    );
    let name = m.name.clone();
    response.clone().on_hover_ui_at_pointer(|ui| {
        ui.label(RichText::new(format!("{name}  x = {} m", short(hit.at))).strong());
        let line = |ui: &mut egui::Ui, label: &'static str, value: String| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr(label)).color(for_egui::color(p.text_secondary)));
                ui.label(RichText::new(value).font(eng::value_font()));
            });
        };
        line(ui, "Axial force", format!("{} kN", short(hit.n / 1e3)));
        line(ui, "Shear force", format!("{} kN", short(hit.v / 1e3)));
        line(ui, "Bending moment", format!("{} kN·m", short(hit.m / 1e3)));
        line(ui, "Deflection", format!("{} mm", short(hit.defl * 1e3)));
    });
    let _ = ui;
}

// --- the tables ------------------------------------------------------------------------------

fn tables(ui: &mut egui::Ui, look: &Look, model: &Model, solution: &Solution) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "st-reactions", tr("Reactions"), |ui| {
        egui::Grid::new("vortia_structure_reactions")
            .num_columns(4)
            .spacing([28.0, 2.0])
            .show(ui, |ui| {
                for head in ["Node", "Fx (kN)", "Fy (kN)", "Mz (kN·m)"] {
                    heading(ui, p, head);
                }
                ui.end_row();
                for r in &solution.reactions {
                    let name = model.nodes.get(r.node).map_or("?", |n| n.name.as_str());
                    ui.label(name);
                    for (value, held) in r.f.iter().zip(r.held) {
                        if held {
                            number(ui, short(value / 1e3));
                        } else {
                            ui.label(RichText::new("–").color(for_egui::color(p.text_tertiary)));
                        }
                    }
                    ui.end_row();
                }
            });
    });
    ui.add_space(space::MD);
    super::module_bar::section(ui, look, "st-members", tr("Members"), |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("vortia_structure_members")
            .show(ui, |ui| {
                egui::Grid::new("vortia_structure_extremes")
                    .num_columns(8)
                    .spacing([22.0, 2.0])
                    .show(ui, |ui| {
                        for head in [
                            "Member",
                            "Length (m)",
                            "N min…max (kN)",
                            "V max (kN)",
                            "M min…max (kN·m)",
                            "Deflection (mm)",
                            "Stress (MPa)",
                            "Use of yield",
                        ] {
                            heading(ui, p, head);
                        }
                        ui.end_row();
                        for (m, r) in model.members.iter().zip(&solution.members) {
                            let e = &r.extremes;
                            ui.label(&m.name);
                            number(ui, short(r.length));
                            number(
                                ui,
                                format!(
                                    "{} … {}",
                                    short(e.n_min.value / 1e3),
                                    short(e.n_max.value / 1e3)
                                ),
                            );
                            number(
                                ui,
                                short(e.v_max.value.abs().max(e.v_min.value.abs()) / 1e3),
                            );
                            number(
                                ui,
                                format!(
                                    "{} … {}",
                                    short(e.m_min.value / 1e3),
                                    short(e.m_max.value / 1e3)
                                ),
                            );
                            number(ui, short(e.defl.value * 1e3));
                            number(ui, short(r.max_stress / 1e6));
                            match r.utilisation {
                                Some(u) => {
                                    let colour = if u > 1.0 {
                                        p.status_danger_fg
                                    } else if u > 0.8 {
                                        p.status_warning_fg
                                    } else {
                                        p.status_success_fg
                                    };
                                    ui.label(
                                        RichText::new(format!("{:.0} %", u * 100.0))
                                            .font(eng::value_font())
                                            .color(for_egui::color(colour)),
                                    );
                                }
                                None => {
                                    ui.label(
                                        RichText::new("–").color(for_egui::color(p.text_tertiary)),
                                    );
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
    });
    ui.add_space(space::SM);
    let worst = solution
        .residual
        .iter()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let ok = worst <= solution.tolerance * solution.scale.max(1.0);
    ui.label(
        RichText::new(if ok {
            tr("Equilibrium check passed: the loads and the reactions balance.").to_owned()
        } else {
            crate::i18n::trf(
                "Equilibrium check failed: {} N out of balance.",
                &[&short(worst)],
            )
        })
        .color(for_egui::color(if ok {
            p.status_success_fg
        } else {
            p.status_danger_fg
        })),
    );
    for note in &solution.notes {
        ui.add(
            egui::Label::new(
                RichText::new(crate::engine_es::message(note))
                    .color(for_egui::color(p.status_info_fg)),
            )
            .wrap(),
        );
    }
}

pub(super) fn heading(ui: &mut egui::Ui, p: &Palette, text: &'static str) {
    ui.label(
        RichText::new(tr(text))
            .size(font_size::SMALL)
            .strong()
            .color(for_egui::color(p.text_secondary)),
    );
}

pub(super) fn number(ui: &mut egui::Ui, text: String) {
    ui.label(RichText::new(text).font(eng::value_font()));
}
