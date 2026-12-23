// SPDX-License-Identifier: GPL-3.0-or-later
//! The icons of the sketch editor. Its tools and relations wear the drafting icons the Engineering
//! suite shares, coloured by what each part is: what the tool makes in Vortia's accent, the points
//! it takes in a second colour, what was already there in ink. The view and history buttons are
//! plain, a list of marks on a 24 by 24 grid.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, vec2};
use nodalia_theme::engineering::{self, Look};
use nodalia_theme::icons::drafting;

/// A stroke or a mark of an icon. `true` draws it in the accent colour.
#[derive(Clone, Copy)]
enum Mark {
    /// A path through the points.
    Path(&'static [(f32, f32)], bool),
    /// An arc about a centre from one angle to another, in degrees counter-clockwise.
    Arc(f32, f32, f32, f32, f32, bool),
    /// An arrow from the first place to the second.
    Arrow(f32, f32, f32, f32),
}

use Mark::{Arc, Arrow, Path};

const INK: bool = false;
const ACCENT: bool = true;

/// The drawing in the shared drafting set of the tool or relation called `name` here.
fn drafting_name(name: &str) -> &str {
    match name {
        "arc3" => "arc-3-points",
        "circle3" => "circle-3-points",
        "rect-center" => "rectangle-center",
        "rect3" => "rectangle-3-points",
        "lasso" => "select-lasso",
        "delete" => "erase",
        "polar" => "array-polar",
        "snap" => "object-snap",
        same => same,
    }
}

/// The view and history buttons, which make nothing and so stay plain.
fn marks(name: &str) -> &'static [Mark] {
    match name {
        "undo" => &[
            Arc(12.0, 15.0, 7.5, 0.0, 150.0, INK),
            Arrow(6.5, 12.0, 4.5, 16.0),
        ],
        "redo" => &[
            Arc(12.0, 15.0, 7.5, 30.0, 180.0, INK),
            Arrow(17.5, 12.0, 19.5, 16.0),
        ],
        "fit" => &[
            Path(&[(3.0, 8.0), (3.0, 3.0), (8.0, 3.0)], INK),
            Path(&[(16.0, 3.0), (21.0, 3.0), (21.0, 8.0)], INK),
            Path(&[(21.0, 16.0), (21.0, 21.0), (16.0, 21.0)], INK),
            Path(&[(8.0, 21.0), (3.0, 21.0), (3.0, 16.0)], INK),
            Path(
                &[
                    (8.0, 8.0),
                    (16.0, 8.0),
                    (16.0, 16.0),
                    (8.0, 16.0),
                    (8.0, 8.0),
                ],
                ACCENT,
            ),
        ],
        _ => &[],
    }
}

/// Whether there is an icon of this name.
pub fn has(name: &str) -> bool {
    drafting::get(drafting_name(name)).is_some() || !marks(name).is_empty()
}

/// Draws the icon `name` in the square `rect` with the colours of `look`; `ink` is what a plain
/// one is drawn in.
pub fn paint(painter: &egui::Painter, rect: Rect, look: &Look, name: &str, ink: Color32) {
    if engineering::paint_drafting(painter, rect, look, drafting_name(name)) {
        return;
    }
    let accent = painter.ctx().global_style().visuals.hyperlink_color;
    let unit = rect.width().min(rect.height()) / 24.0;
    let origin = rect.center() - vec2(12.0, 12.0) * unit;
    let at = |(x, y): (f32, f32)| origin + vec2(x, y) * unit;
    let colour = |a: bool| if a { accent } else { ink };
    let stroke = |a: bool| Stroke::new((1.6 * unit).max(1.0), colour(a));
    let arc = |cx: f32, cy: f32, r: f32, from: f32, to: f32| -> Vec<Pos2> {
        (0..=24)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 24.0).to_radians();
                at((cx + r * a.cos(), cy - r * a.sin()))
            })
            .collect()
    };
    for mark in marks(name) {
        match *mark {
            Path(points, a) => {
                let points = points.iter().map(|&p| at(p)).collect();
                painter.add(Shape::line(points, stroke(a)));
            }
            Arc(x, y, r, from, to, a) => {
                painter.add(Shape::line(arc(x, y, r, from, to), stroke(a)));
            }
            Arrow(x0, y0, x1, y1) => {
                let (from, to) = (at((x0, y0)), at((x1, y1)));
                painter.line_segment([from, to], stroke(ACCENT));
                let along = (to - from).normalized() * 4.2 * unit;
                let side = vec2(-along.y, along.x) * 0.62;
                painter.add(Shape::convex_polygon(
                    vec![to + along * 0.25, to - along + side, to - along - side],
                    accent,
                    Stroke::NONE,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::region_editor::{Relation, Tool};

    #[test]
    fn every_tool_and_relation_wears_a_drafting_icon_of_its_own() {
        let tools = [
            &Tool::DRAW[..],
            &Tool::MODIFY,
            &Tool::TRANSFORM,
            &Tool::HOLD,
        ]
        .concat();
        let mut seen = Vec::new();
        for name in tools
            .iter()
            .filter(|&&tool| tool != Tool::Constrain)
            .map(|tool| tool.icon())
            .chain(Relation::ALL.iter().map(|relation| relation.icon()))
            .chain(["snap", "ortho"])
        {
            let drawing = drafting_name(name);
            assert!(drafting::get(drawing).is_some(), "{name}");
            assert!(!seen.contains(&drawing), "{name} repeats {drawing}");
            seen.push(drawing);
        }
        assert!(has(Tool::Constrain.icon()));
    }

    #[test]
    fn the_view_and_history_buttons_stay_plain() {
        for name in ["fit", "undo", "redo"] {
            assert!(drafting::get(drafting_name(name)).is_none(), "{name}");
            assert!(has(name), "{name}");
        }
        assert!(!has("no such tool"));
    }
}
