// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of a heat study: a plate drawn with the temperature on it, a condition on each of its
//! lines, and the numbers beside it. Everything is solved again, on a worker, whenever
//! anything changes; the hole can be dragged and the lines picked on the drawing itself.

use super::drawn_view::{self, Drawn, ShapeChoice};
use super::module_frame::{self, Asked, Keep, Standing};
use super::plate_view::{self as pv, Geom, HOLE_LINE, Plate, View, label};
use super::structures::short;
use super::workspace::{self, Mode, Plan, figure};
use crate::heat::{EXAMPLES, Heat, Kind, MATERIALS, Outcome, Setup, Solved};
use crate::i18n::{tr, trf};
use crate::stage::Stage;
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, for_egui, space};
use vortia_fem::Condition;

/// Draws the window of the study. Returns the kind of study the person asked for instead.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Heat) -> Option<Mode> {
    state.tick(ui.ctx());
    let frames = state.shown().map_or(0, |s| s.frames());
    let plan = module_frame::plan(ui, frames > 1);
    drawing(ui, look, state, &plan);
    let standing = standing(state);
    let picked = module_frame::top(ui, look, &plan, Mode::Heat, &standing, &mut state.stage);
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
            "flow-vectors",
            tr("Heat flow"),
            &mut state.show_flux,
        );
        let examples: Vec<_> = EXAMPLES.iter().map(|e| (e.id, e.title, e.detail)).collect();
        asked = module_frame::keep(
            ui,
            look,
            &Keep {
                module: "heat",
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
        workspace::full_island(ui, look, "bottom", room, |ui| time_bar(ui, look, state));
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
fn standing(state: &Heat) -> Vec<Standing> {
    use nodalia_theme::engineering::steps::State::{Attention, Done, Running, Waiting};
    let s = &state.setup;
    let lines = s.line_count();
    let set = (0..lines)
        .filter_map(|i| s.condition(i))
        .filter(|c| *c != Condition::Insulated)
        .count();
    let material = MATERIALS.get(s.material).map_or("Custom", |(n, _)| *n);
    let kind = if s.transient {
        tr("In time")
    } else {
        tr("Steady")
    };
    let (solve, found) = match (&state.outcome, state.shown()) {
        _ if state.solving() => (Running, Waiting),
        (Outcome::Failed(_), _) => (Attention, Waiting),
        (_, Some(_)) => (Done, Done),
        _ => (Waiting, Waiting),
    };
    let result = state
        .shown()
        .map_or_else(String::new, |s| format!("{} °C", short(s.range.1)));
    vec![
        module_frame::shape_standing(lines, s.width, s.height),
        Standing::new(Stage::Material, Done, tr(material).to_owned()),
        module_frame::conditions_standing(set, lines),
        Standing::new(Stage::Analysis, solve, kind.to_owned()),
        Standing::new(
            Stage::Results,
            if result.is_empty() { found } else { Done },
            result,
        ),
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
    for_egui::color(match c {
        Condition::Insulated => p.text_tertiary,
        Condition::Temperature(_) => p.status_danger_fg,
        Condition::Flux(_) => p.status_warning_fg,
        Condition::Convection { .. } => p.status_info_fg,
    })
}

fn condition_text(c: Condition) -> Option<String> {
    match c {
        Condition::Insulated => None,
        Condition::Temperature(t) => Some(format!("{} °C", short(t))),
        Condition::Flux(q) => Some(format!("{} W/m²", short(q))),
        Condition::Convection { h, ambient } => {
            Some(format!("h {} · {} °C", short(h), short(ambient)))
        }
    }
}

fn drawing(ui: &mut egui::Ui, look: &Look, state: &mut Heat, plan: &Plan) {
    let p = &look.palette;
    let frames = state.shown().map_or(0, |s| s.frames());
    if frames > 1 {
        let dt = ui.input(|i| i.stable_dt);
        state.player.tick(dt, frames);
    }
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

    // --- the plate -------------------------------------------------------------------------
    let shown = state.shown().cloned();
    match &shown {
        Some(solved) => paint_field(&painter, &view, solved, state.player.frame),
        None => pv::blank(&painter, &view, &plate, p),
    }
    if let Some(solved) = &shown {
        if state.show_mesh {
            let sol = &solved.solution;
            let points: Vec<Pos2> = sol.points.iter().map(|q| view.at(*q)).collect();
            pv::mesh_lines(&painter, &points, &sol.triangles);
        }
        if state.show_flux {
            paint_flux(&painter, &view, solved, state.player.frame);
        }
    }
    pv::paint_hole(&painter, &view, &plate, p);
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

    if let Some(solved) = &shown {
        let (lo, hi) = solved.range;
        pv::legend(
            &painter,
            plan.clear,
            (&format!("{} °C", short(lo)), &format!("{} °C", short(hi))),
            p,
        );
        if let Some(pos) = hover.filter(|_| !state.dragging) {
            let [x, y] = view.world(pos);
            if let Some(t) = solved
                .solution
                .temperature_in(solved.field(state.player.frame), x, y)
            {
                pv::probe_tag(&painter, pos, format!("{} °C", short(t)), p);
            }
        }
    }
}

/// The temperature as colour, smooth between the points of the mesh.
fn paint_field(painter: &egui::Painter, view: &View, solved: &Solved, frame: usize) {
    let sol = &solved.solution;
    let (lo, hi) = solved.range;
    let span = (hi - lo).max(1e-12);
    let points: Vec<Pos2> = sol.points.iter().map(|q| view.at(*q)).collect();
    let colours = solved.field(frame).iter().map(|t| {
        let [r, g, b] = crate::fieldview::scale(((t - lo) / span) as f32);
        Color32::from_rgb(r, g, b)
    });
    pv::colour_mesh(painter, &points, colours, &sol.triangles);
}

/// The heat flux of a frame as arrows on a sparse set of triangles.
fn paint_flux(painter: &egui::Painter, view: &View, solved: &Solved, frame: usize) {
    let sol = &solved.solution;
    // The arrows keep the scale of the whole run, so they grow and fade as the heat moves.
    let peak = solved.flux_peak;
    if !(peak.is_finite() && peak > 0.0) {
        return;
    }
    let flux = solved.flux(frame);
    let stride = (sol.triangles.len() / 120).max(1);
    let colour = Color32::from_black_alpha(210);
    for (i, (tri, q)) in sol.triangles.iter().zip(&flux).enumerate() {
        if i % stride != 0 {
            continue;
        }
        let magnitude = q[0].hypot(q[1]);
        if magnitude < peak * 0.02 {
            continue;
        }
        let mut centre = [0.0, 0.0];
        for &v in tri {
            if let Some(pt) = sol.points.get(v) {
                centre[0] += pt[0] / 3.0;
                centre[1] += pt[1] / 3.0;
            }
        }
        let length = (6.0 + 22.0 * (magnitude / peak)) as f32;
        let dir = Vec2::new((q[0] / magnitude) as f32, (-q[1] / magnitude) as f32);
        let tail = view.at(centre) - dir * (length / 2.0);
        let head = tail + dir * length;
        pv::arrow(painter, tail, head, Stroke::new(1.4, colour));
    }
}
/// The bar at the bottom: what the solver is doing or why it refused, and the size of the mesh.
fn status(ui: &mut egui::Ui, look: &Look, state: &Heat, plan: &Plan) {
    let why = match &state.outcome {
        Outcome::Failed(why) => Some(why.as_str()),
        _ => None,
    };
    let said = module_frame::said(state.solving(), why, state.shown().is_some());
    let advice = if state.setup.drawn.is_none() && state.setup.has_hole() {
        tr("Drag the hole to move it. Pick a line to give it a condition.")
    } else {
        tr("Pick a line to give it a condition.")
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

/// The shared player over the frames of a transient run, and the time on show.
fn time_bar(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let Some(solved) = state.shown().cloned() else {
        return;
    };
    let at = state.player.frame.min(solved.frames().saturating_sub(1));
    module_frame::player(
        ui,
        &look.palette,
        &mut state.player,
        solved.frames(),
        &clock(solved.time(at)),
    );
}

/// A time in seconds as seconds, minutes, hours or days.
fn clock(seconds: f64) -> String {
    if seconds < 120.0 {
        format!("{} s", short(seconds))
    } else if seconds < 7200.0 {
        format!("{} min", short(seconds / 60.0))
    } else if seconds < 172_800.0 {
        format!("{} h", short(seconds / 3600.0))
    } else {
        format!("{} d", short(seconds / 86_400.0))
    }
}

// --- the panels ------------------------------------------------------------------------------

use pv::number;

fn plate_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    if state.setup.drawn.is_some() {
        drawn_panel(ui, look, state);
        return;
    }
    let mut choice = None;
    let s = &mut state.setup;
    pv::plate_section(
        ui,
        look,
        "heat-plate",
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
fn drawn_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    module_frame::panel(ui, look, tr("Plate"), |ui| {
        let choice = drawn_view::shape_choice(ui, look, "heat-plate", true);
        match choice {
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
        eng::properties(ui, "heat-plate-depth", |ui| {
            eng::property(ui, look, tr("Depth"), |ui| {
                number(ui, &mut s.thickness, 0.002, " m");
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

fn material_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    module_frame::panel(ui, look, tr("Material"), |ui| {
        let s = &mut state.setup;
        let custom = s.material >= MATERIALS.len();
        eng::properties(ui, "heat-material", |ui| {
            eng::property(ui, look, tr("Material"), |ui| {
                let shown = MATERIALS.get(s.material).map_or("Custom", |(n, _)| *n);
                egui::ComboBox::from_id_salt("vortia_heat_material")
                    .selected_text(tr(shown))
                    .show_ui(ui, |ui| {
                        for (i, (name, m)) in MATERIALS.iter().enumerate() {
                            if ui.selectable_label(s.material == i, tr(name)).clicked() {
                                if custom {
                                    s.custom = *m;
                                }
                                s.material = i;
                            }
                        }
                        if ui.selectable_label(custom, tr("Custom")).clicked() {
                            s.custom = s.properties();
                            s.material = MATERIALS.len();
                        }
                    });
            });
            let mut m = s.properties();
            let mut changed = false;
            eng::property(ui, look, tr("Conductivity"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.conductivity, 0.1, " W/(m·K)");
                } else {
                    eng::value(ui, look, &format!("{} W/(m·K)", short(m.conductivity)));
                }
            });
            eng::property(ui, look, tr("Density"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.density, 10.0, " kg/m³");
                } else {
                    eng::value(ui, look, &format!("{} kg/m³", short(m.density)));
                }
            });
            eng::property(ui, look, tr("Specific heat"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.specific_heat, 10.0, " J/(kg·K)");
                } else {
                    eng::value(ui, look, &format!("{} J/(kg·K)", short(m.specific_heat)));
                }
            });
            if changed {
                s.custom = m;
            }
            eng::property(ui, look, tr("Heat source"), |ui| {
                number(ui, &mut s.source, 1000.0, " W/m³");
            });
        });
    });
}

/// The lines of the outline, each with its condition.
fn lines_list(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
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
        let detail =
            condition_text(condition).unwrap_or_else(|| tr(Kind::Insulated.title()).to_owned());
        let on = state.selected == Some(index);
        let colour = kind_colour(p, condition);
        if module_frame::condition(ui, look, colour, &title, &detail, on) {
            state.selected = Some(index);
        }
    }
}

/// The condition of the line that is picked.
fn condition_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let picked = state
        .selected
        .and_then(|i| Some((i, state.setup.line_at(i)?)));
    let Some((index, name)) = picked else {
        module_frame::panel(ui, look, tr("Condition"), |ui| {
            let text = tr("Pick a line here or on the drawing to change its condition.");
            module_frame::hint(ui, look, text);
        });
        return;
    };
    module_frame::panel(ui, look, &label(&name), |ui| {
        condition_editor(ui, look, state, index);
    });
}

fn condition_editor(ui: &mut egui::Ui, look: &Look, state: &mut Heat, index: usize) {
    let Some(current) = state.setup.condition(index) else {
        return;
    };
    let mut next = current;
    eng::properties(ui, "heat-condition", |ui| {
        eng::property(ui, look, tr("Condition"), |ui| {
            egui::ComboBox::from_id_salt("vortia_heat_condition")
                .selected_text(tr(Kind::of(current).title()))
                .show_ui(ui, |ui| {
                    for kind in Kind::ALL {
                        if ui
                            .selectable_label(Kind::of(current) == kind, tr(kind.title()))
                            .clicked()
                        {
                            next = kind.convert(current);
                        }
                    }
                });
        });
        match &mut next {
            Condition::Insulated => {}
            Condition::Temperature(t) => {
                eng::property(ui, look, tr("Temperature"), |ui| {
                    number(ui, t, 0.5, " °C");
                });
            }
            Condition::Flux(q) => {
                eng::property(ui, look, tr("Heat flux in"), |ui| {
                    number(ui, q, 10.0, " W/m²");
                });
            }
            Condition::Convection { h, ambient } => {
                eng::property(ui, look, tr("Coefficient h"), |ui| {
                    number(ui, h, 0.5, " W/(m²·K)");
                });
                eng::property(ui, look, tr("Ambient"), |ui| {
                    number(ui, ambient, 0.5, " °C");
                });
            }
        }
    });
    if let Some(slot) = state.setup.condition_mut(index) {
        *slot = next;
    }
}

fn analysis_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    module_frame::panel(ui, look, tr("Analysis"), |ui| {
        let s = &mut state.setup;
        ui.horizontal(|ui| {
            if ui.selectable_label(!s.transient, tr("Steady")).clicked() {
                s.transient = false;
                state.player.rewind();
            }
            if ui.selectable_label(s.transient, tr("In time")).clicked() {
                s.transient = true;
            }
        });
        ui.add_space(space::XS);
        eng::properties(ui, "heat-analysis", |ui| {
            if s.transient {
                eng::property(ui, look, tr("Initial"), |ui| {
                    number(ui, &mut s.initial, 0.5, " °C");
                });
                eng::property(ui, look, tr("Duration"), |ui| {
                    number(ui, &mut s.duration, 10.0, " s");
                });
                eng::property(ui, look, tr("Steps"), |ui| {
                    ui.add(egui::DragValue::new(&mut s.steps).speed(1.0));
                });
            }
            pv::mesh_property(ui, look, "heat-analysis", &mut s.fineness);
        });
    });
}

fn results_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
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
    let degrees = |t: f64| format!("{} °C", short(t));
    figure(ui, look, tr("Lowest"), &degrees(solved.range.0));
    figure(ui, look, tr("Highest"), &degrees(solved.range.1));
    if let Some(balance) = &sol.balance {
        workspace::heading(ui, look, tr("Heat into the plate"));
        let watts = |q: f64| format!("{} W", short(q));
        if solved.setup.source != 0.0 {
            figure(ui, look, tr("Generated"), &watts(balance.generated));
        }
        for b in &balance.boundaries {
            figure(ui, look, &label(&b.name), &watts(b.heat));
        }
        let left = format!("{:.1e} W", balance.imbalance);
        figure(ui, look, tr("Imbalance"), &left);
    }
}
