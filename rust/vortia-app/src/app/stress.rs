// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of a stress study: a plate drawn deformed and coloured by its stress, held and loaded on
//! each of its lines, with the numbers beside it. Everything is solved again, on a worker,
//! whenever anything changes; the hole can be dragged and the lines picked on the drawing itself,
//! and the load can be played from nothing to the whole of it.

use super::drawn_view::{self, Drawn, ShapeChoice};
use super::module_frame::{self, Asked, Keep, Standing};
use super::plate_view::{self as pv, Geom, HOLE_LINE, MPA, Plate, View, label, mpa, newtons, sig};
use super::structures::short;
use super::workspace::{self, Mode, Plan, figure};
use crate::drawn_plate;
use crate::i18n::{tr, trf};
use crate::stage::Stage;
use crate::stress::{EXAMPLES, Field, Kind, MATERIALS, Outcome, RAMP, Setup, Solved, Stress};
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_fem::{ElasticCondition as Condition, ElasticKind};

/// Draws the window of the study. Returns the kind of study the person asked for instead.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Stress) -> Option<Mode> {
    state.tick(ui.ctx());
    let plan = module_frame::plan(ui, true);
    drawing(ui, look, state, &plan);
    let standing = standing(state);
    let picked = module_frame::top(ui, look, &plan, Mode::Stress, &standing, &mut state.stage);
    let mut asked = Asked::default();
    workspace::island(ui, look, "left", plan.left, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        if state.stage == Stage::Conditions {
            lines_list(ui, look, state);
            return;
        }
        eng::panel_header(ui, look, tr("In the view"), |_| {});
        module_frame::eye(ui, look, "flow-mesh", tr("Mesh"), &mut state.show_mesh);
        module_frame::eye(
            ui,
            look,
            "stretch",
            tr("Deformed shape"),
            &mut state.deformed,
        );
        if state.deformed {
            let current = state.shown().map(|solved| state.scale(solved));
            ui.horizontal(|ui| {
                ui.add_space(40.0);
                pv::magnification_row(ui, look, &mut state.magnification, current);
            });
        }
        workspace::heading(ui, look, tr("Colours"));
        for field in Field::ALL {
            let on = state.field == field;
            if module_frame::pick(ui, look, tr(field.title()), "", on) {
                state.field = field;
            }
        }
        let examples: Vec<_> = EXAMPLES.iter().map(|e| (e.id, e.title, e.detail)).collect();
        asked = module_frame::keep(
            ui,
            look,
            &Keep {
                module: "stress",
                examples: &examples,
                example: state.example,
                drawn: state.setup.drawn.is_some(),
            },
        );
    });
    workspace::island(ui, look, "right", plan.right, |ui| match state.stage {
        Stage::Geometry => plate_panel(ui, look, state),
        Stage::Material => material_panel(ui, look, state),
        Stage::Conditions => condition_panel(ui, look, state),
        Stage::Analysis => analysis_panel(ui, look, state),
        Stage::Results => results_panel(ui, look, state),
    });
    if let Some(room) = plan.bottom {
        workspace::full_island(ui, look, "bottom", room, |ui| load_bar(ui, look, state));
    }
    status(ui, look, state, &plan);
    state.save_asked |= asked.save;
    state.send = asked.send.or(state.send);
    state.start |= asked.studies;
    if let Some(id) = asked.example {
        state.load_example(id);
    }
    picked
}

/// How each step of the study stands.
fn standing(state: &Stress) -> Vec<Standing> {
    use nodalia_theme::engineering::steps::State::{Attention, Done, Running, Waiting};
    let s = &state.setup;
    let lines = s.line_count();
    let set = (0..lines)
        .filter_map(|i| s.condition(i))
        .filter(|c| Kind::of(*c) != Kind::Free)
        .count();
    let material = MATERIALS.get(s.material).map_or("Custom", |(n, _, _)| *n);
    let kind = match s.kind {
        ElasticKind::PlaneStress => tr("Plane stress"),
        ElasticKind::PlaneStrain => tr("Plane strain"),
    };
    let (solve, found) = match (&state.outcome, state.shown()) {
        _ if state.solving() => (Running, Waiting),
        (Outcome::Failed(_), _) => (Attention, Waiting),
        (_, Some(_)) => (Done, Done),
        _ => (Waiting, Waiting),
    };
    let result = state
        .shown()
        .map_or_else(String::new, |s| mpa(s.solution.max_von_mises));
    let found = if result.is_empty() { found } else { Done };
    vec![
        module_frame::shape_standing(lines, s.width, s.height),
        Standing::new(Stage::Material, Done, tr(material).to_owned()),
        module_frame::conditions_standing(set, lines),
        Standing::new(Stage::Analysis, solve, kind.to_owned()),
        Standing::new(Stage::Results, found, result),
    ]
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

fn drawing(ui: &mut egui::Ui, look: &Look, state: &mut Stress, plan: &Plan) {
    let p = &look.palette;
    let dt = ui.input(|i| i.stable_dt);
    state.player.tick(dt, RAMP);
    let response = ui.allocate_rect(plan.full, egui::Sense::click_and_drag());
    let painter = ui.painter_at(plan.full);
    let plate = geom_of(&state.setup);
    let view = plate.view(plan.clear);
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
    if response.clicked() && state.selected.is_some() {
        state.stage = Stage::Conditions;
    }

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
        legend(&painter, plan.clear, solved, state, p);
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
        Stroke::new(3.0, for_egui::color(p.surface_window)),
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

/// The bar at the bottom: what the solver is doing or why it refused, and the size of the mesh.
fn status(ui: &mut egui::Ui, look: &Look, state: &Stress, plan: &Plan) {
    let why = match &state.outcome {
        Outcome::Failed(why) => Some(why.as_str()),
        _ => None,
    };
    let said = module_frame::said(state.solving(), why, state.shown().is_some());
    let advice = if state.setup.drawn.is_none() && state.setup.has_hole() {
        tr("Drag the hole to move it. Pick a line to hold it or load it.")
    } else {
        tr("Pick a line to hold it or load it.")
    };
    let values = state.shown().map_or_else(Vec::new, |solved| {
        let sol = &solved.solution;
        vec![
            trf("{} triangles", &[&sol.triangles.len()]),
            trf("{} iterations", &[&sol.iterations]),
        ]
    });
    module_frame::status(ui, look, plan, (said.0, &said.1), advice, &values);
}

/// The shared player, over the load from nothing to the whole of it.
fn load_bar(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    let label = format!("{} {} %", tr("Load"), (state.load_share() * 100.0).round());
    module_frame::player(ui, &look.palette, &mut state.player, RAMP, &label);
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
                    painter.circle(at + n * 8.0, 4.5, for_egui::color(p.surface_window), stroke);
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
    module_frame::panel(ui, look, tr("Plate"), |ui| {
        match drawn_view::shape_choice(ui, look, "stress-plate", true) {
            Some(ShapeChoice::Parametric) => state.use_parametric(),
            Some(ShapeChoice::Draw(start)) => state.draw_own(start),
            None => {}
        }
        let Some(draft) = state.draft.as_mut() else {
            return;
        };
        drawn_view::edit_button(ui, draft);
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

/// The lines of the outline, each with its condition.
fn lines_list(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    let p = &look.palette;
    eng::panel_header(ui, look, tr("Boundary lines"), |_| {});
    if state.setup.line_count() == 0 {
        let text = tr("Close the outline to give its lines a condition.");
        workspace::note(ui, p, text);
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
        let detail = condition_text(condition).unwrap_or_else(|| tr(Kind::Free.title()).to_owned());
        let on = state.selected == Some(index);
        let colour = kind_colour(p, condition);
        if module_frame::condition(ui, look, colour, &title, &detail, on) {
            state.selected = Some(index);
        }
    }
}

/// The condition of the line that is picked.
fn condition_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    let picked = state
        .selected
        .and_then(|i| Some((i, state.setup.line_at(i)?)));
    let Some((index, name)) = picked else {
        module_frame::panel(ui, look, tr("Condition"), |ui| {
            let text = tr("Pick a line here or on the drawing to hold it or load it.");
            module_frame::hint(ui, look, text);
        });
        return;
    };
    module_frame::panel(ui, look, &label(&name), |ui| {
        condition_editor(ui, look, state, index);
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
    module_frame::panel(ui, look, tr("Analysis"), |ui| {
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
        });
        ui.add_space(space::XS);
        ui.checkbox(&mut s.gravity, tr("Self weight"));
    });
}

fn results_panel(ui: &mut egui::Ui, look: &Look, state: &mut Stress) {
    eng::panel_header(ui, look, tr("Results"), |_| {});
    if let Outcome::Failed(why) = &state.outcome {
        module_frame::trouble(ui, look, &crate::engine_es::message(why));
    }
    let Some(solved) = state.shown().cloned() else {
        if state.solving() {
            workspace::note(ui, &look.palette, tr("Solving…"));
        }
        return;
    };
    let sol = &solved.solution;
    let moved = format!("{} mm", sig(sol.max_displacement * 1e3));
    figure(ui, look, tr("Largest von Mises"), &mpa(sol.max_von_mises));
    pv::safety_figure(ui, look, solved.safety());
    figure(ui, look, tr("Largest tension σ1"), &mpa(sol.max_principal));
    figure(
        ui,
        look,
        tr("Largest compression σ2"),
        &mpa(sol.min_principal),
    );
    figure(ui, look, tr("Largest displacement"), &moved);
    if sol.reactions.is_empty() {
        return;
    }
    workspace::heading(ui, look, tr("Reactions"));
    for r in &sol.reactions {
        let force = format!("x {} · y {}", newtons(r.force[0]), newtons(r.force[1]));
        figure(ui, look, &label(&r.name), &force);
    }
    let off = sol.imbalance[0].hypot(sol.imbalance[1]);
    figure(ui, look, tr("Imbalance"), &format!("{off:.1e} N"));
}
