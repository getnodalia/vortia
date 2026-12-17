// SPDX-License-Identifier: GPL-3.0-or-later
//! Picking by dragging, as a CAD does (a window or a lasso), and the tools that build on the
//! drawing: tangent arcs, rotated and centred rectangles, breaking an edge and measuring.

use super::{RegionEditor, Tool};
use crate::i18n::tr;
use vortia_sketch::{Constraint, Entity};

/// What is being dragged over the drawing to pick what it covers.
#[derive(Clone, Debug)]
pub struct Marquee {
    /// Where it started and where the pointer has been since.
    pub path: Vec<(f64, f64)>,
    /// A free outline rather than a rectangle.
    pub lasso: bool,
}

impl Marquee {
    /// Dragged to the right it takes only what is wholly inside; to the left, whatever it
    /// touches. A lasso is a closed loop that ends near where it began, so which way it went
    /// says nothing: it always takes what is inside.
    pub fn crossing(&self) -> bool {
        if self.lasso {
            return false;
        }
        match (self.path.first(), self.path.last()) {
            (Some(a), Some(b)) => b.0 < a.0,
            _ => false,
        }
    }

    /// The outline that picks, closed.
    pub fn outline(&self) -> Vec<(f64, f64)> {
        if self.lasso {
            return self.path.clone();
        }
        match (self.path.first(), self.path.last()) {
            (Some(&a), Some(&b)) => vec![a, (b.0, a.1), b, (a.0, b.1)],
            _ => Vec::new(),
        }
    }
}

fn inside(outline: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut odd = false;
    let n = outline.len();
    for i in 0..n {
        let (Some(&a), Some(&b)) = (outline.get(i), outline.get((i + 1) % n)) else {
            continue;
        };
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) {
            odd = !odd;
        }
    }
    odd
}

fn cross(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let turn = |o: (f64, f64), p: (f64, f64), q: (f64, f64)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    turn(a, b, c) * turn(a, b, d) < 0.0 && turn(c, d, a) * turn(c, d, b) < 0.0
}

fn touches(outline: &[(f64, f64)], edge: &[(f64, f64)]) -> bool {
    let n = outline.len();
    edge.iter().any(|&p| inside(outline, p))
        || edge.windows(2).any(|w| {
            let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
                return false;
            };
            (0..n).any(|i| {
                matches!((outline.get(i), outline.get((i + 1) % n)),
                    (Some(&c), Some(&d)) if cross(a, b, c, d))
            })
        })
}

impl RegionEditor {
    /// Adds to the selection what the window or lasso covers.
    pub(super) fn pick_marquee(&mut self, marquee: &Marquee) {
        let outline = marquee.outline();
        if outline.len() < 3 {
            return;
        }
        let crossing = marquee.crossing();
        for (i, edge) in self.drawing().iter().enumerate() {
            let taken = if crossing {
                touches(&outline, &edge.points)
            } else {
                !edge.points.is_empty() && edge.points.iter().all(|&p| inside(&outline, p))
            };
            if taken && !self.selection.contains(&i) {
                self.selection.push(i);
            }
        }
        self.problem = None;
    }

    pub fn select_all(&mut self) {
        self.selection = (0..self.drawing().len()).collect();
    }

    /// Dimensions an edge by itself: the length of a line, the radius of an arc or a circle.
    pub(super) fn dimension_edge(&mut self, edge: usize) {
        match self.sketch().entities.get(edge).copied() {
            Some(Entity::Line { a, b }) => {
                let measure = self.measure;
                self.edit(|s| s.dimension_points(a, b, measure));
            }
            Some(
                Entity::Arc {
                    start: rim, center, ..
                }
                | Entity::Circle { rim, center },
            ) => {
                self.edit(|s| {
                    let radius = match (s.points.get(rim), s.points.get(center)) {
                        (Some(p), Some(c)) => (p.x - c.x).hypot(p.y - c.y),
                        _ => 0.0,
                    };
                    s.constrain(Constraint::Radius {
                        arc: edge,
                        value: radius,
                    });
                    s.solve().map(|_| ())
                });
            }
            None => {}
        }
        self.cancel();
    }

    /// A click of the tools kept here.
    pub(super) fn act_more(&mut self, x: f64, y: f64, landed: (f64, f64), tolerance: f64) {
        match self.tool {
            Tool::CenterRectangle => match self.picked.first().copied() {
                None => self.picked.push(landed),
                Some(c) => {
                    let other = (2.0 * c.0 - landed.0, 2.0 * c.1 - landed.1);
                    self.edit(|s| s.draw_rectangle(other, landed, tolerance));
                    self.picked.clear();
                }
            },
            Tool::Rectangle3 => {
                self.picked.push(landed);
                if let &[a, b, c] = self.picked.as_slice() {
                    let corners = rectangle3(a, b, c);
                    self.picked.clear();
                    let Some([a, b, c, d]) = corners else {
                        return;
                    };
                    self.edit(|s| {
                        for (from, to) in [(a, b), (b, c), (c, d), (d, a)] {
                            s.draw_line(from, to, tolerance)?;
                        }
                        Ok(())
                    });
                }
            }
            Tool::TangentArc => match self.picked.first().copied() {
                None => match self.tangent_at(landed, tolerance) {
                    Some(_) => self.picked.push(landed),
                    None => {
                        self.problem = Some(tr("Start at the end of a line or an arc.").into());
                    }
                },
                Some(start) => {
                    if let Some(t) = self.tangent_at(start, tolerance) {
                        self.tangent_arc(start, t, landed, tolerance);
                    }
                    self.picked.clear();
                }
            },
            Tool::Break => match self.sketch.entity_near(x, y, tolerance) {
                Some(entity) => {
                    self.edit(|s| s.break_at(entity, x, y));
                }
                None => self.problem = Some(tr("Click an edge to break it.").into()),
            },
            Tool::Measure => {
                if self.picked.len() >= 2 {
                    self.picked.clear();
                }
                self.picked.push(landed);
            }
            _ => {}
        }
    }

    /// The direction the drawing leaves an end point in, going on from the edge that ends there.
    fn tangent_at(&self, p: (f64, f64), tolerance: f64) -> Option<(f64, f64)> {
        let sketch = self.sketch();
        let at = |id: usize| sketch.points.get(id).map(|q| (q.x, q.y));
        let near = |id: usize| at(id).is_some_and(|q| (q.0 - p.0).hypot(q.1 - p.1) <= tolerance);
        sketch.entities.iter().rev().find_map(|e| match *e {
            Entity::Line { a, b } if near(a) || near(b) => {
                let (from, to) = if near(b) { (a, b) } else { (b, a) };
                let (f, t) = (at(from)?, at(to)?);
                Some((t.0 - f.0, t.1 - f.1))
            }
            Entity::Arc { start, end, center } if near(start) || near(end) => {
                let c = at(center)?;
                let q = at(if near(end) { end } else { start })?;
                // Arcs run counter-clockwise: leaving the start goes the other way.
                let ccw = (-(q.1 - c.1), q.0 - c.0);
                Some(if near(end) { ccw } else { (-ccw.0, -ccw.1) })
            }
            _ => None,
        })
    }

    fn tangent_arc(&mut self, start: (f64, f64), t: (f64, f64), end: (f64, f64), tolerance: f64) {
        let length = t.0.hypot(t.1);
        let d = (end.0 - start.0, end.1 - start.1);
        if length <= 0.0 || d.0.hypot(d.1) <= tolerance / 8.0 {
            return;
        }
        let n = (-t.1 / length, t.0 / length);
        let side = n.0 * d.0 + n.1 * d.1;
        if side.abs() <= 1.0e-9 * d.0.hypot(d.1) {
            self.edit(|s| s.draw_line(start, end, tolerance));
            return;
        }
        let radius = (d.0 * d.0 + d.1 * d.1) / (2.0 * side);
        let centre = (start.0 + n.0 * radius, start.1 + n.1 * radius);
        let (from, to) = if radius > 0.0 {
            (start, end)
        } else {
            (end, start)
        };
        self.edit(|s| s.draw_arc(centre, from, to, tolerance));
    }
}

/// The corners of a rectangle with the side `a`–`b` and the other side reaching towards `c`.
pub(super) fn rectangle3(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Option<[(f64, f64); 4]> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return None;
    }
    let n = (-dy / length, dx / length);
    let h = n.0 * (c.0 - a.0) + n.1 * (c.1 - a.1);
    (h.abs() > 1.0e-9).then_some({
        [
            a,
            b,
            (b.0 + n.0 * h, b.1 + n.1 * h),
            (a.0 + n.0 * h, a.1 + n.1 * h),
        ]
    })
}
