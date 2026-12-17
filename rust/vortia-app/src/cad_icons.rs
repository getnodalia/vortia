// SPDX-License-Identifier: GPL-3.0-or-later
//! The icons of the sketch editor, drawn as CADs draw theirs: thin flat strokes for the geometry,
//! and the accent colour for what the tool does to it (the points it takes, the way it moves).
//! Each is a list of marks on a 24 by 24 grid.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, vec2};

/// A stroke or a mark of an icon. `true` draws it in the accent colour.
#[derive(Clone, Copy)]
enum Mark {
    /// A path through the points.
    Path(&'static [(f32, f32)], bool),
    /// The same, dashed.
    Dash(&'static [(f32, f32)], bool),
    Circle(f32, f32, f32, bool),
    /// An arc about a centre from one angle to another, in degrees counter-clockwise.
    Arc(f32, f32, f32, f32, f32, bool),
    /// A point the tool takes: a small filled square.
    Node(f32, f32),
    /// An arrow from the first place to the second.
    Arrow(f32, f32, f32, f32),
}

use Mark::{Arc, Arrow, Circle, Dash, Node, Path};

const INK: bool = false;
const ACCENT: bool = true;

fn marks(name: &str) -> &'static [Mark] {
    match name {
        "select" => &[Path(
            &[
                (6.0, 3.0),
                (6.0, 19.0),
                (10.5, 15.0),
                (13.5, 21.5),
                (16.5, 20.0),
                (13.5, 14.0),
                (19.0, 13.5),
                (6.0, 3.0),
            ],
            INK,
        )],
        "line" => &[
            Path(&[(4.0, 20.0), (20.0, 4.0)], INK),
            Node(4.0, 20.0),
            Node(20.0, 4.0),
        ],
        "arc" => &[
            Arc(12.0, 17.0, 9.0, 0.0, 180.0, INK),
            Node(3.0, 17.0),
            Node(21.0, 17.0),
            Node(12.0, 17.0),
        ],
        "arc3" => &[
            Arc(12.0, 17.0, 9.0, 0.0, 180.0, INK),
            Node(3.0, 17.0),
            Node(12.0, 8.0),
            Node(21.0, 17.0),
        ],
        "rectangle" => &[
            Path(
                &[
                    (3.5, 6.0),
                    (20.5, 6.0),
                    (20.5, 18.0),
                    (3.5, 18.0),
                    (3.5, 6.0),
                ],
                INK,
            ),
            Node(3.5, 18.0),
            Node(20.5, 6.0),
        ],
        "circle" => &[
            Circle(12.0, 12.0, 9.0, INK),
            Path(&[(12.0, 12.0), (18.4, 5.6)], ACCENT),
            Node(12.0, 12.0),
        ],
        "circle3" => &[
            Circle(12.0, 12.0, 9.0, INK),
            Node(12.0, 3.0),
            Node(4.2, 16.5),
            Node(19.8, 16.5),
        ],
        "slot" => &[
            Path(&[(8.0, 6.5), (16.0, 6.5)], INK),
            Arc(16.0, 12.0, 5.5, -90.0, 90.0, INK),
            Path(&[(16.0, 17.5), (8.0, 17.5)], INK),
            Arc(8.0, 12.0, 5.5, 90.0, 270.0, INK),
            Node(8.0, 12.0),
            Node(16.0, 12.0),
        ],
        "polygon" => &[
            Path(
                &[
                    (12.0, 3.0),
                    (19.8, 7.5),
                    (19.8, 16.5),
                    (12.0, 21.0),
                    (4.2, 16.5),
                    (4.2, 7.5),
                    (12.0, 3.0),
                ],
                INK,
            ),
            Node(12.0, 12.0),
        ],
        "lasso" => &[
            Dash(
                &[
                    (4.0, 9.0),
                    (7.0, 4.0),
                    (14.0, 3.0),
                    (20.0, 7.0),
                    (19.0, 13.0),
                    (12.0, 15.0),
                    (6.0, 13.0),
                    (4.0, 9.0),
                ],
                ACCENT,
            ),
            Path(&[(8.0, 14.0), (6.0, 18.0), (8.0, 21.0)], INK),
        ],
        "rect-center" => &[
            Path(
                &[
                    (3.5, 6.0),
                    (20.5, 6.0),
                    (20.5, 18.0),
                    (3.5, 18.0),
                    (3.5, 6.0),
                ],
                INK,
            ),
            Path(&[(12.0, 12.0), (20.5, 6.0)], ACCENT),
            Node(12.0, 12.0),
        ],
        "rect3" => &[
            Path(
                &[
                    (3.0, 14.0),
                    (15.0, 3.0),
                    (21.0, 10.0),
                    (9.0, 21.0),
                    (3.0, 14.0),
                ],
                INK,
            ),
            Node(3.0, 14.0),
            Node(15.0, 3.0),
            Node(21.0, 10.0),
        ],
        "arc-tangent" => &[
            Path(&[(3.0, 19.0), (11.0, 19.0)], INK),
            Arc(11.0, 11.0, 8.0, 270.0, 450.0, ACCENT),
            Node(11.0, 19.0),
            Node(11.0, 3.0),
        ],
        "break" => &[
            Path(&[(3.0, 17.0), (9.0, 13.0)], INK),
            Path(&[(15.0, 9.0), (21.0, 5.0)], INK),
            Node(9.0, 13.0),
            Node(15.0, 9.0),
        ],
        "measure" => &[
            Path(
                &[
                    (3.0, 16.0),
                    (16.0, 3.0),
                    (21.0, 8.0),
                    (8.0, 21.0),
                    (3.0, 16.0),
                ],
                INK,
            ),
            Path(&[(8.0, 11.0), (11.0, 14.0)], ACCENT),
            Path(&[(12.0, 7.0), (15.0, 10.0)], ACCENT),
        ],
        "trim" => &[
            Path(&[(12.0, 3.0), (12.0, 21.0)], INK),
            Path(&[(3.0, 12.0), (12.0, 12.0)], INK),
            Dash(&[(12.0, 12.0), (21.0, 12.0)], ACCENT),
            Path(&[(15.5, 5.5), (20.5, 10.5)], ACCENT),
            Path(&[(20.5, 5.5), (15.5, 10.5)], ACCENT),
        ],
        "extend" => &[
            Path(&[(20.0, 3.0), (20.0, 21.0)], INK),
            Path(&[(3.0, 12.0), (10.0, 12.0)], INK),
            Arrow(10.0, 12.0, 19.0, 12.0),
        ],
        "fillet" => &[
            Path(&[(4.0, 4.0), (4.0, 11.0)], INK),
            Arc(13.0, 11.0, 9.0, 180.0, 270.0, ACCENT),
            Path(&[(13.0, 20.0), (20.0, 20.0)], INK),
            Dash(&[(4.0, 11.0), (4.0, 20.0), (13.0, 20.0)], INK),
        ],
        "chamfer" => &[
            Path(&[(4.0, 4.0), (4.0, 12.0)], INK),
            Path(&[(4.0, 12.0), (12.0, 20.0)], ACCENT),
            Path(&[(12.0, 20.0), (20.0, 20.0)], INK),
            Dash(&[(4.0, 12.0), (4.0, 20.0), (12.0, 20.0)], INK),
        ],
        "offset" => &[
            Path(&[(3.0, 9.0), (3.0, 21.0), (15.0, 21.0)], INK),
            Path(&[(9.0, 3.0), (9.0, 15.0), (21.0, 15.0)], ACCENT),
            Arrow(4.5, 19.5, 8.0, 16.0),
        ],
        "delete" => &[
            Path(&[(4.0, 6.5), (20.0, 6.5)], INK),
            Path(&[(9.0, 6.5), (9.0, 3.5), (15.0, 3.5), (15.0, 6.5)], INK),
            Path(&[(6.0, 6.5), (7.0, 20.5), (17.0, 20.5), (18.0, 6.5)], INK),
            Path(&[(10.0, 10.0), (10.0, 17.0)], ACCENT),
            Path(&[(14.0, 10.0), (14.0, 17.0)], ACCENT),
        ],
        "move" => &[
            Arrow(12.0, 12.0, 12.0, 2.5),
            Arrow(12.0, 12.0, 12.0, 21.5),
            Arrow(12.0, 12.0, 2.5, 12.0),
            Arrow(12.0, 12.0, 21.5, 12.0),
        ],
        "copy" => &[
            Path(
                &[
                    (3.5, 3.5),
                    (15.0, 3.5),
                    (15.0, 15.0),
                    (3.5, 15.0),
                    (3.5, 3.5),
                ],
                INK,
            ),
            Path(
                &[
                    (9.0, 15.0),
                    (9.0, 20.5),
                    (20.5, 20.5),
                    (20.5, 9.0),
                    (15.0, 9.0),
                ],
                ACCENT,
            ),
        ],
        "rotate" => &[
            Arc(12.0, 12.0, 8.5, 30.0, 320.0, INK),
            Arrow(17.0, 5.0, 20.5, 9.0),
            Node(12.0, 12.0),
        ],
        "scale" => &[
            Path(
                &[
                    (3.5, 12.0),
                    (12.0, 12.0),
                    (12.0, 20.5),
                    (3.5, 20.5),
                    (3.5, 12.0),
                ],
                INK,
            ),
            Dash(
                &[
                    (3.5, 12.0),
                    (3.5, 3.5),
                    (20.5, 3.5),
                    (20.5, 20.5),
                    (12.0, 20.5),
                ],
                INK,
            ),
            Arrow(12.0, 12.0, 19.0, 5.0),
        ],
        "mirror" => &[
            Dash(&[(12.0, 2.0), (12.0, 22.0)], ACCENT),
            Path(&[(9.0, 6.0), (9.0, 18.0), (2.5, 18.0), (9.0, 6.0)], INK),
            Path(
                &[(15.0, 6.0), (15.0, 18.0), (21.5, 18.0), (15.0, 6.0)],
                ACCENT,
            ),
        ],
        "array" => &[
            Path(
                &[(3.0, 3.0), (9.0, 3.0), (9.0, 9.0), (3.0, 9.0), (3.0, 3.0)],
                INK,
            ),
            Path(
                &[
                    (15.0, 3.0),
                    (21.0, 3.0),
                    (21.0, 9.0),
                    (15.0, 9.0),
                    (15.0, 3.0),
                ],
                ACCENT,
            ),
            Path(
                &[
                    (3.0, 15.0),
                    (9.0, 15.0),
                    (9.0, 21.0),
                    (3.0, 21.0),
                    (3.0, 15.0),
                ],
                ACCENT,
            ),
            Path(
                &[
                    (15.0, 15.0),
                    (21.0, 15.0),
                    (21.0, 21.0),
                    (15.0, 21.0),
                    (15.0, 15.0),
                ],
                ACCENT,
            ),
        ],
        "polar" => &[
            Circle(12.0, 4.5, 2.5, INK),
            Circle(19.5, 12.0, 2.5, ACCENT),
            Circle(12.0, 19.5, 2.5, ACCENT),
            Circle(4.5, 12.0, 2.5, ACCENT),
            Node(12.0, 12.0),
        ],
        "dimension" => &[
            Path(&[(3.5, 5.0), (3.5, 20.0)], INK),
            Path(&[(20.5, 5.0), (20.5, 20.0)], INK),
            Arrow(12.0, 9.0, 4.0, 9.0),
            Arrow(12.0, 9.0, 20.0, 9.0),
            Path(&[(3.5, 18.0), (20.5, 18.0)], INK),
        ],
        "horizontal" => &[
            Path(&[(3.0, 12.0), (21.0, 12.0)], INK),
            Node(3.0, 12.0),
            Node(21.0, 12.0),
        ],
        "vertical" => &[
            Path(&[(12.0, 3.0), (12.0, 21.0)], INK),
            Node(12.0, 3.0),
            Node(12.0, 21.0),
        ],
        "parallel" => &[
            Path(&[(4.0, 17.0), (15.0, 4.0)], INK),
            Path(&[(9.0, 20.0), (20.0, 7.0)], ACCENT),
        ],
        "perpendicular" => &[
            Path(&[(3.0, 19.0), (21.0, 19.0)], INK),
            Path(&[(12.0, 19.0), (12.0, 4.0)], ACCENT),
        ],
        "equal" => &[
            Path(&[(5.0, 9.0), (19.0, 9.0)], ACCENT),
            Path(&[(5.0, 15.0), (19.0, 15.0)], ACCENT),
        ],
        "tangent" => &[
            Circle(10.0, 14.0, 7.0, INK),
            Path(&[(8.0, 2.5), (21.5, 16.0)], ACCENT),
        ],
        "coincident" => &[
            Path(&[(3.0, 21.0), (12.0, 12.0), (21.0, 17.0)], INK),
            Circle(12.0, 12.0, 4.0, ACCENT),
            Node(12.0, 12.0),
        ],
        "fix" => &[
            Path(
                &[
                    (5.5, 11.0),
                    (18.5, 11.0),
                    (18.5, 21.0),
                    (5.5, 21.0),
                    (5.5, 11.0),
                ],
                INK,
            ),
            Arc(12.0, 8.5, 4.5, 0.0, 180.0, ACCENT),
            Path(&[(7.5, 8.5), (7.5, 11.0)], ACCENT),
            Path(&[(16.5, 8.5), (16.5, 11.0)], ACCENT),
        ],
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
        "snap" => &[
            Path(
                &[
                    (7.0, 7.0),
                    (17.0, 7.0),
                    (17.0, 17.0),
                    (7.0, 17.0),
                    (7.0, 7.0),
                ],
                ACCENT,
            ),
            Path(&[(12.0, 2.0), (12.0, 22.0)], INK),
            Path(&[(2.0, 12.0), (22.0, 12.0)], INK),
        ],
        "ortho" => &[
            Path(&[(5.0, 3.0), (5.0, 19.0), (21.0, 19.0)], INK),
            Path(&[(5.0, 13.0), (11.0, 13.0), (11.0, 19.0)], ACCENT),
        ],
        _ => &[],
    }
}

/// Whether there is an icon of this name.
pub fn has(name: &str) -> bool {
    !marks(name).is_empty()
}

/// Draws the icon `name` in the square `rect`.
pub fn paint(painter: &egui::Painter, rect: Rect, name: &str, ink: Color32, accent: Color32) {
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
            Dash(points, a) => {
                let points: Vec<Pos2> = points.iter().map(|&p| at(p)).collect();
                painter.extend(Shape::dashed_line(
                    &points,
                    stroke(a),
                    2.6 * unit,
                    2.0 * unit,
                ));
            }
            Circle(x, y, r, a) => {
                painter.circle_stroke(at((x, y)), r * unit, stroke(a));
            }
            Arc(x, y, r, from, to, a) => {
                painter.add(Shape::line(arc(x, y, r, from, to), stroke(a)));
            }
            Node(x, y) => {
                let square = Rect::from_center_size(at((x, y)), vec2(4.4, 4.4) * unit);
                painter.rect_filled(square, unit, accent);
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
