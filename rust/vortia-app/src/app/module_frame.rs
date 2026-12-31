// SPDX-License-Identifier: GPL-3.0-or-later
//! The window of a study that is not a flow (heat, stress, solids, structures): the same as a
//! case's. The drawing fills it; the kind of study and the steps of the job are along the top, what
//! is in the view and what is kept on the left, the form or the figures of the step on the right,
//! and the player under the drawing.

use eframe::egui::{self, Color32, RectAlign, RichText, Sense, Vec2};
use nodalia_theme::engineering::{self as eng, Look, menu, steps};
use nodalia_theme::{Palette, for_egui, space};

use super::workspace::{self, End, Hit, Mode, Plan, Side, Sign};
use super::{Tone, muted, tone_colors};
use crate::i18n::{tr, trf};
use crate::player::Player;
use crate::stage::Stage;

/// How a step stands: its place in the study, its sign, its name and a few words about it.
pub(super) struct Standing {
    pub(super) stage: Stage,
    pub(super) icon: &'static str,
    pub(super) name: &'static str,
    pub(super) state: steps::State,
    pub(super) detail: String,
}

impl Standing {
    pub(super) fn new(stage: Stage, state: steps::State, detail: String) -> Self {
        let (icon, name) = match stage {
            Stage::Geometry => ("flow-boundary", tr("Geometry")),
            Stage::Material => ("flow-material", tr("Material")),
            Stage::Conditions => ("load", tr("Conditions")),
            Stage::Analysis => ("flow-solve", tr("Analysis")),
            Stage::Results => ("flow-contour", tr("Results")),
        };
        Self {
            stage,
            icon,
            name,
            state,
            detail,
        }
    }
}

/// How the shape of a flat study stands: its size once its outline is closed.
pub(super) fn shape_standing(lines: usize, width: f64, height: f64) -> Standing {
    use super::structures::short;
    if lines == 0 {
        let open = tr("The outline is open").to_owned();
        return Standing::new(Stage::Geometry, steps::State::Attention, open);
    }
    let size = format!("{} × {} m", short(width), short(height));
    Standing::new(Stage::Geometry, steps::State::Done, size)
}

/// How the conditions stand: how many of the lines have one.
pub(super) fn conditions_standing(set: usize, of: usize) -> Standing {
    let state = if set == 0 {
        steps::State::Waiting
    } else {
        steps::State::Done
    };
    Standing::new(Stage::Conditions, state, trf("{} of {}", &[&set, &of]))
}

/// What the solver is doing, or why it refused, in the words of the status bar.
pub(super) fn said(solving: bool, failed: Option<&str>, solved: bool) -> (Tone, String) {
    match failed {
        _ if solving => (Tone::Info, tr("Solving…").to_owned()),
        Some(why) => (Tone::Danger, crate::engine_es::message(why)),
        None if solved => (Tone::Success, tr("Solved").to_owned()),
        None => (Tone::Warning, tr("Not solved yet").to_owned()),
    }
}

/// The height of the island with a player and nothing else.
pub(super) const PLAYER: f32 = 48.0;

/// The player of a study, in the middle of what is left of its island.
pub(super) fn player(
    ui: &mut egui::Ui,
    p: &Palette,
    player: &mut Player,
    frames: usize,
    label: &str,
) {
    let left = (ui.available_height() - crate::player::HEIGHT).max(0.0);
    ui.add_space(left / 2.0);
    crate::player::strip(ui, p, player, frames, label);
}

/// What a plot is, in the corner of its `rect`, and a remark beside it where there is room.
pub(super) fn plot_words(
    painter: &egui::Painter,
    p: &Palette,
    rect: egui::Rect,
    title: String,
    remark: &str,
) {
    const EDGE: f32 = 14.0;
    let ink = |colour| for_egui::color(colour);
    let title = painter.layout_no_wrap(title, eng::caption(), ink(p.text_secondary));
    let remark = painter.layout_no_wrap(remark.to_owned(), eng::caption(), ink(p.text_tertiary));
    let room = rect.width() - 2.0 * EDGE - 16.0;
    if title.size().x + remark.size().x <= room {
        let at = rect.right_top() + egui::vec2(-EDGE - remark.size().x, 12.0);
        painter.galley(at, remark, ink(p.text_tertiary));
    }
    painter.galley(
        rect.left_top() + egui::vec2(EDGE, 12.0),
        title,
        ink(p.text_secondary),
    );
}

/// Where everything goes, with a player under the drawing or without.
pub(super) fn plan(ui: &egui::Ui, player: bool) -> Plan {
    plan_over(ui, if player { PLAYER } else { 0.0 })
}

/// Where everything goes, over an island of `bottom` points under the drawing.
pub(super) fn plan_over(ui: &egui::Ui, bottom: f32) -> Plan {
    workspace::plan(ui.available_rect_before_wrap(), Side::Rows, bottom)
}

/// The kind of study and the steps. Goes to the step asked for, and returns the kind asked for.
pub(super) fn top(
    ui: &mut egui::Ui,
    look: &Look,
    plan: &Plan,
    mode: Mode,
    standing: &[Standing],
    stage: &mut Stage,
) -> Option<Mode> {
    let list: Vec<steps::Step> = standing
        .iter()
        .map(|s| steps::Step {
            icon: s.icon,
            name: s.name,
            detail: &s.detail,
            state: s.state,
        })
        .collect();
    let open = standing.iter().position(|s| s.stage == *stage).unwrap_or(0);
    let (picked, asked) = workspace::top_row(ui, look, plan.row, mode, &list, open);
    if let Some(next) = asked.and_then(|i| standing.get(i)) {
        *stage = next.stage;
    }
    picked
}

/// A panel of the island on the right: its title and its controls under it.
pub(super) fn panel(ui: &mut egui::Ui, look: &Look, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    eng::panel_header(ui, look, title, |_| {});
    let room = ui.available_width() - 8.0;
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.set_width(room);
            add(ui);
        });
    });
    ui.add_space(space::SM);
}

/// Words under a panel, in the quiet ink.
pub(super) fn hint(ui: &mut egui::Ui, look: &Look, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(eng::caption())
                .color(muted(&look.palette)),
        )
        .wrap(),
    );
}

/// What went wrong, in the colour of trouble.
pub(super) fn trouble(ui: &mut egui::Ui, look: &Look, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(eng::caption())
                .color(for_egui::color(look.palette.status_danger_fg)),
        )
        .wrap(),
    );
}

/// Something of the view that is shown or hidden.
pub(super) fn eye(ui: &mut egui::Ui, look: &Look, icon: &str, name: &str, on: &mut bool) {
    let hit = workspace::row(
        ui,
        look,
        &Sign::Drawing(icon),
        name,
        "",
        false,
        &End::Eye(*on),
    );
    if hit != Hit::Nothing {
        *on = !*on;
    }
}

/// One of a group of rows, picked or not. True when it was clicked.
pub(super) fn choice(
    ui: &mut egui::Ui,
    look: &Look,
    icon: &str,
    name: &str,
    line: &str,
    on: bool,
) -> bool {
    let sign = Sign::Drawing(icon);
    workspace::row(ui, look, &sign, name, line, on, &End::Nothing) == Hit::Row
}

/// One of a group of names without a drawing, with a value at its end. True when it was clicked.
pub(super) fn pick(ui: &mut egui::Ui, look: &Look, name: &str, value: &str, on: bool) -> bool {
    let end = if value.is_empty() {
        End::Nothing
    } else {
        End::Text(value)
    };
    workspace::row(ui, look, &Sign::Nothing, name, "", on, &end) == Hit::Row
}

/// A line or a face with the condition it has. True when it was clicked.
pub(super) fn condition(
    ui: &mut egui::Ui,
    look: &Look,
    colour: Color32,
    name: &str,
    detail: &str,
    on: bool,
) -> bool {
    let sign = Sign::Colour(colour);
    workspace::row(ui, look, &sign, name, detail, on, &End::Nothing) == Hit::Row
}

/// What a study can be kept as or changed for.
pub(super) struct Keep<'a> {
    /// The module, as the rest of the app calls it.
    pub(super) module: &'static str,
    /// The examples: their ids, titles and what each shows.
    pub(super) examples: &'a [(&'static str, &'static str, &'static str)],
    pub(super) example: Option<&'static str>,
    /// Whether the study has a drawing that another module could study.
    pub(super) drawn: bool,
}

/// What the person asked for among those rows.
#[derive(Default)]
pub(super) struct Asked {
    pub(super) save: bool,
    pub(super) studies: bool,
    pub(super) example: Option<&'static str>,
    pub(super) send: Option<&'static str>,
}

/// The rows of what is kept: save, the studies there are, the examples and the other modules.
pub(super) fn keep(ui: &mut egui::Ui, look: &Look, keep: &Keep) -> Asked {
    let mut asked = Asked::default();
    workspace::heading(ui, look, tr("Keep"));
    asked.save = choice(ui, look, "save", tr("Save"), "", false);
    asked.studies = choice(ui, look, "folder", tr("Studies"), "", false);
    asked.example = choices(ui, look, "flow-report", tr("Examples"), |ui, picked| {
        for (id, title, detail) in keep.examples {
            let item = menu::Item::new(tr(title)).checked(keep.example == Some(*id));
            if menu::item(ui, look, &item)
                .on_hover_text(tr(detail))
                .clicked()
            {
                *picked = Some(*id);
                ui.close();
            }
        }
    });
    if keep.drawn {
        asked.send = choices(ui, look, "flow-compare", tr("Study in…"), |ui, picked| {
            for (id, name) in super::studies::PHYSICS {
                if id != keep.module && menu::item(ui, look, &menu::Item::new(tr(name))).clicked() {
                    *picked = Some(id);
                    ui.close();
                }
            }
        });
    }
    asked
}

/// A row that opens a menu beside it. Returns what `add` picked.
pub(super) fn choices<T>(
    ui: &mut egui::Ui,
    look: &Look,
    icon: &str,
    name: &str,
    add: impl FnOnce(&mut egui::Ui, &mut Option<T>),
) -> Option<T> {
    let sign = Sign::Drawing(icon);
    let (response, _) = workspace::full_row(ui, look, &sign, name, "", false, &End::Text("›"));
    let mut picked = None;
    menu::popup(
        egui::Popup::menu(&response)
            .align(RectAlign::RIGHT_START)
            .gap(10.0),
        look,
    )
    .show(|ui| {
        ui.set_min_width(menu::metric::MIN_WIDTH);
        add(ui, &mut picked);
    });
    picked
}

/// The bar at the bottom: how the study stands, what can be done on the drawing, and its numbers.
pub(super) fn status(
    ui: &mut egui::Ui,
    look: &Look,
    plan: &Plan,
    (tone, words): (Tone, &str),
    advice: &str,
    values: &[String],
) {
    let p = &look.palette;
    ui.painter().rect_filled(
        plan.status,
        eng::layout::ISLAND_RADIUS,
        for_egui::color(p.surface_panel),
    );
    #[cfg(test)]
    super::shell::tests::note_island(ui.ctx(), plan.status);
    ui.scope_builder(egui::UiBuilder::new().max_rect(plan.status), |ui| {
        eng::status_bar(
            ui,
            |ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 4.0, tone_colors(p, tone).0);
                ui.label(RichText::new(words).color(for_egui::color(p.text_primary)));
            },
            |ui| {
                for value in values.iter().rev() {
                    eng::status_value(ui, look, value);
                    ui.add_space(6.0);
                }
                let room = ui.available_width();
                if room > 160.0 && !advice.is_empty() {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(RichText::new(advice).color(muted(p))).truncate());
                    });
                }
            },
        );
    });
}
