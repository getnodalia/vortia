// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of a study of a structure: a beam, frame or truss drawn with its supports and loads
//! over the whole window. The Model step draws it, builds it from its dimensions or takes it as
//! text; the Analysis step says what is found (forces, modes, buckling, the motion in time or under
//! an earthquake); the Results step has the reactions, the members and the modes. Everything is
//! solved again after every change.

use super::Tone;
use super::module_frame::{self, Standing};
use super::structures_cad as cad;
use super::workspace::{self, Mode, Plan, figure, figure_in};
use crate::i18n::{tr, trf};
use crate::space3d::SpaceView;
use crate::stage::Stage;
use crate::structures::{
    FileError, Glyph, Making, Outcome, Pt, Structures, View, axes, diagram_points, glyph,
    mode_amplitude, mode_curve, probe, scale,
};
use crate::structures_edit::{Editor, Event, Selection, Tool, grid_step};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look, steps};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_struct::{LoadKind, Model, Solution, examples};

/// Empty margin around the drawing, in points.
const MARGIN: f32 = 44.0;
/// The height of a plot over the player.
pub(super) const PLOT: f32 = 164.0;

/// Where a drawing goes: the whole of the window under the islands, and what they leave free.
#[derive(Clone, Copy)]
pub(super) struct Room {
    full: Rect,
    pub(super) clear: Rect,
}

impl Room {
    fn of(plan: &Plan) -> Self {
        Self {
            full: plan.full,
            clear: plan.clear,
        }
    }

    /// The drawing's surface: it takes the pointer wherever no island is.
    pub(super) fn surface(
        &self,
        ui: &mut egui::Ui,
        sense: egui::Sense,
    ) -> (egui::Response, egui::Painter) {
        (ui.allocate_rect(self.full, sense), ui.painter_at(self.full))
    }

    /// What the drawing shows, in the corner of it.
    pub(super) fn caption(&self, painter: &egui::Painter, p: &Palette, text: String) {
        painter.text(
            self.clear.left_top() + Vec2::new(6.0, 6.0),
            egui::Align2::LEFT_TOP,
            text,
            eng::caption(),
            for_egui::color(p.text_secondary),
        );
    }

    /// Why there is nothing to draw, in the middle of the drawing.
    pub(super) fn say(&self, ui: &egui::Ui, p: &Palette, text: String) {
        let painter = ui.painter_at(self.clear);
        let ink = for_egui::color(p.text_secondary);
        let width = (self.clear.width() - 48.0).max(80.0);
        let words = painter.layout(text, eng::body(), ink, width);
        painter.galley(self.clear.center() - words.size() / 2.0, words, ink);
    }
}

/// What moves in the drawing, and so what the island under it has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Moving {
    Nothing,
    /// A mode or a buckled shape swings.
    Swing,
    /// The motion in time, with the history of a node.
    Response,
    /// The shaking of the ground, with its spectrum.
    Quake,
}

/// Draws the window of the study. Returns the kind of study the person asked for instead.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Structures) -> Option<Mode> {
    let drawn = state.draft.is_some() || state.space_draft.is_some();
    let editing = state.stage == Stage::Geometry && drawn;
    if state.editor.on != editing {
        state.editor.on = editing;
        state.editor.from = None;
        state.editor.dragging = None;
        state.editor.cursor = None;
    }
    let moving = find(state);
    let plot = PLOT.min(ui.available_height() * 0.26);
    let bottom = match moving {
        Moving::Nothing => 0.0,
        Moving::Swing => module_frame::PLAYER,
        Moving::Response | Moving::Quake => module_frame::PLAYER + plot,
    };
    let plan = module_frame::plan_over(ui, bottom);
    let room = Room::of(&plan);
    if state.is_space() {
        super::structures_3d::drawing(ui, look, state, room);
    } else {
        drawing(ui, look, state, room);
    }
    let standing = standing(state);
    let picked = module_frame::top(
        ui,
        look,
        &plan,
        Mode::Structures,
        &standing,
        &mut state.stage,
    );
    workspace::island(ui, look, "left", plan.left, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        if state.stage == Stage::Geometry {
            tools_list(ui, look, state);
        } else {
            views_list(ui, look, state);
        }
        keep(ui, look, state);
    });
    workspace::island(ui, look, "right", plan.right, |ui| match state.stage {
        Stage::Results => results_panel(ui, look, state),
        Stage::Analysis => analysis_panel(ui, look, state),
        _ => model_panel(ui, look, state),
    });
    if let Some(room) = plan.bottom {
        workspace::full_island(ui, look, "bottom", room, |ui| {
            player(ui, look, state, moving, plot);
        });
    }
    status(ui, look, state, &plan);
    picked
}

/// Finds what the view on show needs, and says what of it moves.
fn find(state: &mut Structures) -> Moving {
    if state.stage == Stage::Geometry {
        return Moving::Nothing;
    }
    let when = |found: bool, moving: Moving| if found { moving } else { Moving::Nothing };
    if state.is_space() {
        return match state.space_view {
            SpaceView::Modes => {
                state.ensure_space_modes();
                when(matches!(state.space_modal, Some(Ok(_))), Moving::Swing)
            }
            SpaceView::Seismic => {
                state.ensure_space_quake();
                when(matches!(state.space_quake, Some(Ok(_))), Moving::Quake)
            }
            _ => Moving::Nothing,
        };
    }
    match state.view {
        View::Modes => {
            state.ensure_modes();
            when(matches!(state.modal, Some(Ok(_))), Moving::Swing)
        }
        View::Buckling => {
            state.ensure_buckling();
            let found = matches!(&state.buckling, Some(Ok(b)) if !b.modes.is_empty());
            when(found, Moving::Swing)
        }
        View::Response => {
            state.ensure_response();
            when(matches!(state.response, Some(Ok(_))), Moving::Response)
        }
        View::Seismic => {
            state.ensure_quake();
            when(matches!(state.quake, Some(Ok(_))), Moving::Quake)
        }
        _ => Moving::Nothing,
    }
}

/// The name of what is found, for the step and the drawing.
fn view_title(state: &Structures) -> &'static str {
    tr(if state.is_space() {
        state.space_view.title()
    } else {
        state.view.title()
    })
}

/// How many nodes and members the model has.
fn counts(state: &Structures) -> (usize, usize) {
    match (&state.space_draft, &state.draft) {
        (Some(m), _) => (m.nodes.len(), m.members.len()),
        (None, Some(m)) => (m.nodes.len(), m.members.len()),
        _ => (0, 0),
    }
}

/// The most a member uses of its yield, from 0 to 1 and beyond.
fn worst_use(state: &Structures) -> Option<f64> {
    let most = |v: f64| (v > 0.0).then_some(v);
    if let Some((_, s)) = state.solved_space() {
        return most(s.members.iter().fold(0.0, |b, m| m.utilisation.max(b)));
    }
    let (_, s) = state.solved()?;
    most(
        s.members
            .iter()
            .filter_map(|m| m.utilisation)
            .fold(0.0, f64::max),
    )
}

/// How each step of the study stands.
fn standing(state: &Structures) -> Vec<Standing> {
    use steps::State::{Attention, Done, Waiting};
    let (nodes, members) = counts(state);
    let failed = matches!(&state.outcome, Outcome::Failed(why) if !why.is_empty());
    let solved = state.solved().is_some() || state.solved_space().is_some();
    let model = if nodes == 0 { Waiting } else { Done };
    let analysis = match (solved, failed && nodes > 0) {
        (true, _) => Done,
        (false, true) => Attention,
        _ => Waiting,
    };
    let result = match worst_use(state).filter(|_| solved) {
        Some(most) => format!("{:.0} %", most * 100.0),
        None if solved => tr("Solved").to_owned(),
        None => String::new(),
    };
    vec![
        Standing {
            icon: "beam",
            name: tr("Model"),
            ..Standing::new(
                Stage::Geometry,
                model,
                trf("{} nodes · {} members", &[&nodes, &members]),
            )
        },
        Standing::new(Stage::Analysis, analysis, view_title(state).to_owned()),
        Standing::new(Stage::Results, if solved { Done } else { Waiting }, result),
    ]
}

/// The bar at the bottom: how the structure stands, what the tool in hand does and its numbers.
fn status(ui: &mut egui::Ui, look: &Look, state: &Structures, plan: &Plan) {
    let solved = state.solved().is_some() || state.solved_space().is_some();
    let (nodes, members) = counts(state);
    let said = match &state.outcome {
        _ if nodes == 0 => (Tone::Warning, tr("Nothing drawn yet").to_owned()),
        Outcome::Failed(why) if !why.is_empty() => (Tone::Danger, crate::engine_es::message(why)),
        _ if solved => (Tone::Success, tr("Solved").to_owned()),
        _ => (Tone::Warning, tr("Not solved yet").to_owned()),
    };
    let advice = if state.stage == Stage::Geometry {
        tr(state.editor.tool.hint_for(state.is_space()))
    } else if state.is_space() {
        tr("Drag to turn, Shift-drag to slide, scroll to zoom, double-click to reset.")
    } else {
        ""
    };
    let mut values = Vec::new();
    if let Some([x, y]) = state.editor.cursor.filter(|_| !state.is_space()) {
        values.push(format!("x {x:.3}  y {y:.3} m"));
    }
    values.push(trf("{} nodes · {} members", &[&nodes, &members]));
    module_frame::status(ui, look, plan, (said.0, &said.1), advice, &values);
}

// --- the island on the left ------------------------------------------------------------------

/// The tools that draw the structure, and what of the drawing is on show.
fn tools_list(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let space = state.is_space();
    eng::panel_header(ui, look, tr("Draw"), |_| {});
    for tool in cad::tools(space) {
        let on = state.editor.tool == *tool;
        if module_frame::choice(ui, look, tool.icon(), tr(tool.title()), "", on) {
            state.editor.tool = *tool;
            state.editor.from = None;
            state.editor.dragging = None;
            state.making = Making::Drawing;
        }
    }
    ui.add_enabled_ui(state.editor.can_undo(), |ui| {
        if module_frame::choice(ui, look, "undo", tr("Undo"), "", false) {
            state.undo();
        }
    });
    workspace::heading(ui, look, tr("In the view"));
    if !space {
        module_frame::eye(ui, look, "grid", tr("Grid"), &mut state.editor.grid);
        module_frame::eye(
            ui,
            look,
            "snap",
            tr("Snap to the grid"),
            &mut state.editor.snap,
        );
    }
    module_frame::eye(
        ui,
        look,
        "flow-profile",
        tr("Diagram while drawing"),
        &mut state.live,
    );
}

/// What can be found of the structure, one of them on show.
fn views_list(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    eng::panel_header(ui, look, tr("Forces and shape"), |_| {});
    if state.is_space() {
        let still = |v: &&SpaceView| !matches!(v, SpaceView::Modes | SpaceView::Seismic);
        for view in SpaceView::ALL.iter().filter(still) {
            if module_frame::pick(ui, look, tr(view.title()), "", state.space_view == *view) {
                state.space_view = *view;
            }
        }
        workspace::heading(ui, look, tr("Motion"));
        for view in [SpaceView::Modes, SpaceView::Seismic] {
            if module_frame::pick(ui, look, tr(view.title()), "", state.space_view == view) {
                state.space_view = view;
            }
        }
        return;
    }
    for view in View::ALL.iter().filter(|v| v.is_still()) {
        if module_frame::pick(ui, look, tr(view.title()), "", state.view == *view) {
            state.view = *view;
        }
    }
    workspace::heading(ui, look, tr("Stability and motion"));
    for view in View::ALL.iter().filter(|v| !v.is_still()) {
        if module_frame::pick(ui, look, tr(view.title()), "", state.view == *view) {
            state.view = *view;
        }
    }
}

/// The rows of what is kept: the file, a new model, the studies and the examples.
fn keep(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    use eng::menu;
    workspace::heading(ui, look, tr("Keep"));
    if module_frame::choice(ui, look, "save", tr("Save"), "", false) {
        save(state);
    }
    let new = module_frame::choices(ui, look, "plus", tr("New"), |ui, picked| {
        for (space, name) in [(false, "Plane model"), (true, "Space model")] {
            if menu::item(ui, look, &menu::Item::new(tr(name))).clicked() {
                *picked = Some(space);
                ui.close();
            }
        }
    });
    if module_frame::choice(ui, look, "folder", tr("Studies"), "", false) {
        state.start = true;
    }
    let example = module_frame::choices(ui, look, "flow-report", tr("Examples"), |ui, picked| {
        let mut list = |ui: &mut egui::Ui, title: &str, examples: &[examples::Example]| {
            menu::heading(ui, look, title);
            for e in examples {
                if menu::item(ui, look, &menu::Item::new(tr(e.title))).clicked() {
                    *picked = Some(e.id);
                    ui.close();
                }
            }
        };
        list(ui, tr("Plane frames"), examples::ALL);
        list(ui, tr("Space frames"), examples::SPACE);
    });
    if let Some(space) = new {
        state.new_blank(space);
    }
    if let Some(id) = example {
        state.load_example(id);
    }
}

/// Saves the model where it is, or where the person says when it has no file yet.
fn save(state: &mut Structures) {
    if state.file.trim().is_empty() {
        match crate::openfile::pick_save(&format!("{}.vor", tr("Structure"))) {
            Ok(Some(path)) => state.file = path.to_string_lossy().into_owned(),
            Ok(None) => return,
            Err(()) => {
                // No dialog on this desktop: the path is typed beside the text.
                state.stage = Stage::Geometry;
                state.making = Making::Text;
            }
        }
    }
    state.notice = state.save_file().err().map(|e| file_message(&e));
}

// --- the island on the right -----------------------------------------------------------------

/// The Model step: the three ways of making a structure.
fn model_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    eng::panel_header(ui, look, tr("Model"), |_| {});
    let ways = Making::ALL.map(|m| (m.id(), tr(m.title())));
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        let now = state.making.id();
        if let Some(id) = eng::home::switch(ui, look, now, &ways, |_, _| {})
            && let Some(way) = Making::ALL.into_iter().find(|m| m.id() == id)
        {
            state.making = way;
        }
    });
    ui.add_space(space::SM);
    match state.making {
        Making::Drawing => {
            let space = state.is_space();
            if cad::has_options(state.editor.tool, space) {
                cad::options(ui, look, state, space);
            }
            if !space && state.draft.is_some() {
                cad::inspector(ui, look, state);
            } else if !cad::has_options(state.editor.tool, space) {
                module_frame::panel(ui, look, tr(state.editor.tool.title()), |ui| {
                    module_frame::hint(ui, look, tr(state.editor.tool.hint_for(space)));
                });
            }
        }
        Making::Dimensions => super::structures_build::section(ui, look, state),
        Making::Text => editor(ui, look, state),
    }
    trouble(ui, look, state);
    solve_prompt(ui, look, state);
}

/// What is wrong with the model, or with the file it was read from.
fn trouble(ui: &mut egui::Ui, look: &Look, state: &Structures) {
    let failed = match &state.outcome {
        Outcome::Failed(why) if !why.is_empty() && counts(state).0 > 0 => Some(why),
        _ => None,
    };
    for why in state.notice.iter().chain(failed) {
        ui.add_space(space::XS);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            module_frame::trouble(ui, look, &crate::engine_es::message(why));
        });
    }
}

/// A model too big to solve on every keystroke says so, with the button that solves it.
fn solve_prompt(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let nodes = match &state.outcome {
        Outcome::Waiting(m) => m.nodes.len(),
        Outcome::SpaceWaiting(m) => m.nodes.len(),
        _ => return,
    };
    module_frame::panel(ui, look, tr("Solve"), |ui| {
        let words = trf(
            "This model has {} nodes: it is solved when you ask, not on every keystroke.",
            &[&nodes],
        );
        module_frame::hint(ui, look, &words);
        ui.add_space(space::XS);
        if super::accent_button(ui, &look.palette, tr("Solve")).clicked() {
            state.solve_now();
        }
    });
}

/// The model as text, with the file it is kept in.
fn editor(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let hint = if state.is_space() {
        tr(
            "A space frame starts with the line space. Nodes take x y z with y up; members may be rolled about their axis. Loads are in kN, kN/m and kN·m, along the global axes when a load says global.",
        )
    } else {
        tr(
            "One statement per line: node, member, support, load, section, material, mass. Units are kN, m, GPa, MPa, mm and kg. Member loads follow the member: a downward load on a beam drawn left to right is negative.",
        )
    };
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.vertical(|ui| {
            let width = ui.available_width() - 4.0;
            ui.set_width(width);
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
                            .font(eng::value_font())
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
            ui.add(
                egui::TextEdit::singleline(&mut state.file)
                    .frame(crate::app::field(ui))
                    .hint_text(tr("A .vor, .bdf or .inp file"))
                    .desired_width(width),
            );
            ui.horizontal(|ui| {
                if ui.button(tr("Open")).clicked() {
                    let path = std::path::PathBuf::from(state.file.trim());
                    state.notice = state.open_file(&path).err().map(|e| file_message(&e));
                }
                if ui.button(tr("Save")).clicked() {
                    save(state);
                }
            });
            ui.add_space(space::SM);
            module_frame::hint(ui, look, hint);
        });
    });
}

/// The Analysis step: what is asked of the solver for the view on show.
fn analysis_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let space = state.is_space();
    if space {
        match state.space_view {
            SpaceView::Modes => modes_hint(ui, look),
            SpaceView::Seismic => super::structures_3d_dynamics::quake_setup(ui, look, state),
            _ => module_frame::panel(ui, look, view_title(state), |ui| {
                module_frame::hint(ui, look, tr("Linear elastic, with small displacements."));
            }),
        }
    } else {
        match state.view {
            View::Modes => modes_hint(ui, look),
            View::Buckling => module_frame::panel(ui, look, tr("Buckling"), |ui| {
                module_frame::hint(ui, look, tr(BUCKLING));
            }),
            View::Response => super::structures_response::setup(ui, look, state),
            View::Seismic => super::structures_seismic::setup(ui, look, state),
            _ => module_frame::panel(ui, look, view_title(state), |ui| {
                let mut second = state.second_order;
                eng::properties(ui, "st-second", |ui| {
                    eng::property(ui, look, tr("Second order"), |ui| {
                        ui.checkbox(&mut second, "");
                    });
                });
                if second != state.second_order {
                    state.set_second_order(second);
                }
                module_frame::hint(
                    ui,
                    look,
                    tr("The equilibrium is found on the deformed shape, as slender frames need."),
                );
            }),
        }
    }
    trouble(ui, look, state);
    if let Some(why) = refused(state) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            module_frame::trouble(ui, look, &why);
        });
    }
    solve_prompt(ui, look, state);
}

/// Why what the view on show asks for could not be found.
fn refused(state: &Structures) -> Option<String> {
    let why = if state.is_space() {
        match state.space_view {
            SpaceView::Modes => state.space_modal.as_ref()?.as_ref().err(),
            SpaceView::Seismic => state.space_quake.as_ref()?.as_ref().err(),
            _ => None,
        }
    } else {
        match state.view {
            View::Modes => state.modal.as_ref()?.as_ref().err(),
            View::Buckling => match state.buckling.as_ref()? {
                Ok(found) if found.modes.is_empty() => found.notes.first(),
                Ok(_) => None,
                Err(why) => Some(why),
            },
            View::Response => state.response.as_ref()?.as_ref().err(),
            View::Seismic => state.quake.as_ref()?.as_ref().err(),
            _ => None,
        }
    };
    why.map(|w| crate::engine_es::message(w))
}

const BUCKLING: &str = "The loads of the model times the load factor buckle the structure. A load factor under 10 means the second-order effects matter; the Second order switch shows them.";

fn modes_hint(ui: &mut egui::Ui, look: &Look) {
    module_frame::panel(ui, look, tr("Natural modes"), |ui| {
        module_frame::hint(
            ui,
            look,
            tr(
                "Only the form of a mode and its frequency mean anything: the shape is drawn enlarged, and its swing is a picture of the motion, not its speed.",
            ),
        );
    });
}

/// The Results step: the numbers of the view on show.
fn results_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    if state.is_space() {
        match state.space_view {
            SpaceView::Modes => super::structures_3d_dynamics::modes_panel(ui, look, state),
            SpaceView::Seismic => super::structures_3d_dynamics::quake_panel(ui, look, state),
            _ => {
                let mut picked = state.picked;
                if let Some((model, solution)) = state.solved_space() {
                    super::structures_3d::tables(ui, look, model, solution, &mut picked);
                }
                state.picked = picked;
            }
        }
    } else {
        match state.view {
            View::Modes => modes_panel(ui, look, state),
            View::Buckling => buckling_panel(ui, look, state),
            View::Response => super::structures_response::panel(ui, look, state),
            View::Seismic => super::structures_seismic::panel(ui, look, state),
            _ => {
                let mut picked = state.picked;
                if let Some((model, solution)) = state.solved() {
                    tables(ui, look, model, solution, state.amplification, &mut picked);
                }
                state.picked = picked;
            }
        }
    }
    if state.solved().is_none() && state.solved_space().is_none() {
        module_frame::panel(ui, look, tr("Results"), |ui| {
            module_frame::hint(ui, look, &nothing_to_draw(state));
        });
    } else if let Some(why) = refused(state) {
        module_frame::panel(ui, look, view_title(state), |ui| {
            module_frame::trouble(ui, look, &why);
        });
    }
    solve_prompt(ui, look, state);
}

// --- the island at the bottom ----------------------------------------------------------------

fn player(ui: &mut egui::Ui, look: &Look, state: &mut Structures, moving: Moving, plot: f32) {
    let p = &look.palette;
    match moving {
        Moving::Nothing => {}
        Moving::Swing => {
            let degrees = format!("{}°", state.swing.frame * 360 / SWING_FRAMES);
            module_frame::player(ui, p, &mut state.swing, SWING_FRAMES, &degrees);
        }
        Moving::Response => super::structures_response::history_bar(ui, p, state, plot),
        Moving::Quake => {
            let (points, mode) = if state.is_space() {
                (
                    super::structures_3d_dynamics::spectrum_points(state),
                    state.space_quake_mode,
                )
            } else {
                (
                    super::structures_seismic::spectrum_points(state),
                    state.quake_mode,
                )
            };
            super::structures_seismic::spectrum_plot(
                ui,
                p,
                &state.quake_setup,
                &points,
                mode,
                plot,
            );
            let degrees = format!("{}°", state.shake.frame * 360 / SWING_FRAMES);
            module_frame::player(ui, p, &mut state.shake, SWING_FRAMES, &degrees);
        }
    }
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

fn drawing(ui: &mut egui::Ui, look: &Look, state: &mut Structures, room: Room) {
    let p = &look.palette;
    let drawing = state.stage == Stage::Geometry;
    if !drawing {
        match state.view {
            View::Modes => return modes_view(ui, p, state, room),
            View::Buckling => return buckling_view(ui, p, state, room),
            View::Response => return super::structures_response::show(ui, p, state, room),
            View::Seismic => return super::structures_seismic::show(ui, p, state, room),
            _ => {}
        }
    }
    // While it is drawn only the structure and its loads are on show, unless asked otherwise.
    let view = match state.view {
        _ if drawing && !state.live => View::Loads,
        view if !view.is_still() => View::Moment,
        view => view,
    };
    let picked = state.picked.filter(|_| state.stage == Stage::Results);
    let out = match (state.solved(), &state.draft) {
        (Some((model, solution)), _) => Some(canvas(
            ui,
            p,
            model,
            Some(solution),
            view,
            room,
            &state.editor,
            picked,
        )),
        (None, Some(model)) => Some(canvas(ui, p, model, None, view, room, &state.editor, None)),
        (None, None) => None,
    };
    let Some(out) = out else {
        room.say(ui, p, nothing_to_draw(state));
        return;
    };
    state.editor.cursor = out.cursor;
    if out.picked.is_some() {
        state.picked = out.picked;
        state.stage = Stage::Results;
    }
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

// --- the modes -------------------------------------------------------------------------------

/// The frames in one swing of a mode: a picture of the motion, not its pace.
pub(super) const SWING_FRAMES: usize = 60;
/// The frame where the shape is at its largest.
pub(crate) const SWING_PEAK: usize = SWING_FRAMES / 4;

/// How far a swing is from rest at the frame on show, from -1 to 1.
pub(super) fn swing(player: &crate::player::Player) -> f64 {
    ((player.frame as f64 / SWING_FRAMES as f64) * std::f64::consts::TAU).sin()
}

/// The structure swinging in the mode picked.
fn modes_view(ui: &mut egui::Ui, p: &Palette, state: &mut Structures, room: Room) {
    let dt = ui.input(|i| i.stable_dt);
    state.swing.tick(dt, SWING_FRAMES);
    let (Some((model, _)), Some(Ok(modal))) = (state.solved(), &state.modal) else {
        return room.say(
            ui,
            p,
            refused(state).unwrap_or_else(|| nothing_to_draw(state)),
        );
    };
    let shown = modal.modes.get(state.mode).map(|m| {
        let title = format!(
            "{} {} · {} Hz · {} s",
            tr("Mode"),
            m.number,
            short(m.frequency),
            short(m.period)
        );
        (&m.shape[..], title)
    });
    canvas_shape(ui, p, model, shown, swing(&state.swing), room);
}

/// The buckled shape swinging over the structure.
fn buckling_view(ui: &mut egui::Ui, p: &Palette, state: &mut Structures, room: Room) {
    let dt = ui.input(|i| i.stable_dt);
    state.swing.tick(dt, SWING_FRAMES);
    let found = match (state.solved(), &state.buckling) {
        (Some((model, _)), Some(Ok(found))) if !found.modes.is_empty() => Some((model, found)),
        _ => None,
    };
    let Some((model, found)) = found else {
        return room.say(
            ui,
            p,
            refused(state).unwrap_or_else(|| nothing_to_draw(state)),
        );
    };
    let shown = found.modes.get(state.buckling_mode).map(|m| {
        let title = format!(
            "{} {} · {} {}",
            tr("Buckling mode"),
            m.number,
            tr("load factor"),
            short(m.factor)
        );
        (&m.shape[..], title)
    });
    canvas_shape(ui, p, model, shown, swing(&state.swing), room);
}

/// The natural modes, one of them picked, and what it is.
fn modes_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let mut mode = state.mode;
    if let Some(Ok(modal)) = &state.modal {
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
            let share = |axis: usize| {
                let v = m.mass_ratio.get(axis).copied().unwrap_or(0.0);
                format!("{:.1} %", v * 100.0)
            };
            figure(ui, look, tr("Mass moved along x"), &share(0));
            figure(ui, look, tr("Mass moved along y"), &share(1));
        }
        workspace::heading(ui, look, tr("Structure"));
        let mass = format!("{} kg", short(modal.total_mass));
        figure(ui, look, tr("Mass"), &mass);
        let all = |axis: usize| {
            let v = modal.cumulative.get(axis).copied().unwrap_or(0.0);
            format!("{:.0} %", v * 100.0)
        };
        figure(ui, look, tr("In these modes along x"), &all(0));
        figure(ui, look, tr("In these modes along y"), &all(1));
        notes(ui, look, &modal.notes);
    }
    state.mode = mode;
}

/// The load factors, one of them picked, and what every member carries.
fn buckling_panel(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let mut mode = state.buckling_mode;
    if let (Some((model, _)), Some(Ok(found))) = (state.solved(), &state.buckling)
        && !found.modes.is_empty()
    {
        eng::panel_header(ui, look, tr("Buckling load factors"), |_| {});
        ui.spacing_mut().item_spacing.y = 1.0;
        for (i, m) in found.modes.iter().enumerate() {
            let name = format!("{} {}", tr("Mode"), m.number);
            let value = format!("λ {}", short(m.factor));
            if module_frame::pick(ui, look, &name, &value, mode == i) {
                mode = i;
            }
        }
        ui.add_space(space::SM);
        module_frame::panel(ui, look, tr("Members"), |ui| {
            egui::Grid::new("vortia_structure_buckling_axial")
                .num_columns(3)
                .spacing([18.0, 4.0])
                .show(ui, |ui| {
                    for head in ["Member", "Axial force (kN)", "Euler load (kN)"] {
                        heading(ui, &look.palette, head);
                    }
                    ui.end_row();
                    for (m, r) in model.members.iter().zip(&found.members) {
                        ui.label(&m.name);
                        number(ui, short(r.axial / 1e3));
                        number(ui, r.euler.map_or_else(|| "–".into(), |e| short(e / 1e3)));
                        ui.end_row();
                    }
                });
        });
        notes(ui, look, &found.notes);
    }
    state.buckling_mode = mode;
}

/// What the engineer should know about a result, one line each.
pub(super) fn notes(ui: &mut egui::Ui, look: &Look, notes: &[String]) {
    for note in notes {
        ui.add_space(space::XS);
        workspace::note(ui, &look.palette, &crate::engine_es::message(note));
    }
}

/// The structure in one shape (a natural mode or a buckled one): the undeformed line faint,
/// the shape swinging over it, with `title` in the corner.
fn canvas_shape(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    shape: Option<(&[[f64; 3]], String)>,
    swing: f64,
    room: Room,
) {
    let (_, painter) = room.surface(ui, egui::Sense::hover());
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
    let fit = Fit::new(room.clear, cloud.into_iter());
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
    room.caption(&painter, p, title);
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
    /// The member clicked while the drawing only shows.
    picked: Option<usize>,
}

#[allow(clippy::too_many_arguments)]
fn canvas(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &Model,
    solution: Option<&Solution>,
    view: View,
    room: Room,
    editor: &Editor,
    picked: Option<usize>,
) -> CanvasOut {
    let sense = if editor.on {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let (response, painter) = room.surface(ui, sense);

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
    let fit = Fit::new(room.clear, cloud.into_iter());
    let step = grid_step(crate::structures::extent(model));

    if editor.on && editor.grid {
        draw_grid(&painter, p, &fit, room.full, step);
    }
    if let Some(i) = picked {
        draw_halo(&painter, p, model, &fit, i, 0.35);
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
        let title = format!("{} ({})", tr(view.title()), scale_text);
        room.caption(&painter, p, title);
    }

    let mut out = CanvasOut {
        events: Vec::new(),
        reach: 14.0 / fit.scale,
        step: if editor.snap { step } else { 0.0 },
        bounds,
        cursor: None,
        picked: None,
    };
    match (editor.on, solution) {
        (true, _) => {
            edit_overlay(ui, &response, &painter, p, model, &fit, editor, &mut out);
        }
        (false, Some(solution)) => {
            let under = hover(&response, &painter, p, model, solution, &fit);
            out.picked = under.filter(|_| response.clicked());
        }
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

/// A member with a band of the accent behind it, faint or strong.
fn draw_halo(
    painter: &egui::Painter,
    p: &Palette,
    model: &Model,
    fit: &Fit,
    member: usize,
    strength: f32,
) {
    let ends = model
        .members
        .get(member)
        .and_then(|m| Some((model.nodes.get(m.start)?, model.nodes.get(m.end)?)));
    if let Some((a, b)) = ends {
        painter.line_segment(
            [fit.to_screen([a.x, a.y]), fit.to_screen([b.x, b.y])],
            Stroke::new(
                9.0,
                for_egui::color(p.accent_default).gamma_multiply(strength),
            ),
        );
    }
}

/// Faint dots on the grid the nodes snap to.
fn draw_grid(painter: &egui::Painter, p: &Palette, fit: &Fit, over: Rect, step: f64) {
    let lo = fit.to_world(over.left_bottom());
    let hi = fit.to_world(over.right_top());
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

/// What the diagrams say under the pointer. Returns the member it is on.
fn hover(
    response: &egui::Response,
    painter: &egui::Painter,
    p: &Palette,
    model: &Model,
    solution: &Solution,
    fit: &Fit,
) -> Option<usize> {
    let pointer = response.hover_pos()?;
    let reach = 14.0 / fit.scale;
    let hit = probe(model, solution, fit.to_world(pointer), reach)?;
    let m = model.members.get(hit.member)?;
    let r = solution.members.get(hit.member)?;
    let a = model.nodes.get(m.start)?;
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
    Some(hit.member)
}

// --- the tables ------------------------------------------------------------------------------

/// The reactions, and the members with the one picked in full.
fn tables(
    ui: &mut egui::Ui,
    look: &Look,
    model: &Model,
    solution: &Solution,
    amplification: Option<f64>,
    picked: &mut Option<usize>,
) {
    let rows: Vec<Reaction> = solution
        .reactions
        .iter()
        .map(|r| {
            let name = model.nodes.get(r.node).map_or("?", |n| n.name.as_str());
            let held = |i: usize| match (r.f.get(i), r.held.get(i)) {
                (Some(v), Some(true)) => Some(*v),
                _ => None,
            };
            (name, [held(0), held(1), held(2)])
        })
        .collect();
    module_frame::panel(ui, look, tr("Reactions"), |ui| {
        let heads = ["Node", "Fx (kN)", "Fy (kN)", "Mz (kN·m)"];
        reactions(ui, look, "plane", &heads, &rows);
    });
    let list: Vec<(&str, Option<f64>)> = model
        .members
        .iter()
        .zip(&solution.members)
        .map(|(m, r)| (m.name.as_str(), r.utilisation))
        .collect();
    members(ui, look, &list, picked, |ui, i| {
        let Some(r) = solution.members.get(i) else {
            return;
        };
        let e = &r.extremes;
        let between = |lo: f64, hi: f64| format!("{} … {}", short(lo / 1e3), short(hi / 1e3));
        figure(ui, look, tr("Length"), &format!("{} m", short(r.length)));
        let axial = format!("{} kN", between(e.n_min.value, e.n_max.value));
        figure(ui, look, tr("Axial force"), &axial);
        let shear = e.v_max.value.abs().max(e.v_min.value.abs()) / 1e3;
        figure(ui, look, tr("Shear force"), &format!("{} kN", short(shear)));
        let moment = format!("{} kN·m", between(e.m_min.value, e.m_max.value));
        figure(ui, look, tr("Bending moment"), &moment);
        let moved = format!("{} mm", short(e.defl.value * 1e3));
        figure(ui, look, tr("Deflection"), &moved);
        let stress = format!("{} MPa", short(r.max_stress / 1e6));
        figure(ui, look, tr("Stress"), &stress);
        used(ui, look, r.utilisation);
    });
    if let Some(a) = amplification {
        figure(
            ui,
            look,
            tr("Second order against first"),
            &format!("× {a:.3}"),
        );
    }
    balance(
        ui,
        look,
        &solution.residual,
        solution.tolerance * solution.scale.max(1.0),
    );
    notes(ui, look, &solution.notes);
}

/// A support's name and what it pushes back with (N, N·m); none where it holds nothing.
pub(super) type Reaction<'a> = (&'a str, [Option<f64>; 3]);

pub(super) fn reactions(
    ui: &mut egui::Ui,
    look: &Look,
    id: &str,
    heads: &[&'static str; 4],
    rows: &[Reaction],
) {
    let p = &look.palette;
    egui::Grid::new(("vortia_structure_reactions", id))
        .num_columns(4)
        .min_row_height(26.0)
        .spacing([18.0, 0.0])
        .show(ui, |ui| {
            for head in heads {
                heading(ui, p, head);
            }
            ui.end_row();
            for (name, values) in rows {
                ui.label(*name);
                for value in values {
                    match value.filter(|v| v.abs() >= 1e-6) {
                        Some(v) => number(ui, short(v / 1e3)),
                        None => {
                            let nothing = if value.is_some() { "0" } else { "–" };
                            let ink = for_egui::color(p.text_tertiary);
                            ui.label(RichText::new(nothing).font(eng::value_font()).color(ink));
                        }
                    }
                }
                ui.end_row();
            }
        });
}

/// The members with how much of the yield each uses, and the figures of the one picked under it.
/// The hardest worked is picked until the person picks another.
pub(super) fn members(
    ui: &mut egui::Ui,
    look: &Look,
    list: &[(&str, Option<f64>)],
    picked: &mut Option<usize>,
    details: impl Fn(&mut egui::Ui, usize),
) {
    let hardest = || {
        list.iter()
            .enumerate()
            .max_by(|a, b| a.1.1.unwrap_or(0.0).total_cmp(&b.1.1.unwrap_or(0.0)))
            .map(|(i, _)| i)
    };
    let open = picked.filter(|i| *i < list.len()).or_else(hardest);
    eng::panel_header(ui, look, tr("Members"), |_| {});
    let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 1.0);
    for (i, (name, uses)) in list.iter().enumerate() {
        let value = uses
            .filter(|u| *u > 0.0)
            .map_or_else(String::new, |u| format!("{:.0} %", u * 100.0));
        if module_frame::pick(ui, look, name, &value, open == Some(i)) {
            *picked = Some(i);
        }
        if open == Some(i) {
            ui.indent(("vortia-member", i), |ui| details(ui, i));
        }
    }
    ui.spacing_mut().item_spacing.y = spacing;
    ui.add_space(space::SM);
}

/// How much of its yield a member uses, in the colour of how that is.
pub(super) fn used(ui: &mut egui::Ui, look: &Look, utilisation: Option<f64>) {
    let Some(u) = utilisation.filter(|u| *u > 0.0) else {
        return;
    };
    let p = &look.palette;
    let ink = for_egui::color(if u > 1.0 {
        p.status_danger_fg
    } else if u > 0.8 {
        p.status_warning_fg
    } else {
        p.status_success_fg
    });
    figure_in(
        ui,
        look,
        tr("Use of yield"),
        &format!("{:.0} %", u * 100.0),
        ink,
    );
}

/// Whether the loads and the reactions balance.
pub(super) fn balance(ui: &mut egui::Ui, look: &Look, residual: &[f64], allowed: f64) {
    let worst = residual.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let words = if worst <= allowed {
        tr("Equilibrium check passed: the loads and the reactions balance.").to_owned()
    } else {
        trf(
            "Equilibrium check failed: {} N out of balance.",
            &[&short(worst)],
        )
    };
    if worst <= allowed {
        workspace::note(ui, &look.palette, &words);
    } else {
        module_frame::trouble(ui, look, &words);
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
