// SPDX-License-Identifier: GPL-3.0-or-later
//! The Engineering tools page of Home: the calculators of `vortia-eng` as forms. A list of
//! tools on the left, the open one on the right with its inputs, and its answer beneath, worked
//! out again after every keystroke (each is a few microseconds).

use crate::i18n::tr;
use crate::toolbox::{Toolbox, show_number};
use eframe::egui::{self, RichText};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{font_size, for_egui, space};
use vortia_eng::calc::{Group, Report};

/// The width of the list of tools.
const LIST_WIDTH: f32 = 320.0;
/// The width of an input field.
const FIELD_WIDTH: f32 = 112.0;

/// Draws the page. Returns whether the person asked to leave it.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, tools: &mut Toolbox) -> bool {
    super::module_bar::wide(ui, |ui| workspace(ui, look, tools))
}

fn workspace(ui: &mut egui::Ui, look: &Look, tools: &mut Toolbox) -> bool {
    let mut close = false;
    close |= super::module_bar::header(
        ui,
        look,
        "solver",
        tr("Engineering tools"),
        tr(
            "Closed-form and small-iteration engines, written for Vortia and checked against textbook tables.",
        ),
        |_| {},
    );
    ui.add_space(space::LG);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(LIST_WIDTH);
            list(ui, look, tools);
        });
        ui.add_space(space::LG);
        ui.vertical(|ui| {
            detail(ui, look, tools);
        });
    });
    close
}

fn list(ui: &mut egui::Ui, look: &Look, tools: &mut Toolbox) {
    let p = &look.palette;
    ui.add(
        egui::TextEdit::singleline(&mut tools.filter)
            .frame(crate::app::field(ui))
            .hint_text(tr("Search tools"))
            .desired_width(LIST_WIDTH),
    );
    ui.add_space(space::SM);
    let visible = tools.visible(|t| tr(t.title).to_owned());
    let open = tools.tool().id;
    let mut pick = None;
    egui::ScrollArea::vertical()
        .id_salt("vortia_tools_list")
        .max_height(
            (ui.ctx().content_rect().height() - ui.cursor().top() - space::LG).clamp(420.0, 1400.0),
        )
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for group in Group::ALL {
                let here: Vec<_> = visible.iter().filter(|t| t.group == group).collect();
                if here.is_empty() {
                    continue;
                }
                ui.add_space(space::XS);
                ui.label(
                    RichText::new(tr(group.title()))
                        .size(font_size::SMALL)
                        .strong()
                        .color(for_egui::color(p.text_secondary)),
                );
                for tool in here {
                    let row = list_row(ui, tool.id == open, tr(tool.title));
                    if row.clicked() {
                        pick = Some(tool.id);
                    }
                }
            }
            if visible.is_empty() {
                ui.label(
                    RichText::new(tr("No tool matches.")).color(for_egui::color(p.text_secondary)),
                );
            }
        });
    if let Some(id) = pick {
        tools.select(id);
    }
}

fn detail(ui: &mut egui::Ui, look: &Look, tools: &mut Toolbox) {
    let p = &look.palette;
    let tool = tools.tool();
    ui.label(
        RichText::new(tr(tool.title))
            .size(font_size::TITLE)
            .strong()
            .color(for_egui::color(p.text_primary)),
    );
    ui.add(
        egui::Label::new(RichText::new(tr(tool.summary)).color(for_egui::color(p.text_secondary)))
            .wrap(),
    );
    ui.add_space(space::MD);
    super::module_bar::section(ui, look, "tools-inputs", tr("Inputs"), |ui| {
        let fields = tools.fields_mut();
        eng::properties(ui, tool.id, |ui| {
            for (input, text) in tool.inputs.iter().zip(fields.iter_mut()) {
                eng::property(ui, look, tr(input.label), |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(text)
                                .frame(crate::app::field(ui))
                                .font(eng::value_font())
                                .align(egui::Align2::RIGHT_CENTER)
                                .desired_width(FIELD_WIDTH),
                        );
                        if !input.unit.is_empty() {
                            ui.label(
                                RichText::new(tr(input.unit))
                                    .color(for_egui::color(p.text_secondary)),
                            );
                        }
                    });
                });
            }
        });
        ui.add_space(space::SM);
        if ui.small_button(tr("Reset values")).clicked() {
            tools.reset();
        }
    });
    ui.add_space(space::MD);
    match tools.evaluate(|label| tr(label).to_owned()) {
        Ok(report) => results(ui, look, tool.id, &report),
        Err(message) => {
            super::module_bar::section(ui, look, "tools-results", tr("Results"), |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(crate::engine_es::message(&message))
                            .color(for_egui::color(p.status_danger_fg)),
                    )
                    .wrap(),
                );
            });
        }
    }
}

fn results(ui: &mut egui::Ui, look: &Look, id: &str, report: &Report) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "tools-results", tr("Results"), |ui| {
        eng::properties(ui, &format!("{id}-results"), |ui| {
            for row in &report.rows {
                eng::property(ui, look, tr(row.label), |ui| {
                    ui.horizontal(|ui| {
                        eng::value(ui, look, &show_number(row.value));
                        if !row.unit.is_empty() {
                            ui.label(
                                RichText::new(tr(row.unit))
                                    .color(for_egui::color(p.text_secondary)),
                            );
                        }
                    });
                });
            }
        });
    });
    for note in &report.notes {
        ui.add_space(space::SM);
        let calm = ["Regime:", "Subcritical", "Supercritical"]
            .iter()
            .any(|start| note.starts_with(start));
        let colour = if calm {
            p.status_info_fg
        } else {
            p.status_warning_fg
        };
        ui.add(egui::Label::new(RichText::new(tr(note)).color(for_egui::color(colour))).wrap());
    }
}

/// Every tool in the catalogue, for the tests of the page.
#[cfg(test)]
pub(super) fn all_ids() -> Vec<&'static str> {
    vortia_eng::calc::tools().iter().map(|t| t.id).collect()
}

/// One row of the list: the name on the left, the open tool filled with the selection colour.
fn list_row(ui: &mut egui::Ui, selected: bool, text: &str) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(LIST_WIDTH, 28.0), egui::Sense::click());
    let visuals = ui.visuals();
    let fill = if selected {
        visuals.selection.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.weak_bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    let colour = if selected {
        visuals.selection.stroke.color
    } else {
        visuals.text_color()
    };
    ui.painter().rect_filled(rect, 8.0, fill);
    ui.painter().text(
        rect.left_center() + egui::vec2(space::SM, 0.0),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(font_size::BODY),
        colour,
    );
    response
}
