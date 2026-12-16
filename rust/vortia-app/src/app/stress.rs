// SPDX-License-Identifier: GPL-3.0-or-later
//! The Stress page of Home: a plate drawn deformed and coloured by its stress, held and loaded on
//! each of its lines, with the numbers beside it. Everything is solved again, on a worker,
//! whenever anything changes; the hole can be dragged and the lines picked on the drawing itself,
//! and the load can be played from nothing to the whole of it.

use super::drawn_view::{self, Drawn, ShapeChoice};
use super::plate_view::{self as pv, Geom, HOLE_LINE, MPA, Plate, View, label, mpa, newtons, sig};
use super::structures::short;
use crate::drawn_plate;
use crate::i18n::tr;
use crate::stress::{EXAMPLES, Field, Kind, Outcome, RAMP, Setup, Solved, Stress};
use eframe::egui::{self, Align, Color32, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_fem::{ElasticCondition as Condition, ElasticKind};

/// The least height of the drawing, however short the window.
const CANVAS_MIN: f32 = 420.0;
/// The room the load player takes under the drawing.
const BAR: f32 = 64.0;

/// Draws the page. Returns whether the person asked to leave it.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Stress) -> bool {
    state.tick(ui.ctx());
    super::module_bar::wide(ui, |ui| workspace(ui, look, state))
}

fn workspace(ui: &mut egui::Ui, look: &Look, state: &mut Stress) -> bool {
    let mut pick = None;
    let mut save = false;
    let mut send = None;
    let mut list_asked = false;
    let close = super::module_bar::header(
        ui,
        look,
        "stretch",
        tr("Stress"),
        tr("Stress and deformation in a plate"),
        |ui| {
            let list: Vec<_> = EXAMPLES.iter().map(|e| (e.id, e.title, e.detail)).collect();
            pick = pv::examples_menu(ui, "vortia_stress_examples", state.example, &list);
            if state.setup.drawn.is_some()
                && let Some(to) = super::studies::study_menu(ui, "stress")
            {
                send = Some(to);
            }
            if ui.button(tr("Save")).clicked() {
                save = true;
            }
            if ui.button(tr("Studies")).clicked() {
                list_asked = true;
            }
        },
    );
    state.save_asked |= save;
    state.send = send.or(state.send);
    state.start |= list_asked;
    if let Some(id) = pick {
        state.load_example(id);
    }
    ui.add_space(space::SM);
    let height = super::module_bar::fit_height(ui, CANVAS_MIN, 1400.0);
    let total = ui.available_width();
    let panel_width = (total * 0.32).clamp(300.0, 400.0);
    let main_width = (total - panel_width - space::LG).max(360.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(main_width);
            drawing(ui, look, state, height);
        });
        ui.add_space(space::LG);
        ui.vertical(|ui| {
            ui.set_width(panel_width);
            egui::ScrollArea::vertical()
                .id_salt("vortia_stress_panel")
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| side_panel(ui, look, state));
        });
    });
    close
}

// --- the drawing -----------------------------------------------------------------------------

fn geom_of(setup: &Setup) -> Geom {
    if let Some(drawn) = setup.drawn_loops().as_ref().and_then(Drawn::new) {
        return Geom::Drawn(drawn);
    }
    Geom::Plate(Plate {
        width: setup.width,
        height: setup.height,
        hole: setup.hole,
        hole_at: setup.hole_at,
        hole_size: setup.hole_size,
    })
}

fn kind_colour(p: &Palette, c: Condition) -> Color32 {
    for_egui::color(match Kind::of(c) {
        Kind::Free => p.text_tertiary,
        Kind::Fixed | Kind::Roller => p.accent_default,
        Kind::Pressure => p.status_danger_fg,
        Kind::Traction => p.status_warning_fg,
    })
}

fn condition_text(c: Condition) -> Option<String> {
    match c {
        Condition::Free => None,
        Condition::Support {
            ux: Some(_),
            uy: Some(_),
        } => Some(tr("Fixed").to_owned()),
        Condition::Support { .. } => Some(tr("Roller").to_owned()),
        Condition::Pressure(p) => Some(mpa(p)),
        Condition::Traction { tx, ty } => Some(if ty == 0.0 {
            format!("{} →", mpa(tx))
        } else if tx == 0.0 {
            format!("{} ↑", mpa(ty))
        } else {
            format!("x {} · y {}", sig(tx / MPA), sig(ty / MPA))
        }),
    }
}

fn drawing(ui: &mut egui::Ui, look: &Look, state: &mut Stress, height: f32) {
    if let Some(draft) = state.draft.as_mut().filter(|d| d.editing) {
        drawn_view::editor_canvas(ui, draft, height);
        return;
    }
    let p = &look.palette;
    let dt = ui.input(|i| i.stable_dt);
    state.player.tick(dt, RAMP);
    let width = ui.available_width().max(320.0);
    let (response, painter) = ui.allocate_painter(
        Vec2::new(width, (height - BAR).max(300.0)),
        egui::Sense::click_and_drag(),
    );
    painter.rect_filled(response.rect, 12.0, for_egui::color(p.surface_sunken));
    let painter = painter.with_clip_rect(response.rect);
    let plate = geom_of(&state.setup);
    let view = plate.view(response.rect);
    let hover = response.hover_pos();
    let hovered_line = pv::pointer(
        ui,
        &response,
        &view,
        &plate,
        &mut state.dragging,
        &mut state.selected,
        &mut state.setup.hole_at,
    );

    let shown = state.shown().cloned();
    let share = state.load_share();
    let body = shown.as_ref().map(|solved| {
        let factor = if state.deformed {
            state.scale(solved) * share
        } else {
            0.0
        };
        let points: Vec<Pos2> = (0..solved.solution.points.len())
            .map(|i| view.at(solved.moved(i, factor)))
            .collect();
        (solved, points)
    });
    match &body {
        Some((solved, points)) => {
            paint_field(&painter, solved, points, state.field, share);
            if state.show_mesh {
                pv::mesh_lines(&painter, points, &solved.solution.triangles);
            }
        }
        None => pv::blank(&painter, &view, &plate, p),
    }
    paint_symbols(&painter, &view, &plate, &state.setup, p);
    pv::outlines(
        &painter,
        &view,
        &plate,
        p,
        state.selected,
        hovered_line,
        |i| state.setup.condition(i).map(|c| kind_colour(p, c)),
    );
    pv::badges(&painter, &view, &plate, p, |i| {
        let c = state.setup.condition(i)?;
        Some((condition_text(c)?, kind_colour(p, c)))
    });
    if let Some((solved, points)) = &body {
        legend(&painter, response.rect, solved, state, p);
        peak(&painter, solved, points, state.field, share, p);
        if let Some(pos) = hover.filter(|_| !state.dragging)
            && let Some(v) = value_at(points, solved, state.field, pos)
        {
            pv::probe_tag(
                &painter,
                pos,
                format!(
                    "{} {}",
                    sig(show(state.field, v * share)),
                    unit(state.field)
                ),
                p,
            );
        }
    }
    status(&painter, response.rect, state, p);
    load_bar(ui, look, state);
}

/// A field's value on the units it is read in: megapascals, or millimetres.
fn show(field: Field, v: f64) -> f64 {
    if field.is_stress() { v / MPA } else { v * 1e3 }
}

fn unit(field: Field) -> &'static str {
    if field.is_stress() { "MPa" } else { "mm" }
}

/// The field as colour, smooth between the points of the mesh. The colours keep the scale of the
/// whole load, so they grow as the ramp plays.
fn paint_field(
    painter: &egui::Painter,
    solved: &Solved,
    points: &[Pos2],
    field: Field,
    share: f64,
) {
    let (lo, hi) = solved.range(field);
    let span = (hi - lo).max(1e-12);
    let colours = solved.field(field).iter().map(|v| {
        let [r, g, b] = crate::fieldview::scale(((v * share - lo) / span) as f32);
        Color32::from_rgb(r, g, b)
    });
    pv::colour_mesh(painter, points, colours, &solved.solution.triangles);
}

/// The value of a field under the pointer, read off the triangle it is in.
fn value_at(points: &[Pos2], solved: &Solved, field: Field, pos: Pos2) -> Option<f64> {
    let values = solved.field(field);
    for tri in &solved.solution.triangles {
        let (a, b, c) = (
            *points.get(*tri.first()?)?,
            *points.get(*tri.get(1)?)?,
            *points.get(*tri.get(2)?)?,
        );
        if pos.x < a.x.min(b.x).min(c.x)
            || pos.x > a.x.max(b.x).max(c.x)
            || pos.y < a.y.min(b.y).min(c.y)
            || pos.y > a.y.max(b.y).max(c.y)
        {
            continue;
        }
        let det = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        if det.abs() < 1e-9 {
            continue;
        }
        let l1 = ((pos.x - a.x) * (c.y - a.y) - (c.x - a.x) * (pos.y - a.y)) / det;
        let l2 = ((b.x - a.x) * (pos.y - a.y) - (pos.x - a.x) * (b.y - a.y)) / det;
        let l0 = 1.0 - l1 - l2;
        if l0 >= -1e-4 && l1 >= -1e-4 && l2 >= -1e-4 {
            let v = |k: usize| values.get(*tri.get(k)?).copied();
            return Some(f64::from(l0) * v(0)? + f64::from(l1) * v(1)? + f64::from(l2) * v(2)?);
        }
    }
    None
}

/// A ring and a tag where the field on show is at its largest.
fn peak(
    painter: &egui::Painter,
    solved: &Solved,
    points: &[Pos2],
    field: Field,
    share: f64,
    p: &Palette,
) {
    let values = solved.field(field);
    let Some((at, v)) = values
        .iter()
        .enumerate()
        .filter(|(_, v)| v.is_finite())
        .max_by(|a, b| a.1.total_cmp(b.1))
    else {
        return;
    };
    let Some(&pos) = points.get(at) else {
        return;
    };
    let ink = for_egui::color(p.text_primary);
    painter.circle_stroke(
        pos,
        7.0,
        Stroke::new(3.0, for_egui::color(p.surface_sunken)),
    );
    painter.circle_stroke(pos, 7.0, Stroke::new(1.6, ink));
    let galley = painter.layout_no_wrap(
        format!("max {} {}", sig(show(field, v * share)), unit(field)),
        egui::FontId::monospace(font_size::SMALL),
        ink,
    );
    let rect = egui::Align2::LEFT_BOTTOM.anchor_size(
        pos + Vec2::new(11.0, -9.0),
        galley.size() + Vec2::new(12.0, 6.0),
    );
    painter.rect_filled(rect, 8.0, for_egui::color(p.surface_panel));
    painter.galley(rect.min + Vec2::new(6.0, 3.0), galley, ink);
}

/// The colour scale in the corner with its range, the name of the field, and the share of the
/// load while it is not the whole.
fn legend(painter: &egui::Painter, rect: egui::Rect, solved: &Solved, state: &Stress, p: &Palette) {
    let field = state.field;
    let (lo, hi) = solved.range(field);
    let u = unit(field);
    pv::legend(
        painter,
        rect,
        (
            &format!("{} {u}", sig(show(field, lo))),
            &format!("{} {u}", sig(show(field, hi))),
        ),
        p,
    );
    let title = if state.deformed {
        format!(
            "{} · {} ×{}",
            tr(field.title()),
            tr("deformation"),
            sig(state.scale(solved))
        )
    } else {
        tr(field.title()).to_owned()
    };
    painter.text(
        Pos2::new(rect.left() + 16.0, rect.bottom() - 62.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::proportional(font_size::SMALL),
        for_egui::color(p.text_primary),
    );
}

/// A word in the corner on what the solver is doing, or why it refused.
fn status(painter: &egui::Painter, rect: egui::Rect, state: &Stress, p: &Palette) {
    let (text, colour) = match &state.outcome {
        Outcome::Failed(why) => (
            crate::engine_es::message(why),
            for_egui::color(p.status_danger_fg),
        ),
        Outcome::Solving | Outcome::Idle if state.solving() => {
            (tr("Solving…").to_owned(), for_egui::color(p.text_secondary))
        }
        _ => {
            let hint = if state.setup.drawn.is_none() && state.setup.has_hole() {
                tr("Drag the hole to move it. Pick a line to hold it or load it.")
            } else {
                tr("Pick a line to hold it or load it.")
            };
            (hint.to_owned(), for_egui::color(p.text_tertiary))
        }
    };
    pv::corner_note(painter, rect, text, colour);
}

/// The shared player, over the load from nothing to the whole of it.
fn load_bar(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    ui.add_space(space::SM);
    let label = format!("{} {} %", tr("Load"), (state.load_share() * 100.0).round());
    crate::player::bar(ui, &look.palette, &mut state.player, RAMP, &label);
}

// --- what holds and loads the plate -----------------------------------------------------------

/// The marks a condition draws along its line: hatching for a wall, rollers, arrows for a load.
fn paint_symbols(painter: &egui::Painter, view: &View, plate: &Geom, setup: &Setup, p: &Palette) {
    for index in 0..setup.line_count() {
        let Some(condition) = setup.condition(index) else {
            continue;
        };
        let colour = kind_colour(p, condition);
        let stroke = Stroke::new(1.7, colour);
        let step = match Kind::of(condition) {
            Kind::Fixed => 11.0,
            Kind::Roller => 34.0,
            _ => 36.0,
        };
        for (at, n) in pv::line_samples(plate, view, index, step) {
            let t = Vec2::new(-n.y, n.x);
            match condition {
                Condition::Free => {}
                Condition::Support {
                    ux: Some(_),
                    uy: Some(_),
                } => {
                    painter.line_segment([at, at + n * 9.0 + t * 6.0], stroke);
                }
                Condition::Support { .. } => {
                    painter.circle(at + n * 8.0, 4.5, for_egui::color(p.surface_sunken), stroke);
                }
                Condition::Pressure(pressure) => {
                    // Pressing in has its head on the surface; pulling out starts there.
                    let (tail, head) = if pressure >= 0.0 {
                        (at + n * 26.0, at)
                    } else {
                        (at, at + n * 26.0)
                    };
                    pv::arrow(painter, tail, head, stroke);
                }
                Condition::Traction { tx, ty } => {
                    let f = Vec2::new(tx as f32, -(ty as f32));
                    if f.length() < f32::EPSILON {
                        continue;
                    }
                    let u = f / f.length();
                    let (tail, head) = if u.dot(n) < -0.1 {
                        (at - u * 26.0, at)
                    } else {
                        (at, at + u * 26.0)
                    };
                    pv::arrow(painter, tail, head, stroke);
                }
            }
        }
    }
}

// --- the panels ------------------------------------------------------------------------------

fn side_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    plate_panel(ui, look, state);
    ui.add_space(space::MD);
    material_panel(ui, look, state);
    ui.add_space(space::MD);
    lines_panel(ui, look, state);
    ui.add_space(space::MD);
    analysis_panel(ui, look, state);
    ui.add_space(space::MD);
    results_panel(ui, look, state);
}

fn plate_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    if state.setup.drawn.is_some() {
        drawn_panel(ui, look, state);
        return;
    }
    let mut choice = None;
    let s = &mut state.setup;
    pv::plate_section(
        ui,
        look,
        "stress-plate",
        pv::Shape {
            choice: &mut choice,
            width: &mut s.width,
            height: &mut s.height,
            depth: &mut s.thickness,
            hole: &mut s.hole,
            hole_at: &mut s.hole_at,
            hole_size: &mut s.hole_size,
        },
    );
    if !state.setup.has_hole() && state.selected == Some(HOLE_LINE) {
        state.selected = None;
    }
    if let Some(ShapeChoice::Draw(start)) = choice {
        state.draw_own(start);
    }
}

/// The panel of a plate the person draws: its shape, its depth, and the editor of the outline.
fn drawn_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    super::module_bar::section(ui, look, "stress-plate", tr("Plate"), |ui| {
        match drawn_view::shape_choice(ui, look, "stress-plate", true) {
            Some(ShapeChoice::Parametric) => state.use_parametric(),
            Some(ShapeChoice::Draw(start)) => state.draw_own(start),
            None => {}
        }
        let Some(draft) = state.draft.as_mut() else {
            return;
        };
        drawn_view::shape_editor(ui, look, "stress-plate", draft);
        ui.add_space(space::XS);
        let s = &mut state.setup;
        eng::properties(ui, "stress-plate-depth", |ui| {
            eng::property(ui, look, tr("Depth"), |ui| {
                pv::number(ui, &mut s.thickness, 0.002, " m");
            });
            eng::property(ui, look, tr("Size"), |ui| {
                eng::value(
                    ui,
                    look,
                    &format!("{} × {} m", short(s.width), short(s.height)),
                );
            });
        });
    });
}

fn material_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    let s = &mut state.setup;
    pv::material_section(
        ui,
        look,
        "stress-material",
        &mut s.material,
        &mut s.custom,
        &mut s.custom_yield,
    );
}

fn lines_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "stress-lines", tr("Boundary lines"), |ui| {
        if state.setup.line_count() == 0 {
            ui.add(
                egui::Label::new(
                    RichText::new(tr("Close the outline to give its lines a condition."))
                        .color(for_egui::color(p.text_secondary)),
                )
                .wrap(),
            );
            return;
        }
        for index in 0..state.setup.line_count() {
            let Some(condition) = state.setup.condition(index) else {
                continue;
            };
            let title = state
                .setup
                .line_at(index)
                .map_or_else(String::new, |n| label(&n));
            let picked = state.selected == Some(index);
            let detail =
                condition_text(condition).unwrap_or_else(|| tr(Kind::Free.title()).to_owned());
            let row = ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot.center(), 4.5, kind_colour(p, condition));
                let clicked = ui.selectable_label(picked, title).clicked();
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(detail)
                            .monospace()
                            .size(font_size::SMALL)
                            .color(for_egui::color(p.text_secondary)),
                    );
                });
                clicked
            });
            if row.inner {
                state.selected = Some(index);
            }
        }
        ui.add_space(space::SM);
        match state.selected {
            Some(index) if index < state.setup.line_count() => {
                condition_editor(ui, look, state, index)
            }
            _ => {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr(
                            "Pick a line here or on the drawing to hold it or load it.",
                        ))
                        .color(for_egui::color(p.text_secondary)),
                    )
                    .wrap(),
                );
            }
        }
    });
}

fn condition_editor(ui: &mut egui::Ui, look: &Look, state: &mut Stress, index: usize) {
    let Some(current) = state.setup.condition(index) else {
        return;
    };
    // A roller needs a side that runs along an axis: a drawn line says which, a hole never.
    let lie = state
        .setup
        .line_at(index)
        .zip(state.setup.drawn_loops())
        .map(|(name, loops)| drawn_plate::lie(&loops, &name));
    let mut next = current;
    eng::properties(ui, "stress-condition", |ui| {
        eng::property(ui, look, tr("Condition"), |ui| {
            egui::ComboBox::from_id_salt("vortia_stress_condition")
                .selected_text(tr(Kind::of(current).title()))
                .show_ui(ui, |ui| {
                    let fits = |k: &Kind| match lie {
                        Some(lie) => k.fits_lie(lie),
                        None => k.fits(index),
                    };
                    for kind in Kind::ALL.into_iter().filter(fits) {
                        if ui
                            .selectable_label(Kind::of(current) == kind, tr(kind.title()))
                            .clicked()
                        {
                            next = match lie {
                                Some(lie) => kind.convert_lie(current, lie),
                                None => kind.convert(current, index),
                            };
                        }
                    }
                });
        });
        match &mut next {
            Condition::Pressure(pressure) => {
                eng::property(ui, look, tr("Pressure"), |ui| {
                    pv::scaled(ui, pressure, MPA, 0.5, " MPa");
                });
            }
            Condition::Traction { tx, ty } => {
                eng::property(ui, look, tr("Force per area in x"), |ui| {
                    pv::scaled(ui, tx, MPA, 0.5, " MPa");
                });
                eng::property(ui, look, tr("Force per area in y"), |ui| {
                    pv::scaled(ui, ty, MPA, 0.5, " MPa");
                });
            }
            _ => {}
        }
    });
    if let Some(slot) = state.setup.condition_mut(index) {
        *slot = next;
    }
}

fn analysis_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    super::module_bar::section(ui, look, "stress-analysis", tr("Analysis"), |ui| {
        let s = &mut state.setup;
        ui.horizontal(|ui| {
            if ui
                .selectable_label(s.kind == ElasticKind::PlaneStress, tr("Plane stress"))
                .on_hover_text(tr("A thin plate loaded in its own plane"))
                .clicked()
            {
                s.kind = ElasticKind::PlaneStress;
            }
            if ui
                .selectable_label(s.kind == ElasticKind::PlaneStrain, tr("Plane strain"))
                .on_hover_text(tr("A long body whose ends are held"))
                .clicked()
            {
                s.kind = ElasticKind::PlaneStrain;
            }
        });
        ui.add_space(space::XS);
        eng::properties(ui, "stress-analysis", |ui| {
            pv::mesh_property(ui, look, "stress-analysis", &mut s.fineness);
            eng::property(ui, look, tr("Show"), |ui| {
                egui::ComboBox::from_id_salt("vortia_stress_field")
                    .selected_text(tr(state.field.title()))
                    .show_ui(ui, |ui| {
                        for f in Field::ALL {
                            if ui
                                .selectable_label(state.field == f, tr(f.title()))
                                .clicked()
                            {
                                state.field = f;
                            }
                        }
                    });
            });
        });
        ui.add_space(space::XS);
        ui.checkbox(&mut s.gravity, tr("Self weight"));
        ui.horizontal(|ui| {
            ui.checkbox(&mut state.deformed, tr("Deformed shape"));
            ui.checkbox(&mut state.show_mesh, tr("Show mesh"));
        });
        if state.deformed {
            let current = state.shown().map(|solved| state.scale(solved));
            pv::magnification_row(ui, look, &mut state.magnification, current);
        }
    });
}

fn results_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "stress-results", tr("Results"), |ui| {
        if let Outcome::Failed(why) = &state.outcome {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::engine_es::message(why))
                        .color(for_egui::color(p.status_danger_fg)),
                )
                .wrap(),
            );
            if state.shown().is_none() {
                return;
            }
            ui.add_space(space::SM);
        }
        let Some(solved) = state.shown().cloned() else {
            ui.label(RichText::new(tr("Solving…")).color(for_egui::color(p.text_secondary)));
            return;
        };
        let sol = &solved.solution;
        eng::properties(ui, "stress-results", |ui| {
            eng::property(ui, look, tr("Largest von Mises"), |ui| {
                eng::value(ui, look, &mpa(sol.max_von_mises));
            });
            eng::property(ui, look, tr("Safety factor"), |ui| {
                pv::safety_value(ui, look, solved.safety());
            });
            eng::property(ui, look, tr("Largest tension σ1"), |ui| {
                eng::value(ui, look, &mpa(sol.max_principal));
            });
            eng::property(ui, look, tr("Largest compression σ2"), |ui| {
                eng::value(ui, look, &mpa(sol.min_principal));
            });
            eng::property(ui, look, tr("Largest displacement"), |ui| {
                eng::value(ui, look, &format!("{} mm", sig(sol.max_displacement * 1e3)));
            });
            eng::property(ui, look, tr("Triangles"), |ui| {
                eng::value(ui, look, &sol.triangles.len().to_string());
            });
            eng::property(ui, look, tr("Iterations"), |ui| {
                eng::value(ui, look, &sol.iterations.to_string());
            });
        });
        if sol.reactions.is_empty() {
            return;
        }
        ui.add_space(space::SM);
        ui.label(
            RichText::new(tr("Reactions"))
                .size(font_size::SMALL)
                .color(for_egui::color(p.text_tertiary)),
        );
        egui::Grid::new("vortia_stress_reactions")
            .num_columns(2)
            .spacing([20.0, 2.0])
            .show(ui, |ui| {
                for r in &sol.reactions {
                    ui.label(label(&r.name));
                    ui.monospace(format!(
                        "x {} · y {}",
                        newtons(r.force[0]),
                        newtons(r.force[1])
                    ));
                    ui.end_row();
                }
                ui.label(RichText::new(tr("Imbalance")).color(for_egui::color(p.text_secondary)));
                ui.monospace(format!(
                    "{:.1e} N",
                    sol.imbalance[0].hypot(sol.imbalance[1])
                ));
                ui.end_row();
            });
    });
}
