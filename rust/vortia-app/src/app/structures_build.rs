// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Build a structure" section: the numbers of a continuous beam, a frame, a truss or a space
//! frame, written out as a model the drawing tools and the text then take over. Nothing here is an
//! example: every length, load and section is the engineer's.

use super::module_bar;
use super::plate_view::number;
use crate::i18n::tr;
use crate::structures::Structures;
use crate::structures_gen::Kind;
use eframe::egui::{self, RichText};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{font_size, for_egui, space};
use vortia_struct::generate::{MAX_COUNT, TrussKind};

/// A list of lengths: one field each, a button to take one away and one to add another.
fn lengths(ui: &mut egui::Ui, values: &mut Vec<f64>) {
    // One a row: a property's cell does not wrap, and a long list would leave the panel.
    ui.vertical(|ui| {
        let mut remove = None;
        let many = values.len() > 1;
        for (i, v) in values.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                number(ui, v, 0.1, " m");
                if many && ui.small_button("×").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            values.remove(i);
        }
        if values.len() < MAX_COUNT && ui.small_button("+").clicked() {
            let last = values.last().copied().unwrap_or(5.0);
            values.push(last);
        }
    });
}

fn name(ui: &mut egui::Ui, text: &mut String) {
    ui.add(
        egui::TextEdit::singleline(text)
            .frame(crate::app::field(ui))
            .desired_width(150.0),
    );
}

pub(super) fn section(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let mut build = false;
    module_bar::section(ui, look, "st-build", tr("Build a structure"), |ui| {
        ui.label(
            RichText::new(tr(
                "Give its dimensions and loads; the model is written for you to keep editing.",
            ))
            .size(font_size::SMALL)
            .color(for_egui::color(look.palette.text_secondary)),
        );
        ui.add_space(space::XS);
        let b = &mut state.builder;
        eng::properties(ui, "st-build-kind", |ui| {
            eng::property(ui, look, tr("Kind"), |ui| {
                egui::ComboBox::from_id_salt("st-build-kind-pick")
                    .selected_text(tr(b.kind.title()))
                    .show_ui(ui, |ui| {
                        for kind in Kind::ALL {
                            ui.selectable_value(&mut b.kind, kind, tr(kind.title()));
                        }
                    });
            });
        });
        eng::properties(ui, "st-build-numbers", |ui| match b.kind {
            Kind::Beam => {
                eng::property(ui, look, tr("Spans"), |ui| lengths(ui, &mut b.spans));
            }
            Kind::Frame | Kind::SpaceFrame => {
                let along = if b.kind == Kind::SpaceFrame {
                    tr("Bays along x")
                } else {
                    tr("Bays")
                };
                eng::property(ui, look, along, |ui| lengths(ui, &mut b.bays));
                if b.kind == Kind::SpaceFrame {
                    eng::property(ui, look, tr("Bays along z"), |ui| {
                        lengths(ui, &mut b.bays_z)
                    });
                }
                eng::property(ui, look, tr("Storeys"), |ui| lengths(ui, &mut b.storeys));
            }
            Kind::Truss => {
                eng::property(ui, look, tr("Type"), |ui| {
                    egui::ComboBox::from_id_salt("st-build-truss")
                        .selected_text(b.truss.title())
                        .show_ui(ui, |ui| {
                            for kind in TrussKind::ALL {
                                ui.selectable_value(&mut b.truss, kind, kind.title());
                            }
                        });
                });
                eng::property(ui, look, tr("Truss span"), |ui| {
                    number(ui, &mut b.span, 0.1, " m");
                });
                eng::property(ui, look, tr("Height"), |ui| {
                    number(ui, &mut b.height, 0.05, " m");
                });
                eng::property(ui, look, tr("Panels"), |ui| {
                    let mut n = b.panels as f64;
                    if ui
                        .add(
                            egui::DragValue::new(&mut n)
                                .speed(0.2)
                                .range(2.0..=MAX_COUNT as f64),
                        )
                        .changed()
                    {
                        // Even, so the middle of the span falls on a node.
                        b.panels = ((n / 2.0).round() as usize * 2).clamp(2, MAX_COUNT);
                    }
                });
            }
        });
        eng::properties(ui, "st-build-loads", |ui| {
            if b.kind == Kind::Truss {
                eng::property(ui, look, tr("Load per top node"), |ui| {
                    number(ui, &mut b.node_load, 0.5, " kN");
                });
            } else {
                eng::property(ui, look, tr("Load on beams"), |ui| {
                    number(ui, &mut b.udl, 0.5, " kN/m");
                });
            }
            if matches!(b.kind, Kind::Frame | Kind::SpaceFrame) {
                eng::property(ui, look, tr("Lateral force per floor"), |ui| {
                    number(ui, &mut b.lateral, 0.5, " kN");
                });
            }
            if b.kind == Kind::Frame {
                eng::property(ui, look, tr("Fixed bases"), |ui| {
                    ui.checkbox(&mut b.fixed_base, "");
                });
            }
        });
        eng::properties(ui, "st-build-materials", |ui| {
            eng::property(ui, look, tr("Material"), |ui| name(ui, &mut b.material));
            let beams = if b.kind == Kind::Truss {
                tr("Member section")
            } else {
                tr("Beam section")
            };
            eng::property(ui, look, beams, |ui| name(ui, &mut b.beam_section));
            if matches!(b.kind, Kind::Frame | Kind::SpaceFrame) {
                eng::property(ui, look, tr("Column section"), |ui| {
                    name(ui, &mut b.column_section)
                });
            }
        });
        ui.label(
            RichText::new(tr(
                "A rolled name (IPE300, HEA200) or Name rect b=200 h=400 (mm).",
            ))
            .size(font_size::SMALL)
            .color(for_egui::color(look.palette.text_tertiary)),
        );
        ui.add_space(space::XS);
        build = ui.button(tr("Build")).clicked();
    });
    if build {
        state.build();
    }
}
