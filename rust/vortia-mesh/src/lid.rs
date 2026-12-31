// SPDX-License-Identifier: GPL-3.0-or-later
//! Flat lids: triangles over a loop of vertices in a plane, with holes in it where others stand,
//! that use those vertices and no more, so that they close the surface the loops are the rims of.

use crate::error::{MeshError, Result};
use crate::vectors::{cross, dot, norm, scale, sub};

/// The most vertices round a lid: the time it takes grows with their square.
const MOST: usize = 20_000;

/// A plane with a way up and two directions in it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Plane {
    from: [f64; 3],
    pub(crate) normal: [f64; 3],
    along: [f64; 3],
    aside: [f64; 3],
}

impl Plane {
    /// The plane through `from` square to the unit vector `normal`.
    pub(crate) fn new(from: [f64; 3], normal: [f64; 3]) -> Self {
        // The axis the normal is farthest from is safely not along it.
        let [x, y, z] = normal.map(f64::abs);
        let axis = if x <= y && x <= z {
            [1.0, 0.0, 0.0]
        } else if y <= z {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let along = cross(axis, normal);
        let along = scale(along, 1.0 / norm(along).max(f64::MIN_POSITIVE));
        Self {
            from,
            normal,
            along,
            aside: cross(normal, along),
        }
    }

    pub(crate) fn height(&self, p: [f64; 3]) -> f64 {
        dot(sub(p, self.from), self.normal)
    }

    /// Where a point is in the plane, seen from above.
    pub(crate) fn flat(&self, p: [f64; 3]) -> [f64; 2] {
        let d = sub(p, self.from);
        [dot(d, self.along), dot(d, self.aside)]
    }
}

/// The edges of a loop, each from a vertex to the next.
pub(crate) fn steps(round: &[u32]) -> impl Iterator<Item = (u32, u32)> + '_ {
    round
        .iter()
        .copied()
        .zip(round.iter().copied().cycle().skip(1))
}

type Flat = [f64; 2];

/// Twice the area of a triangle, positive when it goes round to the left.
fn turn([ax, ay]: Flat, [bx, by]: Flat, [cx, cy]: Flat) -> f64 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

fn around(points: &[Flat]) -> impl Iterator<Item = (Flat, Flat)> + '_ {
    let next = points.iter().copied().cycle().skip(1);
    points.iter().copied().zip(next)
}

/// The area of a polygon, positive when it goes round to the left.
pub(crate) fn area(polygon: &[Flat]) -> f64 {
    let from = polygon.first().copied().unwrap_or_default();
    0.5 * around(polygon).map(|(a, b)| turn(from, a, b)).sum::<f64>()
}

/// Whether a point is inside a polygon, whichever way it goes round.
pub(crate) fn contains(polygon: &[Flat], [x, y]: Flat) -> bool {
    let crossed = around(polygon).filter(|&([ax, ay], [bx, by])| {
        (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay)
    });
    crossed.count() % 2 == 1
}

/// A vertex of the outline being cut into triangles.
type Corner = (u32, Flat);

/// Whether two segments touch other than at a vertex they share.
fn cross_over((a, pa): Corner, (b, pb): Corner, (c, pc): Corner, (d, pd): Corner) -> bool {
    if a == c || a == d || b == c || b == d {
        return false;
    }
    let apart = |s: f64, t: f64| (s > 0.0 && t > 0.0) || (s < 0.0 && t < 0.0);
    !apart(turn(pa, pb, pc), turn(pa, pb, pd)) && !apart(turn(pc, pd, pa), turn(pc, pd, pb))
}

fn pairs(round: &[Corner]) -> impl Iterator<Item = (Corner, Corner)> + '_ {
    let next = round.iter().copied().cycle().skip(1);
    round.iter().copied().zip(next)
}

/// Joins the holes to the outline with a pair of edges each, so that one loop goes round it all.
fn joined(mut outline: Vec<Corner>, mut holes: Vec<Vec<Corner>>) -> Option<Vec<Corner>> {
    while !holes.is_empty() {
        // The shortest way from the outline to any hole that nothing stands in.
        let mut ways: Vec<(f64, usize, usize, usize)> = Vec::new();
        for (h, hole) in holes.iter().enumerate() {
            for (j, &(_, [qx, qy])) in hole.iter().enumerate() {
                let near = outline
                    .iter()
                    .enumerate()
                    .map(|(i, &(_, [px, py]))| ((px - qx).hypot(py - qy), i))
                    .min_by(|a, b| a.0.total_cmp(&b.0))?;
                ways.push((near.0, h, near.1, j));
            }
        }
        ways.sort_by(|a, b| a.0.total_cmp(&b.0));
        let clear = |&&(_, h, i, j): &&(f64, usize, usize, usize)| {
            let ends = outline
                .get(i)
                .zip(holes.get(h).and_then(|hole| hole.get(j)));
            ends.is_some_and(|(&from, &to)| {
                std::iter::once(&outline)
                    .chain(&holes)
                    .all(|round| pairs(round).all(|(a, b)| !cross_over(from, to, a, b)))
            })
        };
        let &(_, h, i, j) = ways.iter().find(clear)?;
        let hole = holes.swap_remove(h);
        let bridge = outline.get(i).copied()?;
        let there_and_back = hole
            .iter()
            .cycle()
            .skip(j)
            .take(hole.len() + 1)
            .copied()
            .chain([bridge]);
        outline.splice(i + 1..i + 1, there_and_back.collect::<Vec<_>>());
    }
    Some(outline)
}

/// Cuts a polygon into triangles by its ears.
fn ears(mut round: Vec<Corner>) -> Option<Vec<[u32; 3]>> {
    let size = round
        .iter()
        .flat_map(|(_, p)| p.iter().map(|x| x.abs()))
        .fold(0.0, f64::max);
    let nothing = 1.0e-14 * size * size;
    let mut out = Vec::with_capacity(round.len());
    let mut at = 0;
    while round.len() > 3 {
        let n = round.len();
        let corner = |k: usize| round.get(k % n).copied();
        let is_ear = |k: usize, least: f64| {
            let (Some(a), Some(b), Some(c)) = (corner(k + n - 1), corner(k), corner(k + 1)) else {
                return false;
            };
            turn(a.1, b.1, c.1) > least
                && round.iter().all(|&(v, p)| {
                    v == a.0
                        || v == b.0
                        || v == c.0
                        || turn(a.1, b.1, p) < 0.0
                        || turn(b.1, c.1, p) < 0.0
                        || turn(c.1, a.1, p) < 0.0
                })
        };
        // Taking turns round the loop keeps the triangles from all meeting at one vertex. Three
        // vertices in a line are an ear only when there is no other left.
        let ear = (at..at + n)
            .find(|&k| is_ear(k, nothing))
            .or_else(|| (at..at + n).find(|&k| is_ear(k, -nothing)))?
            % n;
        let (a, b, c) = (corner(ear + n - 1)?, corner(ear)?, corner(ear + 1)?);
        out.push([a.0, b.0, c.0]);
        round.remove(ear);
        at = (ear + 1) % (n - 1);
    }
    let [a, b, c] = round.as_slice() else {
        return None;
    };
    out.push([a.0, b.0, c.0]);
    Some(out)
}

/// The triangles over a hole of a flat face, facing up. The first of `rims` goes round the hole
/// and the others round what stands in it, all with the face on their left.
pub(crate) fn close(
    plane: &Plane,
    rims: &[Vec<u32>],
    point: impl Fn(u32) -> [f64; 3],
) -> Result<Vec<[u32; 3]>> {
    let count: usize = rims.iter().map(Vec::len).sum();
    if count > MOST {
        return Err(MeshError::Invalid(format!(
            "an opening of the part has {count} points round it, over the {MOST} that can be closed"
        )));
    }
    // The lid is on the other side of each rim.
    let mut turned = rims.iter().map(|rim| {
        let back = rim.iter().rev();
        back.map(|&v| (v, plane.flat(point(v)))).collect::<Vec<_>>()
    });
    turned
        .next()
        .and_then(|outline| joined(outline, turned.collect()))
        .and_then(ears)
        .ok_or_else(|| {
            MeshError::Invalid("an opening of the part crosses itself and cannot be closed".into())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vectors::add;

    fn ring(n: usize, radius: f64, first: u32) -> (Vec<u32>, Vec<[f64; 3]>) {
        let points = (0..n).map(|i| {
            let (s, c) = (std::f64::consts::TAU * i as f64 / n as f64).sin_cos();
            [radius * c, radius * s, 0.0]
        });
        ((first..first + n as u32).collect(), points.collect())
    }

    #[test]
    fn a_lid_covers_its_hole_and_leaves_out_what_stands_in_it() {
        let up = Plane::new([0.0; 3], [0.0, 0.0, 1.0]);
        let (mut outer, mut points) = ring(40, 2.0, 0);
        outer.reverse();
        let mut rims = vec![outer];
        for (x, r) in [(-0.9, 0.5), (0.9, 0.7)] {
            let (rim, at) = ring(24, r, points.len() as u32);
            points.extend(at.iter().map(|&p| add(p, [x, 0.1, 0.0])));
            rims.push(rim);
        }
        let point = |v: u32| points[v as usize];
        let lid = close(&up, &rims, point).unwrap();
        // One triangle fewer than two for each vertex, and two more for each hole.
        assert_eq!(lid.len(), 88 - 2 + 2 * 2);
        let polygon = |n: f64, r: f64| 0.5 * n * r * r * (std::f64::consts::TAU / n).sin();
        let due = polygon(40.0, 2.0) - polygon(24.0, 0.5) - polygon(24.0, 0.7);
        let found: f64 = lid
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|v| up.flat(point(v)));
                let twice = turn(a, b, c);
                assert!(twice > 0.0);
                0.5 * twice
            })
            .sum();
        assert!((found - due).abs() < 1e-12, "{found} against {due}");
    }

    #[test]
    fn a_rim_that_crosses_itself_is_refused() {
        let up = Plane::new([0.0; 3], [0.0, 0.0, 1.0]);
        let points = [[0.0; 3], [2.0, 2.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let crossed = [vec![0, 1, 2, 3], vec![0, 1, 2, 3]];
        assert!(close(&up, &crossed, |v| points[v as usize]).is_err());
    }
}
