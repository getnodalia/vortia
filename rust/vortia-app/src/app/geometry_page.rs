// SPDX-License-Identifier: GPL-3.0-or-later
//! A geometry or a mesh that was opened to look at, on the same frame as a case: the picture fills
//! the window, what the file is on the left and, for a mesh, the case it can become on the right.

use std::path::PathBuf;

use eframe::egui::{self, Rect, RichText};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{for_egui, space};

use super::module_frame::{status, trouble};
use super::shell::stl_lines;
use super::workspace::{self, Mode, Side, island};
use super::{Tone, grouped, muted};
use crate::i18n::{tr, trf};
use crate::stlview::{About, StlView};
use crate::viewer::Dress;

/// What the page asked for.
pub(super) enum Asked {
    Mode(Mode),
    Close,
    /// Open the case made from the mesh.
    Case(PathBuf),
}

pub(super) fn page(
    ui: &mut egui::Ui,
    look: &Look,
    view: &mut StlView,
    busy: bool,
    notice: Option<&str>,
) -> Option<Asked> {
    let pending = view.reading();
    view.poll();
    let mut asked = None;
    let mut plan = workspace::plan(ui.available_rect_before_wrap(), Side::Form, 0.0);
    let is_mesh = matches!(view.about(), Some(About::Case(_)));
    if !is_mesh {
        plan.clear.max.x = plan.right.right() - 10.0;
    }
    picture(ui, look, view, (plan.full, plan.clear));

    let (mode, title) = workspace::mode_island(ui, look, plan.row, Mode::Fluids);
    if let Some(mode) = mode {
        asked = Some(Asked::Mode(mode));
    }
    let name = view
        .path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let folder = view
        .path
        .parent()
        .map_or_else(String::new, |d| d.display().to_string());
    workspace::title_island(ui, look, title, (&name, &folder), |ui| {
        if ui.button(tr("Close geometry")).clicked() {
            asked = Some(Asked::Close);
        }
    });
    island(ui, look, "left", plan.left, |ui| {
        eng::panel_header(ui, look, tr("File"), |_| {});
        about(ui, look, view, pending);
    });
    if is_mesh {
        island(ui, look, "right", plan.right, |ui| {
            eng::panel_header(ui, look, tr("New case from this mesh"), |_| {});
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(4, 0))
                .show(ui, |ui| {
                    if let Some(dir) = view.edit_mesh(ui, busy) {
                        asked = Some(Asked::Case(dir));
                    }
                    if let Some(notice) = notice {
                        trouble(ui, look, notice);
                    }
                });
        });
    }
    let standing = if view.reading() {
        (Tone::Info, tr("Reading the geometry…"))
    } else if view.failure().is_some() {
        (Tone::Danger, tr("Cannot be read"))
    } else {
        (Tone::Success, tr("Ready"))
    };
    let advice = match is_mesh {
        true => tr("Read-only preview. Solver settings are not applied."),
        false => "",
    };
    status(ui, look, &plan, standing, advice, &[]);
    asked
}

/// The surface or the drawing, or why there is none.
fn picture(ui: &mut egui::Ui, look: &Look, view: &mut StlView, (full, clear): (Rect, Rect)) {
    let p = &look.palette;
    ui.painter()
        .rect_filled(full, 0, for_egui::color(p.surface_window));
    if let Some((_, viewer, source)) = view.loaded() {
        viewer.stage(ui, (full, clear), Dress::Mesh, p, source);
        return;
    }
    if let Some(flat) = view.flat() {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(clear));
        super::imported::preview(&mut child, &flat.drawing, clear.height());
        return;
    }
    let room = Rect::from_center_size(clear.center(), egui::vec2(clear.width().min(420.0), 90.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    if view.reading() {
        child.spinner();
        child.label(RichText::new(tr("Reading the geometry…")).color(muted(p)));
    } else if let Some(message) = view.failure() {
        trouble(&mut child, look, message);
    }
}

/// What the file is and, in a Workbench project, which of its meshes and fields is shown.
fn about(ui: &mut egui::Ui, look: &Look, view: &mut StlView, pending: bool) {
    let p = &look.palette;
    let lines = match (view.about(), view.flat()) {
        (Some(About::Stl(summary)), _) => stl_lines(summary),
        (Some(About::Case(lines)), _) => lines.clone(),
        (None, Some(flat)) => flat.lines.clone(),
        (None, None) => Vec::new(),
    };
    for line in &lines {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(4, 2))
            .show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(line).font(eng::body())).wrap())
            });
    }
    let reading = view.reading();
    let mut choice = None;
    let direct = crate::stlview::is_data(&view.path);
    let mut changed = direct && pending && !reading;
    if let Some(index) = &mut view.project {
        ui.scope(|ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.strong(if direct {
                    tr("Fluent results")
                } else {
                    tr("Workbench files")
                });
                ui.colored_label(
                    muted(p),
                    trf("{} data files on disk", &[&grouped(index.data)]),
                );
                if index.missing > 0 {
                    ui.colored_label(
                        for_egui::color(p.status_warning_fg),
                        trf("{} missing references", &[&grouped(index.missing)]),
                    );
                }
            });
            ui.add_space(space::SM);
            let label = index
                .selected
                .and_then(|i| index.entries.get(i))
                .map_or(tr("Choose a mesh"), |e| e.1.as_str());
            let width = ui.available_width();
            ui.add_enabled_ui(!reading && !index.entries.is_empty(), |ui| {
                egui::ComboBox::from_id_salt(("wb-source", &view.path))
                    .width(width)
                    .truncate()
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.set_width(ui.available_width().min(width));
                        if index.entries.len() > 5 {
                            ui.add(
                                egui::TextEdit::singleline(&mut index.filter)
                                    .frame(crate::app::field(ui))
                                    .hint_text(tr("Filter by file or folder"))
                                    .desired_width(f32::INFINITY),
                            );
                        }
                        let query = index.filter.trim().to_lowercase();
                        let mut found = false;
                        for (i, (_, name, available)) in index.entries.iter().enumerate() {
                            if !query.is_empty() && !name.to_lowercase().contains(&query) {
                                continue;
                            }
                            found = true;
                            let title = if *available {
                                name.clone()
                            } else {
                                trf("{} (missing)", &[name])
                            };
                            if ui
                                .add_enabled(
                                    *available,
                                    egui::Button::selectable(index.selected == Some(i), title)
                                        .truncate(),
                                )
                                .on_hover_text(name)
                                .clicked()
                            {
                                choice = Some(i);
                                index.filter.clear();
                            }
                        }
                        if !found {
                            ui.weak(tr("No matching files"));
                        }
                    })
                    .response
                    .on_hover_text(label);
            });

            if index.fields.len() < index.data {
                ui.colored_label(
                    for_egui::color(p.status_warning_fg),
                    tr("Some data files could not be indexed."),
                );
            }
            if !reading
                && let Some((case, _, true)) = index.selected.and_then(|i| index.entries.get(i))
                && index.fields.iter().any(|m| m.matches(case))
            {
                let label = index
                    .saved
                    .as_ref()
                    .and_then(|(i, name)| {
                        index.fields.get(*i).map(|m| {
                            format!(
                                "{} · {name}",
                                m.path.file_name().unwrap_or_default().to_string_lossy()
                            )
                        })
                    })
                    .unwrap_or_else(|| tr("Patches").to_owned());
                egui::ComboBox::from_id_salt(("wb-scalar", &view.path))
                    .width(width)
                    .truncate()
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        changed |= ui
                            .selectable_value(&mut index.saved, None, tr("Patches"))
                            .changed();
                        for (i, m) in index
                            .fields
                            .iter()
                            .enumerate()
                            .filter(|(_, m)| m.matches(case))
                        {
                            ui.separator();
                            ui.strong(m.path.file_name().unwrap_or_default().to_string_lossy());
                            for name in &m.names {
                                changed |= ui
                                    .selectable_value(
                                        &mut index.saved,
                                        Some((i, name.clone())),
                                        name,
                                    )
                                    .changed();
                            }
                        }
                    });
            }
        });
        ui.add_space(space::SM);
    }
    if changed {
        view.apply_result(ui.ctx());
    }
    if view.project.as_ref().is_some_and(|i| i.saved.is_some())
        && let Some((_, viewer, _)) = view.loaded()
    {
        match viewer.values() {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.colored_label(for_egui::color(p.status_danger_fg), e);
            }
            Some(Ok(_)) => {
                if ui.small_button(tr("Save CSV")).clicked() {
                    view.export_saved(ui.ctx(), false);
                }
                if ui.small_button(tr("All archived scalars to CSV")).clicked() {
                    view.export_saved(ui.ctx(), true);
                }
            }
        }
    }
    if let Some(index) = &mut view.project {
        if index.exporting() {
            ui.spinner();
        } else if let Some(note) = &index.export_note {
            match note {
                Ok(path) => {
                    ui.label(trf("Saved to {}.", &[&path.display()]));
                }
                Err(message) => {
                    ui.colored_label(for_egui::color(p.status_danger_fg), message);
                }
            }
        }
    }
    if let Some(i) = choice {
        let ctx = ui.ctx().clone();
        view.select(i, move || ctx.request_repaint());
    }
    ui.add_space(space::SM);
}
