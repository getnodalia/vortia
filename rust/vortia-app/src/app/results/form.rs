// SPDX-License-Identifier: GPL-3.0-or-later
//! The rows of the forms in the results: what is asked on the left, always as wide, and what
//! answers it in the room that is left, so a form reads as one column whatever its island measures.

use super::*;

/// The room of the names, so every answer starts at the same place.
const NAMES: f32 = 116.0;
const HEIGHT: f32 = 32.0;
/// The three axes, to pick one.
pub(super) const AXES: [(usize, &str); 3] = [(0, "x"), (1, "y"), (2, "z")];

/// One row: `name` and what `add` draws after it.
pub(super) fn row<R>(
    ui: &mut egui::Ui,
    p: &Palette,
    name: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.horizontal(|ui| {
        ui.set_min_height(HEIGHT);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(NAMES, HEIGHT), Sense::hover());
        let mut names = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        names
            .add(egui::Label::new(RichText::new(name).color(muted(p))).truncate())
            .on_hover_text(name);
        add(ui)
    })
    .inner
}

/// A field `width` wide, frame included.
pub(super) fn field(ui: &mut egui::Ui, width: f32, text: &mut String) {
    let frame = crate::app::field(ui);
    let inner = (width - frame.inner_margin.sum().x).max(16.0);
    ui.add(
        egui::TextEdit::singleline(text)
            .frame(frame)
            .desired_width(inner),
    );
}

/// A row with one number and its unit.
pub(super) fn amount(ui: &mut egui::Ui, p: &Palette, name: &str, unit: &str, text: &mut String) {
    row(ui, p, name, |ui| {
        field(ui, 120.0_f32.min(ui.available_width()), text);
        if !unit.is_empty() {
            ui.label(RichText::new(unit).size(font_size::SMALL).color(muted(p)));
        }
    });
}

/// A row with the three coordinates of a point.
pub(super) fn point(ui: &mut egui::Ui, p: &Palette, name: &str, axes: &mut [String; 3]) {
    row(ui, p, name, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let letter = 9.0;
        let each = ((ui.available_width() - 5.0 * 6.0) / 3.0 - letter).max(40.0);
        for (text, axis) in axes.iter_mut().zip(["x", "y", "z"]) {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(letter, HEIGHT), Sense::hover());
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                axis,
                FontId::proportional(font_size::SMALL),
                muted(p),
            );
            field(ui, each, text);
        }
    });
}

/// A row to pick one of a few.
pub(super) fn pick<T: PartialEq + Copy>(
    ui: &mut egui::Ui,
    p: &Palette,
    name: &str,
    value: &mut T,
    choices: &[(T, &str)],
) {
    row(ui, p, name, |ui| {
        for (choice, word) in choices {
            ui.selectable_value(value, *choice, *word);
        }
    });
}

/// How a save went.
pub(super) fn said(ui: &mut egui::Ui, p: &Palette, saved: Option<&(bool, String)>) {
    if let Some((ok, message)) = saved {
        let tone = if *ok {
            p.status_success_fg
        } else {
            p.status_danger_fg
        };
        ui.colored_label(for_egui::color(tone), message.as_str());
    }
}
