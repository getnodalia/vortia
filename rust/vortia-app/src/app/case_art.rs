// SPDX-License-Identifier: GPL-3.0-or-later
//! The small drawings of what a study starts from: walls in ink, the flow in the app's accent,
//! what is hot in a warm colour. Drawn in code, so they follow the theme.

use std::f32::consts::TAU;

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};
use nodalia_theme::engineering::Look;
use nodalia_theme::for_egui;

use super::newcase::Kind;

/// What there is a drawing of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Art {
    Case(Kind),
    Rectangle,
    Hole,
    Corner,
    Blank,
    PlaneFrame,
    SpaceFrame,
}

/// The sheet every drawing is made on: 72 wide and 44 tall, from its middle.
const WIDE: f32 = 36.0;
const TALL: f32 = 22.0;

struct Pen<'a> {
    painter: &'a Painter,
    middle: Pos2,
    scale: f32,
    ink: Color32,
    faint: Color32,
    flow: Color32,
    body: Color32,
    hot: Color32,
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.middle + vec2(x, y) * self.scale
    }

    fn stroke(&self, width: f32, colour: Color32) -> Stroke {
        Stroke::new(width * self.scale.max(1.0), colour)
    }

    fn line(&self, points: &[(f32, f32)], width: f32, colour: Color32) {
        let points = points.iter().map(|(x, y)| self.at(*x, *y)).collect();
        self.painter
            .add(Shape::line(points, self.stroke(width, colour)));
    }

    fn wall(&self, points: &[(f32, f32)]) {
        self.line(points, 2.0, self.ink);
    }

    fn dashed(&self, from: (f32, f32), to: (f32, f32), colour: Color32) {
        let ends = [self.at(from.0, from.1), self.at(to.0, to.1)];
        self.painter.extend(Shape::dashed_line(
            &ends,
            self.stroke(1.0, colour),
            3.0 * self.scale,
            2.5 * self.scale,
        ));
    }

    /// A closed outline, filled when it is convex.
    fn shape(&self, points: &[(f32, f32)], fill: bool) {
        let points: Vec<Pos2> = points.iter().map(|(x, y)| self.at(*x, *y)).collect();
        let stroke = self.stroke(1.8, self.ink);
        self.painter.add(if fill {
            Shape::convex_polygon(points, self.body, stroke)
        } else {
            Shape::closed_line(points, stroke)
        });
    }

    fn circle(&self, x: f32, y: f32, radius: f32, fill: Color32, edge: Color32) {
        let (at, stroke) = (self.at(x, y), self.stroke(1.8, edge));
        self.painter.circle(at, radius * self.scale, fill, stroke);
    }

    fn dot(&self, x: f32, y: f32) {
        self.painter
            .circle_filled(self.at(x, y), 2.4 * self.scale, self.flow);
    }

    /// The end of a stream at `tip`, going in the direction `along`.
    fn head(&self, tip: (f32, f32), along: Vec2) {
        let along = along.normalized();
        let side = vec2(-along.y, along.x);
        let at = self.at(tip.0, tip.1);
        let size = 4.4 * self.scale;
        let points = vec![
            at,
            at - along * size + side * size * 0.52,
            at - along * size - side * size * 0.52,
        ];
        self.painter
            .add(Shape::convex_polygon(points, self.flow, Stroke::NONE));
    }

    /// A stream: a line with a head at its end.
    fn stream(&self, points: &[(f32, f32)]) {
        self.line(points, 1.5, self.flow);
        if let [.., (x0, y0), (x1, y1)] = points {
            self.head((*x1, *y1), vec2(x1 - x0, y1 - y0));
        }
    }

    /// A stream along `y(x)`.
    fn along(&self, from: f32, to: f32, y: impl Fn(f32) -> f32) {
        let points: Vec<(f32, f32)> = (0..=24)
            .map(|i| {
                let x = from + (to - from) * i as f32 / 24.0;
                (x, y(x))
            })
            .collect();
        self.stream(&points);
    }

    /// An arc about a point, from one angle to another, in turns.
    fn arc(&self, (x, y): (f32, f32), radius: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
        (0..=20)
            .map(|i| {
                let (s, c) = (TAU * (from + (to - from) * i as f32 / 20.0)).sin_cos();
                (x + radius * c, y + radius * s)
            })
            .collect()
    }

    /// A NACA four-digit section of this thickness, its chord from -20 to 20.
    fn airfoil(&self, thick: f32) {
        let half = |t: f32| {
            40.0 * 5.0
                * thick
                * (0.2969 * t.sqrt() - 0.126 * t - 0.3516 * t * t + 0.2843 * t.powi(3)
                    - 0.1036 * t.powi(4))
        };
        let camber = |t: f32| -40.0 * 0.05 * (1.0 - (2.0 * t - 1.0).powi(2));
        let steps = |i: i32| (i as f32 / 20.0).powi(2);
        let upper = (0..=20).map(|i| (steps(i), -1.0));
        let lower = (1..20).rev().map(|i| (steps(i), 1.0));
        let points: Vec<(f32, f32)> = upper
            .chain(lower)
            .map(|(t, side)| (40.0 * t - 20.0, camber(t) + side * half(t) + 2.0))
            .collect();
        let mesh: Vec<Pos2> = points.iter().map(|(x, y)| self.at(*x, *y)).collect();
        self.painter
            .add(Shape::convex_polygon(mesh, self.body, Stroke::NONE));
        self.shape(&points, false);
    }

    /// The half height of a converging and diverging nozzle.
    fn nozzle(x: f32) -> f32 {
        if x < -8.0 {
            7.0 + 10.0 * (0.5 - 0.5 * ((x + 8.0) / 28.0 * TAU / 2.0).cos())
        } else {
            7.0 + 7.0 * ((x + 8.0) / 44.0)
        }
    }

    fn nozzle_walls(&self) {
        for side in [-1.0, 1.0] {
            let points: Vec<(f32, f32)> = (0..=36)
                .map(|i| -WIDE + 2.0 * i as f32)
                .map(|x| (x, side * Self::nozzle(x)))
                .collect();
            self.wall(&points);
        }
    }

    fn case(&self, kind: Kind) {
        match kind {
            Kind::Channel => {
                self.walls(self.ink);
                for (y, reach) in [(-8.0, 10.0), (0.0, 22.0), (8.0, 10.0)] {
                    self.stream(&[(-26.0, y), (reach, y)]);
                }
            }
            Kind::Duct => {
                self.walls(self.hot);
                for y in [-6.0, 6.0] {
                    self.stream(&[(-28.0, y), (26.0, y)]);
                }
            }
            Kind::TubeBank => {
                for (x, y) in [
                    (-14.0, -11.0),
                    (-14.0, 11.0),
                    (4.0, 0.0),
                    (22.0, -11.0),
                    (22.0, 11.0),
                ] {
                    self.circle(x, y, 6.0, self.body, self.hot);
                }
                self.along(-WIDE, WIDE, |x| -10.5 * ((x - 4.0) / 36.0 * TAU).cos());
            }
            Kind::StirredTank => {
                self.circle(0.0, 0.0, 21.0, self.body, self.ink);
                for turn in 0..4 {
                    let (s, c) = (TAU * turn as f32 / 4.0).sin_cos();
                    self.wall(&[(21.0 * c, 21.0 * s), (16.0 * c, 16.0 * s)]);
                    let (s, c) = (TAU * (turn as f32 + 0.5) / 4.0).sin_cos();
                    self.wall(&[(0.0, 0.0), (9.0 * c, 9.0 * s)]);
                }
                self.circle(0.0, 0.0, 2.6, self.ink, self.ink);
                self.stream(&self.arc((0.0, 0.0), 13.0, 0.03, 0.37));
                self.stream(&self.arc((0.0, 0.0), 13.0, 0.53, 0.87));
            }
            Kind::Impeller => {
                let spiral: Vec<(f32, f32)> = (0..=60)
                    .map(|i| {
                        let turn = 0.06 + 0.94 * i as f32 / 60.0;
                        let (s, c) = (TAU * turn).sin_cos();
                        let r = 14.5 + 8.5 * turn;
                        (r * c - 2.0, 2.0 - r * s)
                    })
                    .collect();
                self.wall(&spiral);
                self.wall(&[(21.0, 2.0), (21.0, -22.0)]);
                self.wall(&[(12.0, -4.0), (12.0, -22.0)]);
                for blade in 0..8 {
                    let curve: Vec<(f32, f32)> = (0..=8)
                        .map(|i| {
                            let part = i as f32 / 8.0;
                            let (s, c) = (TAU * blade as f32 / 8.0 - 0.9 * part).sin_cos();
                            let r = 5.0 + 6.5 * part;
                            (r * c - 2.0, 2.0 - r * s)
                        })
                        .collect();
                    self.line(&curve, 1.8, self.ink);
                }
                self.stream(&[(16.5, -2.0), (16.5, -20.0)]);
            }
            Kind::Elbow => {
                self.wall(&[(-32.0, 1.0), (-2.0, 1.0), (2.0, -3.0), (2.0, -21.0)]);
                self.wall(&[(-32.0, 17.0), (8.0, 17.0)]);
                self.wall(&[(14.0, 17.0), (20.0, 11.0), (20.0, -21.0)]);
                self.wall(&[(8.0, 17.0), (8.0, 22.0)]);
                self.wall(&[(14.0, 17.0), (14.0, 22.0)]);
                let mut bend = vec![(-28.0, 9.0), (3.0, 9.0)];
                bend.extend(self.arc((3.0, 1.0), 8.0, 0.25, 0.0));
                bend.push((11.0, -17.0));
                self.stream(&bend);
            }
            Kind::Cavity => {
                self.wall(&[(-19.0, -15.0), (-19.0, 19.0), (19.0, 19.0), (19.0, -15.0)]);
                self.stream(&[(-17.0, -17.0), (19.0, -17.0)]);
                self.stream(&self.arc((0.0, 3.0), 10.0, -0.3, 0.55));
            }
            Kind::Enclosure => {
                self.wall(&[(-19.0, -19.0), (19.0, -19.0)]);
                self.wall(&[(-19.0, 19.0), (19.0, 19.0)]);
                self.line(&[(-19.0, -19.0), (-19.0, 19.0)], 3.0, self.hot);
                self.line(&[(19.0, -19.0), (19.0, 19.0)], 3.0, self.flow);
                self.stream(&self.arc((0.0, 0.0), 10.0, 0.4, 1.2));
            }
            Kind::Plate => {
                self.wall(&[(-20.0, 16.0), (WIDE, 16.0)]);
                let layer: Vec<(f32, f32)> = (0..=28)
                    .map(|i| -20.0 + 2.0 * i as f32)
                    .map(|x| (x, 16.0 - 2.4 * (x + 20.0).sqrt()))
                    .collect();
                self.line(&layer, 1.2, self.faint);
                for (y, reach) in [(-15.0, 26.0), (-6.0, 26.0), (3.0, 22.0), (11.0, 8.0)] {
                    self.stream(&[(-WIDE, y), (reach, y)]);
                }
            }
            Kind::Airfoil | Kind::TransonicAirfoil => {
                let round = |x: f32| (-(x + 4.0).powi(2) / 260.0).exp();
                self.along(-WIDE, WIDE, |x| -8.0 - 7.0 * round(x));
                self.along(-WIDE, WIDE, |x| 11.0 + 2.0 * round(x));
                self.airfoil(0.17);
                if kind == Kind::TransonicAirfoil {
                    self.line(&[(8.0, -4.0), (10.0, -20.0)], 2.4, self.hot);
                }
            }
            Kind::PlanarNozzle => {
                self.nozzle_walls();
                self.stream(&[(-30.0, 0.0), (28.0, 0.0)]);
            }
            Kind::AxisymmetricNozzle => {
                self.nozzle_walls();
                self.dashed((-WIDE, 0.0), (WIDE, 0.0), self.faint);
                let half = Self::nozzle(28.0);
                let ring: Vec<(f32, f32)> = self
                    .arc((0.0, 0.0), 1.0, 0.0, 1.0)
                    .iter()
                    .map(|(x, y)| (28.0 + 4.0 * x, half * y))
                    .collect();
                self.line(&ring, 1.4, self.ink);
                self.stream(&[(-30.0, 0.0), (18.0, 0.0)]);
            }
            Kind::Jet => {
                self.line(&[(-16.0, -21.0), (-16.0, -4.0)], 4.0, self.ink);
                self.line(&[(-16.0, 4.0), (-16.0, 21.0)], 4.0, self.ink);
                self.stream(&[(-34.0, 0.0), (32.0, 0.0)]);
                self.stream(&[(-14.0, -2.5), (24.0, -13.0)]);
                self.stream(&[(-14.0, 2.5), (24.0, 13.0)]);
            }
            Kind::Sketch => {
                let wall = [(-32.0, -14.0), (-14.0, -14.0), (0.0, -4.0), (30.0, -12.0)];
                self.wall(&wall);
                self.dashed((-WIDE, 16.0), (WIDE, 16.0), self.faint);
                self.line(&[(0.0, 0.0), (0.0, 14.0)], 1.2, self.flow);
                self.head((0.0, 0.0), vec2(0.0, -1.0));
                self.head((0.0, 16.0), vec2(0.0, 1.0));
                for (x, y) in wall {
                    self.dot(x, y);
                }
            }
            Kind::Region => {
                let outline = [
                    (-20.0, -13.0),
                    (6.0, -13.0),
                    (14.0, -4.0),
                    (20.0, -4.0),
                    (20.0, 14.0),
                    (-20.0, 14.0),
                ];
                self.shape(&outline, false);
                for (x, y) in outline {
                    self.dot(x, y);
                }
                self.stream(&[(-WIDE, 1.0), (-10.0, 1.0)]);
                self.stream(&[(10.0, 5.0), (WIDE, 5.0)]);
            }
            Kind::Imported => {
                self.shape(
                    &[
                        (-18.0, 10.0),
                        (-18.0, 3.0),
                        (-10.0, 1.0),
                        (-4.0, -6.0),
                        (8.0, -6.0),
                        (13.0, 1.0),
                        (19.0, 3.0),
                        (19.0, 10.0),
                    ],
                    true,
                );
                self.circle(-10.0, 10.0, 3.6, self.body, self.ink);
                self.circle(11.0, 10.0, 3.6, self.body, self.ink);
                let round = |x: f32| (-(x - 2.0).powi(2) / 220.0).exp();
                self.along(-WIDE, WIDE, |x| -3.0 - 9.0 * round(x));
                self.along(-WIDE, WIDE, |x| -11.0 - 6.5 * round(x));
            }
            Kind::Inside => {
                self.wall(&[(-34.0, -4.0), (-7.0, -4.0), (-7.0, -21.0)]);
                self.wall(&[(7.0, -21.0), (7.0, -4.0), (34.0, -4.0)]);
                self.wall(&[(-34.0, 13.0), (34.0, 13.0)]);
                self.stream(&[(-30.0, 4.5), (28.0, 4.5)]);
                self.stream(&[(0.0, 4.5), (0.0, -17.0)]);
            }
            Kind::Modelled => {
                let (a, b) = ((0.0, -20.0), (0.0, 20.0));
                let (l, r) = (18.0, 10.0);
                self.shape(&[a, (l, -r), (l, r), b, (-l, r), (-l, -r)], true);
                self.line(&[(-l, -r), (0.0, 0.0), (l, -r)], 1.6, self.flow);
                self.line(&[(0.0, 0.0), b], 1.6, self.flow);
            }
        }
    }

    fn walls(&self, colour: Color32) {
        for y in [-16.0, 16.0] {
            self.line(&[(-WIDE, y), (WIDE, y)], 2.0, colour);
        }
    }

    /// An outline with the dots its corners are moved by.
    fn outline(&self, points: &[(f32, f32)], fill: bool) {
        self.shape(points, fill);
        for (x, y) in points {
            self.dot(*x, *y);
        }
    }
}

const PLATE: [(f32, f32); 4] = [(-25.0, -15.0), (25.0, -15.0), (25.0, 15.0), (-25.0, 15.0)];

/// Paints a drawing, its height that of `rect` and as wide as it needs around its middle.
pub(super) fn paint(painter: &Painter, rect: Rect, look: &Look, art: Art) {
    let p = &look.palette;
    let pen = Pen {
        painter,
        middle: rect.center(),
        scale: rect.height() / (2.0 * TALL),
        ink: for_egui::color(p.text_primary),
        faint: for_egui::color(p.text_tertiary),
        flow: for_egui::color(p.accent_default),
        body: for_egui::color(p.accent_subtle),
        hot: for_egui::color(p.status_danger_fg),
    };
    match art {
        Art::Case(kind) => pen.case(kind),
        Art::Rectangle => pen.outline(&PLATE, true),
        Art::Hole => {
            pen.outline(&PLATE, true);
            pen.circle(0.0, 0.0, 7.0, for_egui::color(p.surface_panel), pen.ink);
        }
        Art::Corner => {
            let (a, b) = (
                [(-22.0, -18.0), (-4.0, -18.0), (-4.0, 18.0), (-22.0, 18.0)],
                [(-4.0, 0.0), (22.0, 0.0), (22.0, 18.0), (-4.0, 18.0)],
            );
            for part in [a, b] {
                let points = part.iter().map(|(x, y)| pen.at(*x, *y)).collect();
                painter.add(Shape::convex_polygon(points, pen.body, Stroke::NONE));
            }
            pen.outline(
                &[
                    (-22.0, -18.0),
                    (-4.0, -18.0),
                    (-4.0, 0.0),
                    (22.0, 0.0),
                    (22.0, 18.0),
                    (-22.0, 18.0),
                ],
                false,
            );
        }
        Art::Blank => {
            for (from, to) in PLATE.iter().zip(PLATE.iter().cycle().skip(1)).skip(1) {
                pen.dashed(*from, *to, pen.faint);
            }
            pen.wall(&[(-25.0, -15.0), (12.0, -15.0)]);
            pen.dot(-25.0, -15.0);
            pen.dot(12.0, -15.0);
        }
        Art::PlaneFrame => {
            pen.wall(&[
                (-22.0, 16.0),
                (-22.0, -8.0),
                (0.0, -19.0),
                (22.0, -8.0),
                (22.0, 16.0),
            ]);
            for x in [-22.0, 22.0] {
                pen.line(&[(x - 6.0, 18.0), (x + 6.0, 18.0)], 2.0, pen.faint);
                pen.dot(x, 16.0);
                pen.dot(x, -8.0);
            }
            pen.dot(0.0, -19.0);
        }
        Art::SpaceFrame => {
            let foot = [(-22.0, 12.0), (2.0, 20.0), (24.0, 9.0), (0.0, 2.0)];
            let top = foot.map(|(x, y)| (x, y - 22.0));
            for (i, (foot, top)) in foot.iter().zip(&top).enumerate() {
                let colour = if i == 3 { pen.faint } else { pen.ink };
                pen.line(&[*foot, *top], 2.0, colour);
            }
            for (a, b) in top.iter().zip(top.iter().cycle().skip(1)) {
                pen.wall(&[*a, *b]);
            }
            for (x, y) in top.iter().chain(&foot) {
                pen.dot(*x, *y);
            }
        }
    }
}
