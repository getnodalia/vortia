// SPDX-License-Identifier: GPL-3.0-or-later
//! A plate the person drew, as the Heat and Stress canvases show it: the lines of its outline in
//! the order their names first appear, picked, outlined and marked like the sides of a
//! parametric plate. A line is an index into that order, so the pages treat both kinds of plate
//! the same way.

use super::plate_view::View;
use crate::drawn_plate;
use eframe::egui::{self, Align2, Color32, Pos2, Stroke, Vec2};
use nodalia_theme::{Palette, font_size, for_egui};
use vortia_sketch::Loops;

/// How near the pointer has to be to a line to pick it, in points.
const REACH: f32 = 10.0;

/// One edge of the outline, in metres.
struct Edge {
    /// The line the edge belongs to.
    line: usize,
    points: Vec<[f64; 2]>,
    /// Whether the body lies to the left of the direction the edge is walked in.
    body_left: bool,
}

/// The outline of a drawn plate.
pub(super) struct Drawn {
    edges: Vec<Edge>,
    lines: usize,
    /// The box of the outline in metres, `[x0, y0, x1, y1]`.
    pub bounds: [f64; 4],
}

/// The twice-signed area of a closed walk of points: positive when it runs counter-clockwise.
fn turning(points: &[[f64; 2]]) -> f64 {
    let mut sum = 0.0;
    for (i, a) in points.iter().enumerate() {
        let b = points.get((i + 1) % points.len()).unwrap_or(a);
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum
}

impl Drawn {
    /// The outline of `loops`; `None` when it has nothing to draw.
    pub fn new(loops: &Loops) -> Option<Self> {
        let names = drawn_plate::names(loops);
        let bounds = drawn_plate::bounds(loops)?;
        let mut edges = Vec::new();
        for (k, l) in loops.iter().enumerate() {
            let walk: Vec<[f64; 2]> = l
                .iter()
                .flat_map(|e| e.points.iter().map(|p| [p.0 * 1e-3, p.1 * 1e-3]))
                .collect();
            // The outer loop has the body inside it, a hole has it outside.
            let body_left = (turning(&walk) > 0.0) == (k == 0);
            for e in l {
                let Some(line) = names.iter().position(|n| *n == e.patch) else {
                    continue;
                };
                edges.push(Edge {
                    line,
                    points: e.points.iter().map(|p| [p.0 * 1e-3, p.1 * 1e-3]).collect(),
                    body_left,
                });
            }
        }
        Some(Self {
            edges,
            lines: names.len(),
            bounds,
        })
    }

    fn screen(&self, view: &View, edge: &Edge) -> Vec<Pos2> {
        edge.points.iter().map(|q| view.at(*q)).collect()
    }

    /// Which line is under `pos`, if any.
    pub fn pick(&self, view: &View, pos: Pos2) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for e in &self.edges {
            let pts = self.screen(view, e);
            for w in pts.windows(2) {
                let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                    continue;
                };
                let d = segment_distance(pos, a, b);
                if d <= REACH && best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((e.line, d));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    /// The outline thin and neutral: what shows before there is a solution.
    pub fn blank(&self, painter: &egui::Painter, view: &View, p: &Palette) {
        let stroke = Stroke::new(1.5, for_egui::color(p.text_tertiary));
        for e in &self.edges {
            painter.add(egui::Shape::line(self.screen(view, e), stroke));
        }
    }

    /// Each line in the colour `colour` gives it (none: not drawn), the picked and hovered ones
    /// thicker.
    pub fn outlines(
        &self,
        painter: &egui::Painter,
        view: &View,
        p: &Palette,
        selected: Option<usize>,
        hovered: Option<usize>,
        colour: impl Fn(usize) -> Option<Color32>,
    ) {
        let halo = for_egui::color(p.surface_sunken);
        for e in &self.edges {
            let Some(colour) = colour(e.line) else {
                continue;
            };
            let width = if selected == Some(e.line) {
                5.0
            } else if hovered == Some(e.line) {
                4.0
            } else {
                3.0
            };
            let pts = self.screen(view, e);
            painter.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(width + 4.0, halo),
            ));
            painter.add(egui::Shape::line(pts, Stroke::new(width, colour)));
        }
    }

    /// Places along a line about `step` points apart, each with the direction pointing out of the
    /// body there.
    pub fn samples(&self, view: &View, line: usize, step: f32) -> Vec<(Pos2, Vec2)> {
        let mut out = Vec::new();
        for e in self.edges.iter().filter(|e| e.line == line) {
            let pts = self.screen(view, e);
            let length = screen_length(&pts);
            let count = (length / step).floor().max(1.0) as usize;
            let mut walked = 0.0_f32;
            let mut next = 0;
            for w in pts.windows(2) {
                let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                    continue;
                };
                let seg = (b - a).length();
                if seg <= f32::EPSILON {
                    continue;
                }
                let dir = (b - a) / seg;
                // Outward is to the right of the walk when the body is on its left.
                let right = Vec2::new(-dir.y, dir.x);
                let normal = if e.body_left { right } else { -right };
                while next < count {
                    let at = (next as f32 + 0.5) * length / count as f32;
                    if at > walked + seg {
                        break;
                    }
                    out.push((a + dir * (at - walked).max(0.0), normal));
                    next += 1;
                }
                walked += seg;
            }
        }
        out
    }

    /// The place and the outward direction of the middle of the longest edge of a line.
    fn middle(&self, view: &View, line: usize) -> Option<(Pos2, Vec2)> {
        let e = self
            .edges
            .iter()
            .filter(|e| e.line == line)
            .max_by(|a, b| length(a).total_cmp(&length(b)))?;
        let pts = self.screen(view, e);
        let half = screen_length(&pts) / 2.0;
        let mut walked = 0.0;
        for w in pts.windows(2) {
            let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                continue;
            };
            let seg = (b - a).length();
            if seg > 0.0 && walked + seg >= half {
                let dir = (b - a) / seg;
                let right = Vec2::new(-dir.y, dir.x);
                let normal = if e.body_left { right } else { -right };
                return Some((a + dir * (half - walked), normal));
            }
            walked += seg;
        }
        None
    }

    /// A short text outside each line that has one.
    pub fn badges(
        &self,
        painter: &egui::Painter,
        view: &View,
        p: &Palette,
        text: impl Fn(usize) -> Option<(String, Color32)>,
    ) {
        let font = egui::FontId::proportional(font_size::SMALL);
        for line in 0..self.lines {
            let Some((words, colour)) = text(line) else {
                continue;
            };
            let Some((at, normal)) = self.middle(view, line) else {
                continue;
            };
            let align = if normal.x.abs() > normal.y.abs() {
                if normal.x > 0.0 {
                    Align2::LEFT_CENTER
                } else {
                    Align2::RIGHT_CENTER
                }
            } else if normal.y > 0.0 {
                Align2::CENTER_TOP
            } else {
                Align2::CENTER_BOTTOM
            };
            let galley = painter.layout_no_wrap(words, font.clone(), colour);
            let rect = align.anchor_size(at + normal * 16.0, galley.size() + Vec2::new(12.0, 6.0));
            painter.rect_filled(rect, 8.0, for_egui::color(p.surface_panel));
            painter.galley(rect.min + Vec2::new(6.0, 3.0), galley, colour);
        }
    }
}

fn length(e: &Edge) -> f32 {
    e.points
        .windows(2)
        .filter_map(|w| match (w.first(), w.get(1)) {
            (Some(a), Some(b)) => Some((b[0] - a[0]).hypot(b[1] - a[1]) as f32),
            _ => None,
        })
        .sum()
}

fn screen_length(pts: &[Pos2]) -> f32 {
    pts.windows(2)
        .filter_map(|w| match (w.first(), w.get(1)) {
            (Some(a), Some(b)) => Some((*b - *a).length()),
            _ => None,
        })
        .sum()
}

fn segment_distance(pos: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 {
        ((pos - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pos - (a + ab * t)).length()
}

// --- drawing the outline ---------------------------------------------------------------------

use super::newcase::{region_canvas_in, region_status, region_toolbar};
use crate::drawn_plate::{Draft, Start};
use crate::i18n::{tr, trf};
use nodalia_theme::engineering::{self as eng, Look};

/// What the person asked for in the Shape row.
pub(super) enum ShapeChoice {
    /// The plate with its parametric hole.
    Parametric,
    /// A new outline to draw, from this start.
    Draw(Start),
}

/// The Shape row: the parametric plate, or an outline to draw from one of the starts.
pub(super) fn shape_choice(
    ui: &mut egui::Ui,
    look: &Look,
    key: &str,
    drawn: bool,
) -> Option<ShapeChoice> {
    let mut choice = None;
    eng::properties(ui, &format!("{key}-shape"), |ui| {
        eng::property(ui, look, tr("Shape"), |ui| {
            let shown = if drawn {
                tr("Drawn outline")
            } else {
                tr("Rectangle with a hole")
            };
            egui::ComboBox::from_id_salt((key, "shape"))
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(!drawn, tr("Rectangle with a hole"))
                        .clicked()
                    {
                        choice = Some(ShapeChoice::Parametric);
                    }
                    ui.separator();
                    ui.label(egui::RichText::new(tr("Draw your own from")).weak());
                    for start in Start::ALL {
                        if ui.selectable_label(false, tr(start.title())).clicked() {
                            choice = Some(ShapeChoice::Draw(start));
                        }
                    }
                });
        });
    });
    choice
}

/// The sketch of the outline with its tools, in the place of the results while it is edited.
pub(super) fn editor_canvas(ui: &mut egui::Ui, draft: &mut Draft, height: f32) {
    region_toolbar(ui, &mut draft.editor);
    let width = ui.available_width().max(320.0);
    region_canvas_in(
        ui,
        &mut draft.editor,
        egui::vec2(width, (height - 150.0).max(260.0)),
    );
    region_status(ui, &draft.editor);
}

/// The panel of a drawn outline: Edit or Done, and while it is edited the dimensions and the
/// name of each edge. The edges that share a name are one line, and a line is what gets a condition.
pub(super) fn shape_editor(ui: &mut egui::Ui, look: &Look, key: &str, draft: &mut Draft) {
    ui.horizontal(|ui| {
        let ready = drawn_plate::loops(draft.editor.sketch()).is_ok();
        if draft.editing {
            if ui
                .add_enabled(ready, egui::Button::new(tr("Done")))
                .clicked()
            {
                draft.editing = false;
            }
        } else if ui.button(tr("Edit outline")).clicked() {
            draft.editing = true;
        }
    });
    if !draft.editing {
        return;
    }
    let mut edit = None;
    let mut remove = None;
    let mut rename = None;
    eng::properties(ui, &format!("{key}-outline"), |ui| {
        for mut d in draft.editor.dimensions() {
            let speed = 0.01 * d.value.abs().max(1.0);
            eng::property(ui, look, &d.label, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::DragValue::new(&mut d.value)
                                .speed(speed)
                                .suffix(format!(" {}", d.unit))
                                .max_decimals(4),
                        )
                        .changed()
                    {
                        edit = Some((d.index, d.value));
                    }
                    if ui.small_button("×").clicked() {
                        remove = Some(d.index);
                    }
                });
            });
        }
        for (entity, mut name) in draft.editor.names() {
            eng::property(ui, look, &trf("Name of edge {}", &[&entity]), |ui| {
                let answer = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .id_salt((key, "edge", entity))
                        .desired_width(120.0),
                );
                if answer.changed() {
                    rename = Some((entity, name.clone()));
                }
            });
        }
    });
    // A refused edit keeps the sketch as it was and says why under the drawing.
    if let Some((index, v)) = edit {
        let _ = draft.editor.set_dimension(index, v);
    }
    if let Some(index) = remove {
        let _ = draft.editor.remove_dimension(index);
    }
    if let Some((entity, name)) = rename {
        let _ = draft.editor.rename(entity, &name);
    }
    ui.add(
        egui::Label::new(
            egui::RichText::new(tr(
                "Edges that share a name are one line: give it one condition.",
            ))
            .weak(),
        )
        .wrap(),
    );
}
