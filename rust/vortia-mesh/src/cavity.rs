// SPDX-License-Identifier: GPL-3.0-or-later
//! The space a fluid fills inside a solid part, from the surface of the solid alone: the volume
//! CAD programs call the extracted, or internal, one.
//!
//! A flat face of the solid with a hole in it is where a passage may come out. The rim of the hole
//! is an edge the solid turns away from on both sides; cutting the surface along all of those rims
//! takes the walls of the passages apart from the outside. The rims the outside reaches are the
//! mouths, and each is closed with a flat lid; a rim it does not reach is a step inside a passage,
//! and is sewn back. What is left between two mouths or more is a passage. A hole with one mouth
//! goes nowhere, and is not one.
//!
//! A mouth that is not flat, such as a hole drilled through the side of a round pipe, cannot be
//! closed with a lid: such passages are counted and left out.

use std::collections::{HashMap, HashSet};

use crate::error::{MeshError, Result};
use crate::lid::{self, Plane};
use crate::stl::{Stl, SurfacePart};
use crate::vectors::{cross, dot, norm, scale, sub};

/// How far from its plane a flat face may stray, as a share of the size of the part.
const FLAT: f64 = 1.0e-5;
/// The cosine of the most a triangle of a flat face may lean. The distance above is what decides;
/// this only keeps slivers seen on edge out.
const LEAN: f64 = 0.99;

/// A space the fluid can go through.
#[derive(Debug, Clone)]
pub struct Passage {
    /// Its closed surface, facing out. The lids are the parts `opening-1`, the widest, and so on,
    /// and then come the walls, cut into the faces `wall-1`, the widest, and so on.
    pub surface: Stl,
    pub openings: usize,
    /// In the cube of the unit the surface is in.
    pub volume: f64,
}

/// What was found inside a solid.
#[derive(Debug, Clone, Default)]
pub struct Cavities {
    /// The passages, the most voluminous first.
    pub passages: Vec<Passage>,
    /// Holes in flat faces that come out through a face that is not flat.
    pub not_flat: usize,
}

type Edge = (u32, u32);

fn edge(a: u32, b: u32) -> Edge {
    (a.min(b), a.max(b))
}

fn sides(&[a, b, c]: &[u32; 3]) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

/// The surface of the solid with what is asked of it again and again.
struct Solid {
    surface: Stl,
    /// The two triangles on each edge.
    of_edge: HashMap<Edge, [usize; 2]>,
    /// The way out of the solid at each triangle; zero for one with no area.
    normals: Vec<[f64; 3]>,
    tolerance: f64,
}

/// A flat face: where it is and the loops of edges round it, with the solid on their left.
struct Face {
    plane: Plane,
    /// The loops round it from outside, and those round its holes.
    outlines: Vec<Vec<u32>>,
    holes: Vec<Vec<u32>>,
}

/// A hole in a flat face, with the pieces of the same plane that stand inside it: the end of a rod
/// in the mouth of a pipe, the land between a groove and a bore.
struct Hole {
    plane: Plane,
    rim: Vec<u32>,
    islands: Vec<Vec<u32>>,
}

impl Solid {
    fn new(solid: &Stl) -> Result<Self> {
        let summary = solid.summary();
        if !summary.closed() {
            return Err(MeshError::Invalid(
                "the surface of the part has to be closed to find the space inside it: repair it \
                 first"
                    .into(),
            ));
        }
        let surface = solid.facing_out();
        let mut of_edge: HashMap<Edge, [usize; 2]> = HashMap::new();
        for (t, triangle) in surface.triangles.iter().enumerate() {
            for (a, b) in sides(triangle) {
                of_edge
                    .entry(edge(a, b))
                    .and_modify(|pair| pair[1] = t)
                    .or_insert([t, t]);
            }
        }
        let mut this = Self {
            surface,
            of_edge,
            normals: Vec::new(),
            tolerance: FLAT * norm(sub(summary.high, summary.low)),
        };
        this.normals = (0..this.surface.triangles.len())
            .map(|t| {
                let [a, b, c] = this.corners(t);
                let n = cross(sub(b, a), sub(c, a));
                let size = norm(n);
                if size > 0.0 {
                    scale(n, 1.0 / size)
                } else {
                    [0.0; 3]
                }
            })
            .collect();
        Ok(this)
    }

    fn point(&self, v: u32) -> [f64; 3] {
        let found = self.surface.vertices.get(v as usize);
        found.copied().unwrap_or_default()
    }

    fn triangle(&self, t: usize) -> [u32; 3] {
        self.surface.triangles.get(t).copied().unwrap_or_default()
    }

    fn corners(&self, t: usize) -> [[f64; 3]; 3] {
        self.triangle(t).map(|v| self.point(v))
    }

    fn normal(&self, t: usize) -> [f64; 3] {
        self.normals.get(t).copied().unwrap_or_default()
    }

    /// The triangle on the other side of an edge of `t`.
    fn across(&self, t: usize, a: u32, b: u32) -> usize {
        match self.of_edge.get(&edge(a, b)) {
            Some(&[one, other]) if one == t => other,
            Some(&[one, _]) => one,
            None => t,
        }
    }

    /// The triangle that runs the edge from `a` to `b`, and the one that runs it back.
    fn both_sides(&self, a: u32, b: u32) -> Option<(usize, usize)> {
        let &[s, t] = self.of_edge.get(&edge(a, b))?;
        if sides(&self.triangle(s)).contains(&(a, b)) {
            Some((s, t))
        } else {
            Some((t, s))
        }
    }

    /// The flat faces, each grown from its widest triangle.
    fn flat_faces(&self) -> Vec<Face> {
        let area = |t: usize| {
            let [a, b, c] = self.corners(t);
            norm(cross(sub(b, a), sub(c, a)))
        };
        let mut order: Vec<(f64, usize)> = (0..self.normals.len()).map(|t| (area(t), t)).collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut face_of = vec![usize::MAX; order.len()];
        let mut faces = Vec::new();
        for (_, seed) in order {
            if face_of.get(seed).is_none_or(|&f| f != usize::MAX) {
                continue;
            }
            let index = faces.len();
            let normal = self.normal(seed);
            let [start, ..] = self.corners(seed);
            let plane = Plane::new(start, normal);
            if let Some(f) = face_of.get_mut(seed) {
                *f = index;
            }
            let mut members = vec![seed];
            let mut next = 0;
            while let Some(&t) = members.get(next) {
                next += 1;
                for (a, b) in sides(&self.triangle(t)) {
                    let other = self.across(t, a, b);
                    let n = self.normal(other);
                    // A triangle with no area leans nowhere.
                    let level = norm(n) == 0.0 || dot(n, normal) > LEAN;
                    if level
                        && face_of.get(other) == Some(&usize::MAX)
                        && self
                            .corners(other)
                            .iter()
                            .all(|&p| plane.height(p).abs() <= self.tolerance)
                    {
                        if let Some(f) = face_of.get_mut(other) {
                            *f = index;
                        }
                        members.push(other);
                    }
                }
            }
            let mut around: HashMap<u32, Vec<u32>> = HashMap::new();
            for &t in &members {
                for (a, b) in sides(&self.triangle(t)) {
                    if face_of.get(self.across(t, a, b)) != Some(&index) {
                        around.entry(a).or_default().push(b);
                    }
                }
            }
            let (outlines, holes) = loops(around).into_iter().partition(|round| {
                let flat: Vec<[f64; 2]> =
                    round.iter().map(|&v| plane.flat(self.point(v))).collect();
                lid::area(&flat) > 0.0
            });
            faces.push(Face {
                plane,
                outlines,
                holes,
            });
        }
        faces
    }

    /// Whether the solid turns away from the plane all along a loop: an edge that sticks out,
    /// as at the mouth of a hole, and not one in a corner, as round a boss.
    fn turns_down(&self, plane: &Plane, round: &[u32]) -> bool {
        lid::steps(round).all(|(a, b)| {
            self.both_sides(a, b).is_some_and(|(_, other)| {
                let far = self
                    .triangle(other)
                    .into_iter()
                    .find(|v| ![a, b].contains(v));
                far.is_some_and(|v| plane.height(self.point(v)) < 0.0)
            })
        })
    }

    fn holes(&self) -> Vec<Hole> {
        let faces = self.flat_faces();
        let mut holes = Vec::new();
        for face in &faces {
            for rim in &face.holes {
                if !self.turns_down(&face.plane, rim) {
                    continue;
                }
                let flat: Vec<[f64; 2]> = rim
                    .iter()
                    .map(|&v| face.plane.flat(self.point(v)))
                    .collect();
                let mut islands = Vec::new();
                for other in &faces {
                    if dot(other.plane.normal, face.plane.normal) < LEAN {
                        continue;
                    }
                    for outline in &other.outlines {
                        let inside = outline.iter().all(|&v| {
                            let p = self.point(v);
                            face.plane.height(p).abs() <= self.tolerance
                                && !rim.contains(&v)
                                && lid::contains(&flat, face.plane.flat(p))
                        });
                        if inside && self.turns_down(&other.plane, outline) {
                            islands.push(outline.clone());
                        }
                    }
                }
                holes.push(Hole {
                    plane: face.plane,
                    rim: rim.clone(),
                    islands,
                });
            }
        }
        holes
    }

    /// The pieces the surface falls into when it is cut along `cuts`: the piece of each triangle,
    /// and how many there are.
    fn pieces(&self, cuts: &HashSet<Edge>) -> (Vec<usize>, usize) {
        let mut piece_of = vec![usize::MAX; self.normals.len()];
        let mut count = 0;
        for start in 0..piece_of.len() {
            if piece_of.get(start) != Some(&usize::MAX) {
                continue;
            }
            let mut stack = vec![start];
            while let Some(t) = stack.pop() {
                match piece_of.get_mut(t) {
                    Some(p) if *p == usize::MAX => *p = count,
                    _ => continue,
                }
                for (a, b) in sides(&self.triangle(t)) {
                    if !cuts.contains(&edge(a, b)) {
                        stack.push(self.across(t, a, b));
                    }
                }
            }
            count += 1;
        }
        (piece_of, count)
    }

    /// A triangle of the outside: of those that reach farthest along x, the one that faces it most.
    fn outermost(&self) -> usize {
        let reach = |t: usize| {
            let [[a, ..], [b, ..], [c, ..]] = self.corners(t);
            a.max(b).max(c)
        };
        let all = || 0..self.normals.len();
        let farthest = all().map(reach).fold(f64::NEG_INFINITY, f64::max);
        let faces = |t: &usize| self.normal(*t)[0];
        all()
            .filter(|&t| reach(t) >= farthest - self.tolerance)
            .max_by(|a, b| faces(a).total_cmp(&faces(b)))
            .unwrap_or(0)
    }
}

/// Follows edges from vertex to vertex into closed loops.
fn loops(mut around: HashMap<u32, Vec<u32>>) -> Vec<Vec<u32>> {
    let mut starts: Vec<u32> = around.keys().copied().collect();
    starts.sort_unstable();
    let mut out = Vec::new();
    for start in starts {
        while let Some(mut at) = around.get_mut(&start).and_then(Vec::pop) {
            let mut round = vec![start];
            while at != start {
                round.push(at);
                match around.get_mut(&at).and_then(Vec::pop) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            if at == start && round.len() > 2 {
                out.push(round);
            }
        }
    }
    out
}

/// Sets of pieces that go together.
struct Together(Vec<usize>);

impl Together {
    fn of(&self, mut piece: usize) -> usize {
        while let Some(&up) = self.0.get(piece)
            && up != piece
        {
            piece = up;
        }
        piece
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        if let Some(up) = self.0.get_mut(a.max(b)) {
            *up = a.min(b);
        }
    }
}

/// The spaces inside `solid` that a fluid can go through, their walls cut into faces where they
/// turn by more than `degrees`.
pub fn cavities(solid: &Stl, degrees: f64) -> Result<Cavities> {
    let solid = Solid::new(solid)?;
    let holes = solid.holes();
    let rims = |hole: &Hole| -> Vec<Vec<u32>> {
        std::iter::once(&hole.rim)
            .chain(&hole.islands)
            .cloned()
            .collect()
    };
    let cuts: HashSet<Edge> = holes
        .iter()
        .flat_map(&rims)
        .flat_map(|round| {
            lid::steps(&round)
                .map(|(a, b)| edge(a, b))
                .collect::<Vec<_>>()
        })
        .collect();
    let (piece_of, count) = solid.pieces(&cuts);
    // The pieces on the flat side of a loop and on the side that goes in.
    let beside = |round: &[u32]| {
        let (a, b) = lid::steps(round).next()?;
        let (level, down) = solid.both_sides(a, b)?;
        Some((*piece_of.get(level)?, *piece_of.get(down)?))
    };
    let sides_of: Vec<Vec<(usize, usize)>> = holes
        .iter()
        .map(|h| rims(h).iter().filter_map(|round| beside(round)).collect())
        .collect();

    // The outside, and whatever is level with it inside a mouth of it.
    let mut outside = vec![false; count];
    if let Some(o) = piece_of
        .get(solid.outermost())
        .and_then(|&p| outside.get_mut(p))
    {
        *o = true;
    }
    let mut mouth = vec![false; holes.len()];
    loop {
        let mut grew = false;
        for (is_mouth, sides) in mouth.iter_mut().zip(&sides_of) {
            let reached = sides
                .first()
                .is_some_and(|&(level, _)| outside.get(level) == Some(&true));
            if *is_mouth || !reached {
                continue;
            }
            *is_mouth = true;
            grew = true;
            for &(level, _) in sides {
                if let Some(o) = outside.get_mut(level) {
                    *o = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    let mut together = Together((0..count).collect());
    let outer: Vec<usize> = (0..count)
        .filter(|&p| outside.get(p) == Some(&true))
        .collect();
    for pair in outer.windows(2) {
        if let [a, b] = pair {
            together.join(*a, *b);
        }
    }
    for (&is_mouth, sides) in mouth.iter().zip(&sides_of) {
        let Some(&(_, first)) = sides.first() else {
            continue;
        };
        for &(level, down) in sides {
            together.join(first, down);
            if !is_mouth {
                together.join(first, level);
            }
        }
    }

    let the_outside = outer.first().map(|&p| together.of(p));
    let mut mouths_of: HashMap<usize, Vec<&Hole>> = HashMap::new();
    let mut found = Cavities::default();
    for ((hole, &is_mouth), sides) in holes.iter().zip(&mouth).zip(&sides_of) {
        let Some(&(_, down)) = sides.first() else {
            continue;
        };
        if !is_mouth {
            continue;
        }
        let space = together.of(down);
        if Some(space) == the_outside {
            found.not_flat += 1;
        } else {
            mouths_of.entry(space).or_default().push(hole);
        }
    }

    let (shell_of, shells) = solid.pieces(&HashSet::new());
    let mut spaces: Vec<_> = mouths_of.into_iter().filter(|(_, m)| m.len() > 1).collect();
    spaces.sort_by_key(|&(space, _)| space);
    for (space, mouths) in spaces {
        let mut walls: Vec<usize> = Vec::new();
        let mut held = vec![false; shells];
        for (t, (&piece, &shell)) in piece_of.iter().zip(&shell_of).enumerate() {
            if together.of(piece) == space {
                walls.push(t);
            }
            // A body the lids do not touch is dealt with below.
            if (together.of(piece) == space || Some(together.of(piece)) == the_outside)
                && let Some(h) = held.get_mut(shell)
            {
                *h = true;
            }
        }
        let mut lids = Vec::new();
        for hole in mouths {
            let mut lid = lid::close(&hole.plane, &rims(hole), |v| solid.point(v))?;
            lid.sort_unstable();
            lids.push((area_of(&solid, &lid), lid));
        }
        lids.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut closed: Vec<[u32; 3]> = walls.iter().map(|&t| turned(solid.triangle(t))).collect();
        closed.extend(lids.iter().flat_map(|(_, lid)| lid));
        // What stands loose in the passage, such as a ball in its seat, is in the way as well.
        for shell in 0..shells {
            if held.get(shell) == Some(&true) {
                continue;
            }
            let own: Vec<usize> = shell_of
                .iter()
                .enumerate()
                .filter(|&(_, &s)| s == shell)
                .map(|(t, _)| t)
                .collect();
            let first = own.first().map(|&t| solid.corners(t)[0]);
            if first.is_some_and(|p| solid.surface.winding(&closed, p) > 0.5) {
                walls.extend(&own);
                closed.extend(own.iter().map(|&t| turned(solid.triangle(t))));
            }
        }
        let volume = closed
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|v| solid.point(v));
                dot(a, cross(b, c)) / 6.0
            })
            .sum();
        found.passages.push(Passage {
            openings: lids.len(),
            volume,
            surface: assemble(&solid, &lids, &walls, degrees),
        });
    }
    found.passages.sort_by(|a, b| b.volume.total_cmp(&a.volume));
    Ok(found)
}

fn turned([a, b, c]: [u32; 3]) -> [u32; 3] {
    [a, c, b]
}

fn area_of(solid: &Solid, triangles: &[[u32; 3]]) -> f64 {
    let each = triangles.iter().map(|t| {
        let [a, b, c] = t.map(|v| solid.point(v));
        0.5 * norm(cross(sub(b, a), sub(c, a)))
    });
    each.sum()
}

/// The surface of a passage: its lids, then its walls cut into faces, with only the vertices they
/// use.
fn assemble(solid: &Solid, lids: &[(f64, Vec<[u32; 3]>)], walls: &[usize], degrees: f64) -> Stl {
    let walls = Stl {
        vertices: solid.surface.vertices.clone(),
        triangles: walls.iter().map(|&t| solid.triangle(t)).collect(),
        parts: Vec::new(),
    }
    .split_at_edges(degrees);
    let mut out = Stl::default();
    let mut kept: HashMap<u32, u32> = HashMap::new();
    let mut add = |name: String, triangles: &[[u32; 3]]| {
        let start = out.triangles.len();
        for t in triangles {
            let moved = t.map(|v| {
                *kept.entry(v).or_insert_with(|| {
                    out.vertices.push(solid.point(v));
                    (out.vertices.len() - 1) as u32
                })
            });
            out.triangles.push(moved);
        }
        out.parts.push(SurfacePart {
            name,
            start,
            end: out.triangles.len(),
        });
    };
    for (n, (_, lid)) in lids.iter().enumerate() {
        add(format!("opening-{}", n + 1), lid);
    }
    for (n, part) in walls.parts.iter().enumerate() {
        let own = walls.triangles.get(part.start..part.end).unwrap_or(&[]);
        add(format!("wall-{}", n + 1), own);
    }
    out.facing_out()
}

#[cfg(test)]
mod tests;
