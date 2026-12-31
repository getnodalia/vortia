// SPDX-License-Identifier: GPL-3.0-or-later
//! The Engineering tools: the calculators of `vortia-eng` as forms, on the same frame as the
//! studies. The list of tools on the left, the open one beside it with its numbers and its answer,
//! worked out again after every keystroke (each is a few microseconds).

use super::module_frame::{self as frame, hint, panel, trouble};
use super::module_start::link;
use super::workspace::{self, Mode, figure, island};
use super::{Tone, muted};
use crate::i18n::tr;
use crate::toolbox::{Toolbox, show_number};
use eframe::egui::{self, Pos2, Rect, RichText, vec2};
use nodalia_theme::engineering::{self as eng, Look, layout};
use nodalia_theme::{for_egui, space};
use vortia_eng::calc::{Group, Report};

/// The width of an input field, and of the unit after it.
const FIELD: f32 = 112.0;
const UNIT: f32 = 58.0;
/// The most the numbers and the answer take together: wider, a name is far from its value.
const WIDEST: f32 = 1040.0;

/// Draws the page. Returns the kind of study asked for.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, tools: &mut Toolbox) -> Option<Mode> {
    let plan = frame::plan(ui, false);
    ui.painter()
        .rect_filled(plan.full, 0, for_egui::color(look.palette.surface_window));
    let (mode, title) = workspace::mode_island(ui, look, plan.row, Mode::Tools);
    island(ui, look, "left", plan.left, |ui| list(ui, look, tools));
    let tool = tools.tool();
    workspace::title_island(ui, look, title, (tr(tool.title), tr(tool.summary)), |_| {});

    let room = Rect::from_min_max(
        Pos2::new(plan.left.right() + layout::GAP, plan.left.top()),
        plan.right.max,
    );
    let half = (room.width().min(WIDEST) - layout::GAP) / 2.0;
    let given = Rect::from_min_size(room.min, vec2(half, room.height()));
    let answer = given.translate(vec2(half + layout::GAP, 0.0));
    island(ui, look, "tool-inputs", given, |ui| inputs(ui, look, tools));
    let outcome = tools.evaluate(|label| tr(label).to_owned());
    island(ui, look, "tool-results", answer, |ui| match &outcome {
        Ok(report) => results(ui, look, report),
        Err(message) => panel(ui, look, tr("Results"), |ui| {
            trouble(ui, look, &crate::engine_es::message(message));
        }),
    });
    let standing = match &outcome {
        Ok(_) => (Tone::Success, tr("Worked out as you type")),
        Err(_) => (Tone::Danger, tr("Check the inputs")),
    };
    let checked = tr(
        "Closed-form and small-iteration engines, written for Vortia and checked against textbook tables.",
    );
    let group = tr(tool.group.title()).to_owned();
    frame::status(ui, look, &plan, standing, checked, &[group]);
    mode
}

fn list(ui: &mut egui::Ui, look: &Look, tools: &mut Toolbox) {
    ui.add(
        egui::TextEdit::singleline(&mut tools.filter)
            .frame(crate::app::field(ui))
            .hint_text(tr("Search tools"))
            .desired_width(ui.available_width() - 16.0),
    );
    let visible = tools.visible(|t| tr(t.title).to_owned());
    let open = tools.tool().id;
    let mut pick = None;
    for group in Group::ALL {
        let mut here = visible.iter().filter(|t| t.group == group).peekable();
        if here.peek().is_some() {
            workspace::heading(ui, look, tr(group.title()));
        }
        for tool in here {
            if frame::pick(ui, look, tr(tool.title), "", tool.id == open) {
                pick = Some(tool.id);
            }
        }
    }
    if visible.is_empty() {
        ui.add_space(space::SM);
        hint(ui, look, tr("No tool matches."));
    }
    if let Some(id) = pick {
        tools.select(id);
    }
}

fn inputs(ui: &mut egui::Ui, look: &Look, tools: &mut Toolbox) {
    let tool = tools.tool();
    let mut reset = false;
    eng::panel_header(ui, look, tr("Inputs"), |ui| {
        reset = link(ui, look, tr("Reset values"));
    });
    let quiet = muted(&look.palette);
    for (input, text) in tool.inputs.iter().zip(tools.fields_mut()) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let name = (ui.available_width() - FIELD - UNIT - 24.0).max(60.0);
            ui.allocate_ui_with_layout(
                vec2(name, 36.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(name);
                    let words = RichText::new(tr(input.label))
                        .font(eng::body())
                        .color(quiet);
                    ui.add(egui::Label::new(words).truncate());
                },
            );
            ui.add(
                egui::TextEdit::singleline(text)
                    .frame(crate::app::field(ui))
                    .font(eng::value_font())
                    .align(egui::Align2::RIGHT_CENTER)
                    .desired_width(FIELD),
            )
            .on_hover_text(tr(input.label));
            ui.label(RichText::new(tr(input.unit)).font(eng::body()).color(quiet));
        });
    }
    if reset {
        tools.reset();
    }
}

fn results(ui: &mut egui::Ui, look: &Look, report: &Report) {
    let p = &look.palette;
    eng::panel_header(ui, look, tr("Results"), |_| {});
    for row in &report.rows {
        let value = show_number(row.value);
        let value = match row.unit {
            "" => value,
            unit => format!("{value} {}", tr(unit)),
        };
        figure(ui, look, tr(row.label), &value);
    }
    for note in &report.notes {
        ui.add_space(space::SM);
        let calm = ["Regime:", "Subcritical", "Supercritical"]
            .iter()
            .any(|start| note.starts_with(start));
        let ink = for_egui::color(if calm {
            p.status_info_fg
        } else {
            p.status_warning_fg
        });
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(4, 0))
            .show(ui, |ui| {
                let words = RichText::new(tr(note)).font(eng::body()).color(ink);
                ui.add(egui::Label::new(words).wrap());
            });
    }
}

/// Every tool in the catalogue, for the tests of the page.
#[cfg(test)]
pub(super) fn all_ids() -> Vec<&'static str> {
    vortia_eng::calc::tools().iter().map(|t| t.id).collect()
}
