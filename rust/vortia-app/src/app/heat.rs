// SPDX-License-Identifier: GPL-3.0-or-later
//! The Heat page of Home: a plate drawn with the temperature on it, a condition on each of its
//! lines, and the numbers beside it. Everything is solved again, on a worker, whenever
//! anything changes; the hole can be dragged and the lines picked on the drawing itself.

use super::drawn_view::{self, Drawn, ShapeChoice};
use super::plate_view::{self as pv, Geom, HOLE_LINE, Plate, View, label};
use super::structures::short;
use crate::heat::{EXAMPLES, Heat, Kind, MATERIALS, Outcome, Setup, Solved};
use crate::i18n::tr;
use eframe::egui::{self, Align, Color32, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_fem::Condition;

/// The least height of the drawing, however short the window.
const CANVAS_MIN: f32 = 420.0;

/// Draws the page. Returns whether the person asked to leave it.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Heat) -> bool {
    state.tick(ui.ctx());
    super::module_bar::wide(ui, |ui| workspace(ui, look, state))
}

fn workspace(ui: &mut egui::Ui, look: &Look, state: &mut Heat) -> bool {
    let mut close = false;
    let mut pick = None;
    let mut save = false;
    let mut send = None;
    let mut list_asked = false;
    close |= super::module_bar::header(
        ui,
        look,
        "temperature",
        tr("Heat"),
        tr("Conduction in a plate, steady or in time"),
        |ui| {
            let list: Vec<_> = EXAMPLES.iter().map(|e| (e.id, e.title, e.detail)).collect();
            pick = pv::examples_menu(ui, "vortia_heat_examples", state.example, &list);
            if state.setup.drawn.is_some()
                && let Some(to) = super::studies::study_menu(ui, "heat")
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
                .id_salt("vortia_heat_panel")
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

fn drawing(ui: &mut egui::Ui, look: &Look, state: &mut Heat, height: f32) {
    if let Some(draft) = state.draft.as_mut().filter(|d| d.editing) {
        drawn_view::editor_canvas(ui, draft, height);
        return;
    }
    let p = &look.palette;
    let frames = state.shown().map_or(0, |s| s.frames());
    let timeline = frames > 1;
    if timeline {
        let dt = ui.input(|i| i.stable_dt);
        state.player.tick(dt, frames);
    }
    let bar = if timeline { 64.0 } else { 0.0 };
    let width = ui.available_width().max(320.0);
    let (response, painter) = ui.allocate_painter(
        Vec2::new(width, (height - bar).max(300.0)),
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
            response.rect,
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
    status(&painter, response.rect, state, p);
    if timeline {
        time_bar(ui, look, state);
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
/// A word in the corner on what the solver is doing, or why it refused.
fn status(painter: &egui::Painter, rect: egui::Rect, state: &Heat, p: &Palette) {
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
                tr("Drag the hole to move it. Pick a line to give it a condition.")
            } else {
                tr("Pick a line to give it a condition.")
            };
            (hint.to_owned(), for_egui::color(p.text_tertiary))
        }
    };
    pv::corner_note(painter, rect, text, colour);
}
/// The shared player over the frames of a transient run, and the time on show.
fn time_bar(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let Some(solved) = state.shown().cloned() else {
        return;
    };
    ui.add_space(space::SM);
    let at = state.player.frame.min(solved.frames().saturating_sub(1));
    crate::player::bar(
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

fn side_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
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
    super::module_bar::section(ui, look, "heat-plate", tr("Plate"), |ui| {
        let choice = drawn_view::shape_choice(ui, look, "heat-plate", true);
        match choice {
            Some(ShapeChoice::Parametric) => state.use_parametric(),
            Some(ShapeChoice::Draw(start)) => state.draw_own(start),
            None => {}
        }
        let Some(draft) = state.draft.as_mut() else {
            return;
        };
        drawn_view::shape_editor(ui, look, "heat-plate", draft);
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
    super::module_bar::section(ui, look, "heat-material", tr("Material"), |ui| {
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

fn lines_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "heat-lines", tr("Boundary lines"), |ui| {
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
                condition_text(condition).unwrap_or_else(|| tr(Kind::Insulated.title()).to_owned());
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
                            "Pick a line here or on the drawing to change its condition.",
                        ))
                        .color(for_egui::color(p.text_secondary)),
                    )
                    .wrap(),
                );
            }
        }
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
    super::module_bar::section(ui, look, "heat-analysis", tr("Analysis"), |ui| {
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
        ui.add_space(space::XS);
        ui.horizontal(|ui| {
            ui.checkbox(&mut state.show_mesh, tr("Show mesh"));
            ui.checkbox(&mut state.show_flux, tr("Show heat flow"));
        });
    });
}

fn results_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "heat-results", tr("Results"), |ui| {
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
        eng::properties(ui, "heat-results", |ui| {
            eng::property(ui, look, tr("Lowest"), |ui| {
                eng::value(ui, look, &format!("{} °C", short(solved.range.0)));
            });
            eng::property(ui, look, tr("Highest"), |ui| {
                eng::value(ui, look, &format!("{} °C", short(solved.range.1)));
            });
            eng::property(ui, look, tr("Triangles"), |ui| {
                eng::value(ui, look, &sol.triangles.len().to_string());
            });
            eng::property(ui, look, tr("Iterations"), |ui| {
                eng::value(ui, look, &sol.iterations.to_string());
            });
        });
        if let Some(balance) = &sol.balance {
            ui.add_space(space::SM);
            ui.label(
                RichText::new(tr("Heat into the plate"))
                    .size(font_size::SMALL)
                    .color(for_egui::color(p.text_tertiary)),
            );
            egui::Grid::new("vortia_heat_balance")
                .num_columns(2)
                .spacing([20.0, 2.0])
                .show(ui, |ui| {
                    if solved.setup.source != 0.0 {
                        ui.label(tr("Generated"));
                        ui.monospace(format!("{} W", short(balance.generated)));
                        ui.end_row();
                    }
                    for b in &balance.boundaries {
                        ui.label(label(&b.name));
                        ui.monospace(format!("{} W", short(b.heat)));
                        ui.end_row();
                    }
                    ui.label(
                        RichText::new(tr("Imbalance")).color(for_egui::color(p.text_secondary)),
                    );
                    ui.monospace(format!("{:.1e} W", balance.imbalance));
                    ui.end_row();
                });
        }
    });
}
