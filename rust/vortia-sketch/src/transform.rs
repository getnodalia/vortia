//! Moving, turning, sizing and mirroring what is drawn, patterns of it, and the parallel of a
//! chain of edges.

use crate::error::{Result, SketchError};
use crate::model::{Constraint, Entity, MAX_ENTITIES, PointId, Sketch};
use crate::trim::{Curve, WELD};

fn invalid(message: impl Into<String>) -> SketchError {
    SketchError::Invalid(message.into())
}

/// A change that keeps shapes: moving, turning, sizing alike both ways, or mirroring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    m: [[f64; 2]; 2],
    t: (f64, f64),
}

impl Transform {
    pub fn translate(dx: f64, dy: f64) -> Self {
        Self {
            m: [[1.0, 0.0], [0.0, 1.0]],
            t: (dx, dy),
        }
    }

    fn about(centre: (f64, f64), m: [[f64; 2]; 2]) -> Self {
        let t = (
            centre.0 - m[0][0] * centre.0 - m[0][1] * centre.1,
            centre.1 - m[1][0] * centre.0 - m[1][1] * centre.1,
        );
        Self { m, t }
    }

    /// A turn of `angle` radians, counter-clockwise, about `centre`.
    pub fn rotate(centre: (f64, f64), angle: f64) -> Self {
        let (s, c) = angle.sin_cos();
        Self::about(centre, [[c, -s], [s, c]])
    }

    pub fn scale(centre: (f64, f64), factor: f64) -> Self {
        Self::about(centre, [[factor, 0.0], [0.0, factor]])
    }

    /// The mirror image in the line through `a` and `b`.
    pub fn mirror(a: (f64, f64), b: (f64, f64)) -> Option<Self> {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l2 = dx * dx + dy * dy;
        if l2 <= 0.0 || !l2.is_finite() {
            return None;
        }
        let (c, s) = ((dx * dx - dy * dy) / l2, 2.0 * dx * dy / l2);
        Some(Self::about(a, [[c, s], [s, -c]]))
    }

    pub fn apply(&self, p: (f64, f64)) -> (f64, f64) {
        (
            self.m[0][0] * p.0 + self.m[0][1] * p.1 + self.t.0,
            self.m[1][0] * p.0 + self.m[1][1] * p.1 + self.t.1,
        )
    }

    /// Whether it turns shapes over, which reverses the way arcs run.
    fn flips(&self) -> bool {
        self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0] < 0.0
    }

    /// How many times longer it makes a length.
    fn factor(&self) -> f64 {
        (self.m[0][0] * self.m[1][1] - self.m[0][1] * self.m[1][0])
            .abs()
            .sqrt()
    }

    fn only_moves(&self) -> bool {
        self.m == [[1.0, 0.0], [0.0, 1.0]]
    }
}

/// An edge of a chain and whether the chain runs along it from its start to its end.
type Step = (usize, bool);

impl Sketch {
    fn place(&self, id: PointId) -> Result<(f64, f64)> {
        self.points
            .get(id)
            .map(|p| (p.x, p.y))
            .ok_or_else(|| invalid(format!("point {id} is not in the sketch")))
    }

    /// The edges joined end to end with `entity`, itself among them.
    pub fn chain(&self, entity: usize) -> Vec<usize> {
        let mut found = vec![entity];
        let mut next = 0;
        while let Some(&i) = found.get(next) {
            next += 1;
            let Some((a, b)) = self.entities.get(i).and_then(Entity::ends) else {
                continue;
            };
            for (j, e) in self.entities.iter().enumerate() {
                if !found.contains(&j)
                    && e.ends()
                        .is_some_and(|(c, d)| c == a || c == b || d == a || d == b)
                {
                    found.push(j);
                }
            }
        }
        found
    }

    /// Cuts `entity` in two at the place on it nearest to `(x, y)`.
    pub fn break_at(&mut self, entity: usize, x: f64, y: f64) -> Result<()> {
        self.transaction(|s| {
            let curve = s
                .curve(entity)
                .ok_or_else(|| invalid(format!("edge {entity} is not in the sketch")))?;
            let p = curve.at(curve.nearest((x, y)));
            let before = s.entities.len();
            // Where edges cross there may be a point already; a second one on top of it would
            // leave the drawing with edges of no length.
            let id = s.point_at(p.0, p.1, WELD)?;
            if s.entities
                .get(entity)
                .and_then(Entity::ends)
                .is_some_and(|(a, b)| a == id || b == id)
            {
                return Err(invalid("this edge cannot be cut there"));
            }
            s.split_at(id)?;
            if s.entities.len() == before {
                return Err(invalid("this edge cannot be cut there"));
            }
            Ok(())
        })
    }

    /// Transforms `entities`, or a copy of them. The edges that were made or moved.
    pub fn transform(
        &mut self,
        entities: &[usize],
        by: Transform,
        copy: bool,
    ) -> Result<Vec<usize>> {
        self.transaction(|s| {
            if entities.is_empty() {
                return Err(invalid("select the edges first"));
            }
            let chosen: Vec<Entity> = entities
                .iter()
                .map(|i| {
                    s.entities
                        .get(*i)
                        .copied()
                        .ok_or_else(|| invalid(format!("edge {i} is not in the sketch")))
                })
                .collect::<Result<_>>()?;
            let mut points: Vec<PointId> = chosen.iter().flat_map(Entity::points).collect();
            points.sort_unstable();
            points.dedup();
            if copy {
                s.paste(entities, &chosen, &points, by)
            } else {
                s.shift(entities, &points, by)
            }
        })
    }

    fn shift(
        &mut self,
        entities: &[usize],
        points: &[PointId],
        by: Transform,
    ) -> Result<Vec<usize>> {
        for &id in points {
            let p = by.apply(self.place(id)?);
            if let Some(point) = self.points.get_mut(id) {
                (point.x, point.y) = p;
            }
        }
        // A dimension or relation reaching outside what moved would pull it back. Inside it, a
        // move keeps them all; a turn, a mirror or a new size keeps those that do not depend on
        // which way the piece faces, their lengths scaled with it.
        let factor = by.factor();
        self.constraints.retain_mut(|c| {
            let seen = std::cell::RefCell::new(Vec::new());
            let _ = c.map_points(|p| {
                seen.borrow_mut().push(p);
                Some(p)
            });
            let used = seen.into_inner();
            let touched = used.iter().any(|p| points.contains(p))
                || c.map_edges(|e| (!entities.contains(&e)).then_some(e))
                    .is_none();
            let inside = used.iter().all(|p| points.contains(p))
                && c.map_edges(|e| entities.contains(&e).then_some(e))
                    .is_some();
            if !touched || (inside && by.only_moves()) {
                return true;
            }
            if !inside {
                return false;
            }
            match c {
                Constraint::Distance { value, .. } | Constraint::Radius { value, .. } => {
                    *value *= factor;
                    true
                }
                Constraint::Coincident { .. }
                | Constraint::Parallel { .. }
                | Constraint::Perpendicular { .. }
                | Constraint::Equal { .. }
                | Constraint::Tangent { .. } => true,
                _ => false,
            }
        });
        if by.flips() {
            for &i in entities {
                if let Some(Entity::Arc { start, end, .. }) = self.entities.get_mut(i) {
                    std::mem::swap(start, end);
                }
            }
        }
        self.solve()?;
        Ok(entities.to_vec())
    }

    fn paste(
        &mut self,
        entities: &[usize],
        chosen: &[Entity],
        points: &[PointId],
        by: Transform,
    ) -> Result<Vec<usize>> {
        let mut made = Vec::with_capacity(points.len());
        for &id in points {
            let p = by.apply(self.place(id)?);
            // Where the copy meets the drawing, as halves do on a mirror line, they join.
            made.push((id, self.point_at(p.0, p.1, WELD)?));
        }
        let new = |old: PointId| {
            made.iter()
                .find(|(o, _)| *o == old)
                .map_or(old, |(_, n)| *n)
        };
        let mut added = Vec::with_capacity(chosen.len());
        for (&i, e) in entities.iter().zip(chosen) {
            if self.entities.len() >= MAX_ENTITIES {
                return Err(invalid(format!(
                    "a sketch has at most {MAX_ENTITIES} lines and arcs"
                )));
            }
            let copy = match *e {
                Entity::Line { a, b } => Entity::Line {
                    a: new(a),
                    b: new(b),
                },
                Entity::Arc { start, end, center } if by.flips() => Entity::Arc {
                    start: new(end),
                    end: new(start),
                    center: new(center),
                },
                Entity::Arc { start, end, center } => Entity::Arc {
                    start: new(start),
                    end: new(end),
                    center: new(center),
                },
                Entity::Circle { center, rim } => Entity::Circle {
                    center: new(center),
                    rim: new(rim),
                },
            };
            // An edge lying on the mirror line is its own image.
            if self.entities.iter().any(|x| same(*x, copy)) {
                continue;
            }
            let name = self.names.get(&i).cloned();
            self.entities.push(copy);
            let index = self.entities.len() - 1;
            if let Some(name) = name {
                self.name(index, &name);
            }
            added.push(index);
        }
        self.prune();
        Ok(added)
    }

    /// Draws the parallel of the chain `entity` belongs to, `distance` away, on the side of
    /// `toward`.
    pub fn offset(
        &mut self,
        entity: usize,
        distance: f64,
        toward: (f64, f64),
    ) -> Result<Vec<usize>> {
        self.transaction(|s| {
            if !(distance.is_finite() && distance > 0.0) {
                return Err(invalid("an offset needs a distance greater than zero"));
            }
            let path = s.path(entity)?;
            // Which side of the chain's own direction the click is on.
            let forward = path
                .iter()
                .find(|(i, _)| *i == entity)
                .is_none_or(|(_, f)| *f);
            let curve = s
                .curve(entity)
                .ok_or_else(|| invalid(format!("edge {entity} is not in the sketch")))?;
            let t = curve.nearest(toward);
            let (on, ahead) = (curve.at(t), curve.at((t + 1.0e-4).min(1.0)));
            let behind = curve.at((t - 1.0e-4).max(0.0));
            let (mut dx, mut dy) = (ahead.0 - behind.0, ahead.1 - behind.1);
            if !forward {
                (dx, dy) = (-dx, -dy);
            }
            let left = dx * (toward.1 - on.1) - dy * (toward.0 - on.0) >= 0.0;
            let d = if left { distance } else { -distance };

            let moved: Vec<(Curve, bool)> = path
                .iter()
                .map(|&(i, forward)| {
                    let c = s
                        .curve(i)
                        .ok_or_else(|| invalid(format!("edge {i} is not in the sketch")))?;
                    Ok((parallel(c, forward, d)?, forward))
                })
                .collect::<Result<_>>()?;
            let head = |(c, f): (Curve, bool)| c.at(if f { 0.0 } else { 1.0 });
            let tail = |(c, f): (Curve, bool)| c.at(if f { 1.0 } else { 0.0 });

            if let [(Curve::Round(c, r, ..), _)] = moved.as_slice()
                && matches!(s.entities.get(entity), Some(Entity::Circle { .. }))
            {
                let center = s.point_at(c.0, c.1, 1.0e-7)?;
                let rim = s.point(c.0 + r, c.1);
                let name = s.names.get(&entity).cloned();
                s.entities.push(Entity::Circle { center, rim });
                let index = s.entities.len() - 1;
                if let Some(name) = name {
                    s.name(index, &name);
                }
                return Ok(vec![index]);
            }

            let closed = match (path.first(), path.last()) {
                (Some(&(a, af)), Some(&(b, bf))) => {
                    let first = s.entities.get(a).and_then(Entity::ends);
                    let last = s.entities.get(b).and_then(Entity::ends);
                    matches!((first, last), (Some(x), Some(y))
                        if (if af { x.0 } else { x.1 }) == (if bf { y.1 } else { y.0 }))
                }
                _ => false,
            };
            // The corner between each edge and the next, where their parallels meet.
            let mut corners = Vec::with_capacity(moved.len() + 1);
            let n = moved.len();
            for k in 0..n {
                let Some(&here) = moved.get(k) else { continue };
                if k == 0 && !closed {
                    corners.push(head(here));
                    continue;
                }
                let Some(&before) = moved.get((k + n - 1) % n) else {
                    continue;
                };
                corners.push(joint(before.0, here.0, tail(before), head(here))?);
            }
            if let Some(&last) = moved.last()
                && !closed
            {
                corners.push(tail(last));
            }
            let ids: Vec<PointId> = corners
                .iter()
                .map(|p| s.point_at(p.0, p.1, WELD))
                .collect::<Result<_>>()?;
            let mut added = Vec::with_capacity(n);
            for (k, (&(i, forward), &(curve, _))) in path.iter().zip(&moved).enumerate() {
                let (Some(&from), Some(&to)) = (ids.get(k), ids.get((k + 1) % ids.len())) else {
                    continue;
                };
                let (a, b) = if forward { (from, to) } else { (to, from) };
                if s.entities.len() >= MAX_ENTITIES {
                    return Err(invalid(format!(
                        "a sketch has at most {MAX_ENTITIES} lines and arcs"
                    )));
                }
                let name = s.names.get(&i).cloned();
                match curve {
                    Curve::Segment(..) => {
                        s.line(a, b);
                    }
                    Curve::Round(c, ..) => {
                        let center = s.point_at(c.0, c.1, 1.0e-7)?;
                        s.arc(a, b, center);
                    }
                }
                let index = s.entities.len() - 1;
                if let Some(name) = name {
                    s.name(index, &name);
                }
                added.push(index);
            }
            Ok(added)
        })
    }

    /// The chain of `entity` in the order it is walked. A chain that branches is refused.
    fn path(&self, entity: usize) -> Result<Vec<Step>> {
        let ends = |i: usize| self.entities.get(i).and_then(Entity::ends);
        let chain = self.chain(entity);
        if ends(entity).is_none() {
            return Ok(vec![(entity, true)]);
        }
        let at = |p: PointId| -> Vec<usize> {
            chain
                .iter()
                .copied()
                .filter(|i| ends(*i).is_some_and(|(a, b)| a == p || b == p))
                .collect()
        };
        for &i in &chain {
            if let Some((a, b)) = ends(i)
                && (at(a).len() > 2 || at(b).len() > 2)
            {
                return Err(invalid("the chain branches: offset needs a single path"));
            }
        }
        // Start at a loose end when there is one.
        let start = chain
            .iter()
            .copied()
            .find_map(|i| {
                let (a, b) = ends(i)?;
                if at(a).len() == 1 {
                    Some((i, true))
                } else if at(b).len() == 1 {
                    Some((i, false))
                } else {
                    None
                }
            })
            .unwrap_or((entity, true));
        let mut path = vec![start];
        while path.len() < chain.len() {
            let Some(&(i, forward)) = path.last() else {
                break;
            };
            let Some((a, b)) = ends(i) else { break };
            let tip = if forward { b } else { a };
            let Some(next) = at(tip)
                .into_iter()
                .find(|j| !path.iter().any(|(k, _)| k == j))
            else {
                break;
            };
            path.push((next, ends(next).is_some_and(|(a, _)| a == tip)));
        }
        Ok(path)
    }
}

fn same(a: Entity, b: Entity) -> bool {
    match (a, b) {
        (Entity::Line { a, b }, Entity::Line { a: c, b: d }) => {
            (a, b) == (c, d) || (a, b) == (d, c)
        }
        _ => a == b,
    }
}

/// The curve `d` to the left of the way it is walked (to the right when `d` is negative).
fn parallel(curve: Curve, forward: bool, d: f64) -> Result<Curve> {
    let d = if forward { d } else { -d };
    match curve {
        Curve::Segment(a, b) => {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length = dx.hypot(dy);
            if length <= 0.0 {
                return Err(invalid("a line needs two different points"));
            }
            let (nx, ny) = (-dy / length * d, dx / length * d);
            Ok(Curve::Segment((a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny)))
        }
        // Arcs run counter-clockwise, so their left is towards the centre.
        Curve::Round(c, r, from, sweep) => {
            if r - d <= 0.0 {
                return Err(invalid("the offset is larger than an arc's radius"));
            }
            Ok(Curve::Round(c, r - d, from, sweep))
        }
    }
}

/// Where the parallels of two edges meet, nearest to where their ends fell.
fn joint(a: Curve, b: Curve, end: (f64, f64), start: (f64, f64)) -> Result<(f64, f64)> {
    let middle = ((end.0 + start.0) / 2.0, (end.1 + start.1) / 2.0);
    if (end.0 - start.0).hypot(end.1 - start.1) <= 1.0e-6 * a.size().max(1.0) {
        return Ok(middle);
    }
    let away = |p: (f64, f64)| (p.0 - middle.0).hypot(p.1 - middle.1);
    a.meetings(b)
        .into_iter()
        .min_by(|p, q| away(*p).total_cmp(&away(*q)))
        .ok_or_else(|| invalid("two parallels of the chain do not meet"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn square() -> Sketch {
        let mut s = Sketch::default();
        s.draw_rectangle((0.0, 0.0), (10.0, 10.0), 0.1).unwrap();
        s
    }

    fn bounds(s: &Sketch, edges: &[usize]) -> (f64, f64, f64, f64) {
        let mut b = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for &i in edges {
            for id in s.entities[i].points() {
                let p = s.points[id];
                b = (b.0.min(p.x), b.1.max(p.x), b.2.min(p.y), b.3.max(p.y));
            }
        }
        b
    }

    #[test]
    fn a_copy_moves_and_the_original_stays() {
        let mut s = square();
        let new = s
            .transform(&[0, 1, 2, 3], Transform::translate(20.0, 0.0), true)
            .unwrap();
        assert_eq!(new.len(), 4);
        assert_eq!(bounds(&s, &new), (20.0, 30.0, 0.0, 10.0));
        assert_eq!(bounds(&s, &[0, 1, 2, 3]), (0.0, 10.0, 0.0, 10.0));
    }

    #[test]
    fn mirroring_in_a_side_shares_that_side() {
        let mut s = square();
        let axis = Transform::mirror((10.0, 0.0), (10.0, 10.0)).unwrap();
        let new = s.transform(&[0, 1, 2, 3], axis, true).unwrap();
        assert_eq!(new.len(), 3);
        assert_eq!(s.points.len(), 6);
    }

    #[test]
    fn a_turn_drops_the_horizontals_and_keeps_the_shape() {
        let mut s = square();
        let turn = Transform::rotate((5.0, 5.0), std::f64::consts::FRAC_PI_4);
        s.transform(&[0, 1, 2, 3], turn, false).unwrap();
        let b = bounds(&s, &[0, 1, 2, 3]);
        assert!((b.1 - b.0 - 200f64.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn an_offset_goes_to_the_side_clicked() {
        for (toward, expected) in [
            ((5.0, -3.0), (-2.0, 12.0, -2.0, 12.0)),
            ((5.0, 1.0), (2.0, 8.0, 2.0, 8.0)),
        ] {
            let mut s = square();
            let new = s.offset(0, 2.0, toward).unwrap();
            assert_eq!(new.len(), 4);
            let b = bounds(&s, &new);
            assert!((b.0 - expected.0).abs() < 1e-9 && (b.1 - expected.1).abs() < 1e-9);
            assert!((b.2 - expected.2).abs() < 1e-9 && (b.3 - expected.3).abs() < 1e-9);
            s.loops(5.0).ok();
        }
    }

    #[test]
    fn a_circle_offsets_to_a_circle() {
        let mut s = Sketch::default();
        s.draw_circle((0.0, 0.0), (10.0, 0.0), 0.1).unwrap();
        s.offset(0, 4.0, (0.0, 2.0)).unwrap();
        assert_eq!(s.entities.len(), 2);
        let Entity::Circle { rim, .. } = s.entities[1] else {
            panic!("not a circle");
        };
        assert!((s.points[rim].x - 6.0).abs() < 1e-9);
    }
}
