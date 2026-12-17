// SPDX-License-Identifier: GPL-3.0-or-later
//! The dimensions written on the drawing, as a CAD shows them: a line between what they measure
//! and the number on it, which can be typed or dragged there.

use eframe::egui::{self, DragValue, Pos2, Rect, Stroke, Vec2};
use vortia_sketch::{Constraint, Entity};

use crate::region_editor::{Canvas, RegionEditor};

/// How far from what it measures a dimension is written, in points.
const AWAY: f32 = 44.0;

/// A dimension laid out on screen: its two ends on the drawing and on the dimension line.
struct Mark {
    index: usize,
    from: [Pos2; 2],
    line: [Pos2; 2],
    value: f64,
    prefix: &'static str,
    suffix: &'static str,
}

fn marks(editor: &RegionEditor, screen: impl Fn(f64, f64) -> Pos2, middle: Pos2) -> Vec<Mark> {
    let sketch = editor.sketch();
    let at = |id: usize| sketch.points.get(id).map(|p| screen(p.x, p.y));
    // The side of `a`–`b` away from the middle of the drawing.
    let outward = |a: Pos2, b: Pos2, along: Vec2| {
        let n = Vec2::new(-along.y, along.x);
        if n.dot(a.lerp(b, 0.5) - middle) < 0.0 {
            -n
        } else {
            n
        }
    };
    let mut out = Vec::new();
    for (index, c) in sketch.constraints.iter().enumerate() {
        let mark = match *c {
            Constraint::Distance { a, b, value } => at(a).zip(at(b)).map(|(a, b)| {
                let shift = outward(a, b, (b - a).normalized()) * AWAY;
                ([a, b], [a + shift, b + shift], value, "", " mm")
            }),
            Constraint::DeltaX { a, b, value } => at(a).zip(at(b)).map(|(a, b)| {
                let y = if (a.y + b.y) / 2.0 > middle.y {
                    a.y.max(b.y) + AWAY
                } else {
                    a.y.min(b.y) - AWAY
                };
                (
                    [a, b],
                    [Pos2::new(a.x, y), Pos2::new(b.x, y)],
                    value,
                    "",
                    " mm",
                )
            }),
            Constraint::DeltaY { a, b, value } => at(a).zip(at(b)).map(|(a, b)| {
                let x = if (a.x + b.x) / 2.0 > middle.x {
                    a.x.max(b.x) + AWAY
                } else {
                    a.x.min(b.x) - AWAY
                };
                (
                    [a, b],
                    [Pos2::new(x, a.y), Pos2::new(x, b.y)],
                    value,
                    "",
                    " mm",
                )
            }),
            Constraint::Radius { arc, value } => match sketch.entities.get(arc) {
                Some(
                    &(Entity::Arc {
                        start: rim, center, ..
                    }
                    | Entity::Circle { rim, center }),
                ) => at(center)
                    .zip(at(rim))
                    .map(|(c, r)| ([c, r], [c, r], value, "R ", " mm")),
                _ => None,
            },
            Constraint::Angle { a, b, degrees } => at(a)
                .zip(at(b))
                .map(|(a, b)| ([a, b], [a, b], degrees, "∠ ", "°")),
            _ => None,
        };
        if let Some((from, line, value, prefix, suffix)) = mark {
            out.push(Mark {
                index,
                from,
                line,
                value,
                prefix,
                suffix,
            });
        }
    }
    out
}

pub(super) fn show(ui: &mut egui::Ui, editor: &mut RegionEditor, canvas: &Canvas, rect: Rect) {
    let screen = |x: f64, y: f64| {
        let (px, py) = canvas.to_screen(x, y);
        Pos2::new(px as f32, py as f32)
    };
    let drawn: Vec<Pos2> = editor
        .points()
        .iter()
        .map(|&(x, y, _)| screen(x, y))
        .collect();
    if drawn.is_empty() {
        return;
    }
    let middle = Rect::from_points(&drawn).center();
    let painter = ui.painter_at(rect);
    let ink = ui.visuals().weak_text_color();
    let stroke = Stroke::new(1.0, ink);
    let mut edit = None;
    // Where numbers already are, so the next one goes a step further out instead of on top.
    let mut taken: Vec<Rect> = Vec::new();
    for mark in marks(editor, screen, middle) {
        let [mut p, mut q] = mark.line;
        // Too short on screen to be read: the list in Properties still has it.
        if (q - p).length() < 24.0 {
            continue;
        }
        let galley = painter.layout_no_wrap(
            format!("{}{:.1}{}", mark.prefix, mark.value, mark.suffix),
            egui::FontId::proportional(11.0),
            ink,
        );
        let size = Vec2::new(galley.size().x + 14.0, 18.0);
        let place = |p: Pos2, q: Pos2| {
            // Off the middle of an upright one, where the name of the side is written.
            let t = if (q.x - p.x).abs() < (q.y - p.y).abs() {
                // Towards the top, whichever end it starts from.
                if p.y < q.y { 0.22 } else { 0.78 }
            } else {
                0.5
            };
            let centre = p.lerp(q, t).clamp(
                rect.min + size / 2.0 + Vec2::splat(2.0),
                rect.max - size / 2.0 - Vec2::splat(2.0),
            );
            Rect::from_center_size(centre, size)
        };
        let out = (p - mark.from[0]).normalized();
        if out != Vec2::ZERO {
            for _ in 0..6 {
                if !taken.iter().any(|t| t.intersects(place(p, q))) {
                    break;
                }
                p += out * 22.0;
                q += out * 22.0;
            }
        }
        let field_at = place(p, q);
        taken.push(field_at);
        for (from, to) in mark.from.into_iter().zip([p, q]) {
            if from != to {
                painter.line_segment([from, to], Stroke::new(0.8, ink.gamma_multiply(0.6)));
            }
        }
        painter.line_segment([p, q], stroke);
        for (end, other) in [(p, q), (q, p)] {
            let along = (other - end).normalized();
            let side = Vec2::new(-along.y, along.x);
            for wing in [side, -side] {
                painter.line_segment([end, end + along * 7.0 + wing * 3.0], stroke);
            }
        }
        let mut value = mark.value;
        let speed = 0.01 * value.abs().max(1.0);
        let field = DragValue::new(&mut value)
            .speed(speed)
            .prefix(mark.prefix)
            .suffix(mark.suffix)
            .max_decimals(3)
            .update_while_editing(false);
        let answer = ui
            .scope_builder(egui::UiBuilder::new().max_rect(field_at), |ui| {
                let style = ui.style_mut();
                style.spacing.button_padding = Vec2::new(4.0, 0.0);
                style.spacing.interact_size = size;
                for font in style.text_styles.values_mut() {
                    font.size = 11.0;
                }
                ui.put(field_at, field)
            })
            .inner;
        if answer.changed() {
            edit = Some((mark.index, value));
        }
    }
    // A refused value keeps the sketch as it was and says why in the status bar.
    if let Some((index, value)) = edit {
        let _ = editor.set_dimension(index, value);
    }
}
