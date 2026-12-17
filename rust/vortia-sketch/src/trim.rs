//! Where edges cross, and what a CAD does with that: split an edge at a point on it, trim the
//! piece clicked back to the edges that cross it, and carry a line on to the next one.

use std::f64::consts::TAU;

use crate::error::{Result, SketchError};
use crate::model::{Constraint, Entity, MAX_ENTITIES, PointId, Sketch};

fn invalid(message: impl Into<String>) -> SketchError {
    SketchError::Invalid(message.into())
}

/// How near, as a part of an edge's own size, two places count as one.
const SAME: f64 = 1.0e-7;

/// How near, in millimetres, two places must be to share a point. Fixed, so that a small feature
/// far from the origin is not welded together.
pub(crate) const WELD: f64 = 1.0e-6;

/// An edge as exact geometry.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Curve {
    Segment((f64, f64), (f64, f64)),
    /// Centre, radius, the angle it starts at and how far round it goes, counter-clockwise.
    Round((f64, f64), f64, f64, f64),
}

impl Curve {
    pub(crate) fn size(self) -> f64 {
        match self {
            Curve::Segment(a, b) => (b.0 - a.0).hypot(b.1 - a.1),
            Curve::Round(_, r, _, sweep) => r * sweep,
        }
    }

    /// The point at `t`, from `0` at the start to `1` at the end.
    pub(crate) fn at(self, t: f64) -> (f64, f64) {
        match self {
            Curve::Segment(a, b) => (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t),
            Curve::Round(c, r, from, sweep) => {
                let angle = from + sweep * t;
                (c.0 + r * angle.cos(), c.1 + r * angle.sin())
            }
        }
    }

    /// The `t` of the place on the curve nearest to `p`.
    pub(crate) fn nearest(self, p: (f64, f64)) -> f64 {
        match self {
            Curve::Segment(a, b) => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l2 = dx * dx + dy * dy;
                if l2 <= 0.0 {
                    0.0
                } else {
                    (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
                }
            }
            Curve::Round(c, _, from, sweep) => {
                let turned = ((p.1 - c.1).atan2(p.0 - c.0) - from).rem_euclid(TAU);
                if turned <= sweep {
                    turned / sweep
                } else if turned - sweep < TAU - turned {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }

    pub(crate) fn distance(self, p: (f64, f64)) -> f64 {
        let q = self.at(self.nearest(p));
        (q.0 - p.0).hypot(q.1 - p.1)
    }

    /// Where the whole line or circle of `self` and of `other` meet, on either of them or not.
    pub(crate) fn meetings(self, other: Curve) -> Vec<(f64, f64)> {
        match (self, other) {
            (Curve::Segment(a, b), Curve::Segment(c, d)) => {
                let (r, s) = ((b.0 - a.0, b.1 - a.1), (d.0 - c.0, d.1 - c.1));
                let cross = r.0 * s.1 - r.1 * s.0;
                if cross.abs() <= SAME * r.0.hypot(r.1) * s.0.hypot(s.1) {
                    return Vec::new();
                }
                let t = ((c.0 - a.0) * s.1 - (c.1 - a.1) * s.0) / cross;
                vec![(a.0 + r.0 * t, a.1 + r.1 * t)]
            }
            (Curve::Segment(a, b), Curve::Round(c, radius, ..)) => line_circle(a, b, c, radius),
            (Curve::Round(c, radius, ..), Curve::Segment(a, b)) => line_circle(a, b, c, radius),
            (Curve::Round(c, r, ..), Curve::Round(d, s, ..)) => {
                let (dx, dy) = (d.0 - c.0, d.1 - c.1);
                let apart = dx.hypot(dy);
                if apart <= 0.0 || apart > r + s + SAME * r || apart < (r - s).abs() - SAME * r {
                    return Vec::new();
                }
                let along = (r * r - s * s + apart * apart) / (2.0 * apart);
                let off = (r * r - along * along).max(0.0).sqrt();
                let foot = (c.0 + dx * along / apart, c.1 + dy * along / apart);
                let (nx, ny) = (-dy / apart * off, dx / apart * off);
                vec![(foot.0 + nx, foot.1 + ny), (foot.0 - nx, foot.1 - ny)]
            }
        }
    }
}

fn line_circle(a: (f64, f64), b: (f64, f64), c: (f64, f64), r: f64) -> Vec<(f64, f64)> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return Vec::new();
    }
    let (ux, uy) = (dx / length, dy / length);
    let along = (c.0 - a.0) * ux + (c.1 - a.1) * uy;
    let foot = (a.0 + ux * along, a.1 + uy * along);
    let away = (foot.0 - c.0).hypot(foot.1 - c.1);
    if away > r + SAME * r {
        return Vec::new();
    }
    let half = (r * r - away * away).max(0.0).sqrt();
    if half <= SAME * r {
        return vec![foot];
    }
    vec![
        (foot.0 - ux * half, foot.1 - uy * half),
        (foot.0 + ux * half, foot.1 + uy * half),
    ]
}

impl Sketch {
    pub(crate) fn curve(&self, entity: usize) -> Option<Curve> {
        let at = |id: PointId| self.points.get(id).map(|p| (p.x, p.y));
        match *self.entities.get(entity)? {
            Entity::Line { a, b } => Some(Curve::Segment(at(a)?, at(b)?)),
            Entity::Arc { start, end, center } => {
                let (c, s, e) = (at(center)?, at(start)?, at(end)?);
                let from = (s.1 - c.1).atan2(s.0 - c.0);
                let mut sweep = ((e.1 - c.1).atan2(e.0 - c.0) - from).rem_euclid(TAU);
                if sweep <= SAME {
                    sweep = TAU;
                }
                Some(Curve::Round(c, (s.0 - c.0).hypot(s.1 - c.1), from, sweep))
            }
            Entity::Circle { center, rim } => {
                let (c, p) = (at(center)?, at(rim)?);
                let from = (p.1 - c.1).atan2(p.0 - c.0);
                Some(Curve::Round(c, (p.0 - c.0).hypot(p.1 - c.1), from, TAU))
            }
        }
    }

    /// The place on edge `entity` nearest to `(x, y)`.
    pub fn foot(&self, entity: usize, x: f64, y: f64) -> Option<(f64, f64)> {
        let curve = self.curve(entity)?;
        Some(curve.at(curve.nearest((x, y))))
    }

    /// The places where two edges cross or touch.
    pub fn crossings(&self) -> Vec<(f64, f64)> {
        let curves: Vec<Curve> = (0..self.entities.len())
            .filter_map(|i| self.curve(i))
            .collect();
        let mut found = Vec::new();
        for (i, a) in curves.iter().enumerate() {
            for b in curves.iter().skip(i + 1) {
                let slack = SAME * a.size().max(b.size());
                found.extend(
                    a.meetings(*b)
                        .into_iter()
                        .filter(|p| a.distance(*p) <= slack && b.distance(*p) <= slack),
                );
            }
        }
        found
    }

    /// Where along `entity` other edges cross it or end on it, as sorted `t` between its ends.
    fn cuts(&self, entity: usize) -> Vec<f64> {
        let Some(curve) = self.curve(entity) else {
            return Vec::new();
        };
        let closed = matches!(self.entities.get(entity), Some(Entity::Circle { .. }));
        let slack = SAME * curve.size().max(1.0);
        let mut at: Vec<f64> = (0..self.entities.len())
            .filter(|i| *i != entity)
            .filter_map(|i| self.curve(i))
            .flat_map(|other| {
                curve
                    .meetings(other)
                    .into_iter()
                    .filter(move |p| curve.distance(*p) <= slack && other.distance(*p) <= slack)
            })
            .map(|p| curve.nearest(p))
            .filter(|t| closed || (*t > 1.0e-6 && *t < 1.0 - 1.0e-6))
            .collect();
        at.sort_by(f64::total_cmp);
        at.dedup_by(|a, b| (*a - *b).abs() <= 1.0e-6);
        if closed && at.len() > 1 {
            // The start of a circle is also its end.
            if let (Some(first), Some(last)) = (at.first().copied(), at.last().copied())
                && first + 1.0 - last <= 1.0e-6
            {
                at.pop();
            }
        }
        at
    }

    /// The point already at `p`, or a new one.
    fn corner(&mut self, p: (f64, f64)) -> Result<PointId> {
        self.point_at(p.0, p.1, WELD)
    }

    /// The piece of the edge `like` from `a` to `b`, added to the sketch under the same name.
    fn piece(&mut self, like: usize, a: PointId, b: PointId) -> Result<()> {
        if a == b {
            return Ok(());
        }
        if self.entities.len() >= MAX_ENTITIES {
            return Err(invalid(format!(
                "a sketch has at most {MAX_ENTITIES} lines and arcs"
            )));
        }
        let name = self.names.get(&like).cloned();
        let new = match self.entities.get(like) {
            Some(Entity::Line { .. }) => self.line(a, b),
            Some(Entity::Arc { center, .. } | Entity::Circle { center, .. }) => {
                let center = *center;
                self.arc(a, b, center)
            }
            None => return Err(invalid(format!("edge {like} is not in the sketch"))),
        };
        if let Some(name) = name {
            self.name(new, &name);
        }
        self.inherit(like, new);
        Ok(())
    }

    /// Gives the piece `new` what held the edge `like` it was cut from: its radius, how it runs,
    /// and whether it is level or upright.
    fn inherit(&mut self, like: usize, new: usize) {
        let round = !matches!(self.entities.get(like), Some(Entity::Line { .. }));
        let ends = |s: &Self, i: usize| s.entities.get(i).and_then(Entity::ends);
        let (old, piece) = (ends(self, like), ends(self, new));
        let same = |a: PointId, b: PointId| old == Some((a, b)) || old == Some((b, a));
        let kept: Vec<Constraint> = self
            .constraints
            .iter()
            .filter_map(|c| match *c {
                Constraint::Horizontal { a, b } if same(a, b) => {
                    piece.map(|(a, b)| Constraint::Horizontal { a, b })
                }
                Constraint::Vertical { a, b } if same(a, b) => {
                    piece.map(|(a, b)| Constraint::Vertical { a, b })
                }
                // A shorter line is no longer as long as its equal; an arc keeps its radius.
                Constraint::Equal { .. } if !round => None,
                c => c
                    .map_edges(|e| (e != like).then_some(e))
                    .is_none()
                    .then(|| c.map_edges(|e| Some(if e == like { new } else { e })))
                    .flatten(),
            })
            .collect();
        self.constraints.extend(kept);
    }

    /// Splits every line or arc that passes through point `id` without ending there, so that the
    /// point becomes a corner of the drawing.
    pub fn split_at(&mut self, id: PointId) -> Result<()> {
        self.transaction(|s| {
            let p = s
                .points
                .get(id)
                .map(|p| (p.x, p.y))
                .ok_or_else(|| invalid(format!("point {id} is not in the sketch")))?;
            let through: Vec<usize> = (0..s.entities.len())
                .filter(|i| {
                    let Some(curve) = s.curve(*i) else {
                        return false;
                    };
                    s.entities
                        .get(*i)
                        .and_then(Entity::ends)
                        .is_some_and(|(a, b)| {
                            a != id && b != id && curve.distance(p) <= SAME * curve.size().max(1.0)
                        })
                })
                .collect();
            // From the last, so taking one out leaves the numbers of the rest.
            for i in through.into_iter().rev() {
                let Some((a, b)) = s.entities.get(i).and_then(Entity::ends) else {
                    continue;
                };
                s.piece(i, a, id)?;
                s.piece(i, id, b)?;
                s.remove_edge(i)?;
            }
            Ok(())
        })
    }

    /// Takes away the piece of `entity` at `(x, y)`, up to the edges that cross it on each side.
    /// An edge nothing crosses goes whole.
    pub fn trim(&mut self, entity: usize, x: f64, y: f64) -> Result<()> {
        self.transaction(|s| {
            let curve = s
                .curve(entity)
                .ok_or_else(|| invalid(format!("edge {entity} is not in the sketch")))?;
            let cuts = s.cuts(entity);
            let t = curve.nearest((x, y));
            match s.entities.get(entity).and_then(Entity::ends) {
                Some((a, b)) => {
                    let below = cuts.iter().copied().rfind(|c| *c <= t);
                    let above = cuts.iter().copied().find(|c| *c > t);
                    if let Some(c) = below {
                        let id = s.corner(curve.at(c))?;
                        s.piece(entity, a, id)?;
                    }
                    if let Some(c) = above {
                        let id = s.corner(curve.at(c))?;
                        s.piece(entity, id, b)?;
                    }
                }
                // A circle is only opened by two crossings; with fewer it goes whole.
                None if cuts.len() >= 2 => {
                    let k = cuts.partition_point(|c| *c <= t);
                    let low = cuts.get((k + cuts.len() - 1) % cuts.len()).copied();
                    let high = cuts.get(k % cuts.len()).copied();
                    if let (Some(low), Some(high)) = (low, high) {
                        let from = s.corner(curve.at(high))?;
                        let to = s.corner(curve.at(low))?;
                        s.piece(entity, from, to)?;
                    }
                }
                None => {}
            }
            s.remove_edge(entity)
        })
    }

    /// Carries the end of line `entity` that is nearer to `(x, y)` on to the next edge in its
    /// way.
    pub fn extend(&mut self, entity: usize, x: f64, y: f64) -> Result<()> {
        self.transaction(|s| {
            let Some(Entity::Line { a, b }) = s.entities.get(entity).copied() else {
                return Err(invalid("only a line can be extended"));
            };
            let curve = s
                .curve(entity)
                .ok_or_else(|| invalid(format!("edge {entity} is not in the sketch")))?;
            let Curve::Segment(start, end) = curve else {
                return Err(invalid("only a line can be extended"));
            };
            let from_end = curve.nearest((x, y)) >= 0.5;
            let (tail, head) = if from_end { (start, end) } else { (end, start) };
            let (dx, dy) = (head.0 - tail.0, head.1 - tail.1);
            let length2 = dx * dx + dy * dy;
            if length2 <= 0.0 {
                return Err(invalid("a line needs two different points"));
            }
            let hit = (0..s.entities.len())
                .filter(|i| *i != entity)
                .filter_map(|i| s.curve(i))
                .flat_map(|other| {
                    curve
                        .meetings(other)
                        .into_iter()
                        .filter(move |p| other.distance(*p) <= SAME * other.size().max(1.0))
                })
                .map(|p| (((p.0 - head.0) * dx + (p.1 - head.1) * dy) / length2, p))
                .filter(|(beyond, _)| *beyond > 1.0e-6)
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, p)| p)
                .ok_or_else(|| invalid("there is no edge ahead to extend to"))?;
            let id = s.corner(hit)?;
            if from_end {
                s.piece(entity, a, id)?;
            } else {
                s.piece(entity, id, b)?;
            }
            s.remove_edge(entity)?;
            // The corner it now ends on may be in the middle of the edge it reached.
            let id = s
                .point_near(hit.0, hit.1, 1.0e-6 * hit.0.abs().max(hit.1.abs()).max(1.0))
                .ok_or_else(|| invalid("the new end is not in the sketch"))?;
            s.split_at(id)
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn length(s: &Sketch) -> f64 {
        (0..s.entities.len())
            .filter_map(|i| s.curve(i))
            .map(Curve::size)
            .sum()
    }

    /// A 100 by 50 rectangle with a line across it that sticks out on both sides.
    fn crossed() -> Sketch {
        let mut s = Sketch::default();
        s.draw_rectangle((0.0, 0.0), (100.0, 50.0), 0.1).unwrap();
        s.draw_line((40.0, -10.0), (40.0, 60.0), 0.1).unwrap();
        s
    }

    #[test]
    fn crossings_are_where_edges_meet() {
        let at = crossed().crossings();
        for p in [(40.0, 0.0), (40.0, 50.0)] {
            assert!(
                at.iter().any(|q| (q.0 - p.0).hypot(q.1 - p.1) < 1e-9),
                "{p:?}"
            );
        }
    }

    #[test]
    fn trimming_the_stubs_leaves_the_piece_between_the_walls() {
        let mut s = crossed();
        s.trim(4, 40.0, -5.0).unwrap();
        let line = s.entities.len() - 1;
        s.trim(line, 40.0, 55.0).unwrap();
        assert_eq!(s.entities.len(), 5);
        assert!((length(&s) - 350.0).abs() < 1e-9);
    }

    #[test]
    fn a_line_splits_the_walls_it_ends_on_and_the_outline_stays_closed() {
        let mut s = Sketch::default();
        s.draw_rectangle((0.0, 0.0), (100.0, 50.0), 0.1).unwrap();
        let id = s.point_at(50.0, 0.0, 0.1).unwrap();
        s.split_at(id).unwrap();
        assert_eq!(s.entities.len(), 5);
        s.loops(5.0).unwrap();
    }

    #[test]
    fn a_circle_cut_by_a_line_loses_the_side_clicked() {
        let mut s = Sketch::default();
        s.draw_circle((0.0, 0.0), (10.0, 0.0), 0.1).unwrap();
        s.draw_line((0.0, -20.0), (0.0, 20.0), 0.1).unwrap();
        s.trim(0, -10.0, 0.0).unwrap();
        assert!(matches!(s.entities[1], Entity::Arc { .. }));
        assert!((length(&s) - (40.0 + 10.0 * std::f64::consts::PI)).abs() < 1e-9);
    }

    #[test]
    fn a_line_is_extended_to_the_wall_ahead_of_it() {
        let mut s = Sketch::default();
        s.draw_line((0.0, 0.0), (0.0, 100.0), 0.1).unwrap();
        s.draw_line((50.0, 40.0), (20.0, 40.0), 0.1).unwrap();
        s.extend(1, 20.0, 40.0).unwrap();
        assert!((length(&s) - 150.0).abs() < 1e-9);
        assert!(s.extend(0, 50.0, 40.0).is_err());
    }
}
