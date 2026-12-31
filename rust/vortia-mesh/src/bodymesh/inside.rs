// SPDX-License-Identifier: GPL-3.0-or-later
//! A mesh of the inside of a part: the water in an elbow, the air in a manifold. The surface is
//! closed and made of named pieces, and each piece is a patch: an inlet, an outlet, a symmetry
//! plane or a wall.
//!
//! The box round the part is cut into cubes that get smaller towards the walls, the cubes inside
//! are kept, and their stepped boundary is moved onto the surface. The surface is taken apart
//! first into smooth *sheets* (split where two named pieces meet and at sharp edges), and every
//! boundary face belongs to one of them. A point with faces of two sheets goes to the edge
//! between the two and a point with three to their corner, so the rim of an inlet stays a rim.
//! Layers of thin cells then grow on the walls and end on the inlets, outlets and symmetry
//! planes the walls end at.

use std::collections::{HashMap, HashSet};

use vortia_foamfile::{Dictionary, FaceList, RawPatch, RawPolyMesh};

use super::grid::{TriGrid, at, put};
use super::octree::{Lattice, Octree, Refinement};
use super::{LayerSpec, LayerStats, MAX_LEVEL, Region, SideKind, SnapStats, assemble, snap};
use crate::error::{MeshError, Result};
use crate::stl::{Stl, SurfacePart};

type P = [f64; 3];

/// The angle, in degrees, between two triangles past which the edge between them is sharp.
pub const SHARP_ANGLE: f64 = 35.0;

/// The most sheets a surface may fall into.
const MAX_SHEETS: usize = 4096;

/// What a named piece of the surface is.
#[derive(Clone, Debug, PartialEq)]
pub struct InsidePatch {
    /// The patch's name. Pieces with the same name make one patch.
    pub name: String,
    pub kind: SideKind,
    /// How many times a base cell is halved where this piece touches it.
    pub level: u8,
}

/// How to mesh the inside of a closed surface.
#[derive(Clone, Debug, PartialEq)]
pub struct InsideSpec {
    /// The size of a base cell, in the units of the surface. The cells are stretched a little
    /// along each axis so that a whole number fits the box round the part.
    pub cell: f64,
    /// One patch for each part of the surface, in the order of its parts.
    pub patches: Vec<InsidePatch>,
    /// Boxes refined to a level of their own.
    pub regions: Vec<Region>,
    /// Layers grown on the walls (none when `None`).
    pub layers: Option<LayerSpec>,
    pub max_cells: usize,
}

/// What came out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InsideStats {
    pub cells: usize,
    pub faces: usize,
    /// The cells left out because they lay in pockets apart from the main one.
    pub dropped: usize,
    pub snapping: SnapStats,
    pub layering: LayerStats,
    /// Each patch with its faces.
    pub patches: Vec<(String, usize)>,
}

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(MeshError::Invalid(message.into()))
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: P) -> P {
    let n = dot(a, a).sqrt();
    if n > 0.0 { a.map(|c| c / n) } else { [0.0; 3] }
}

fn corner(surface: &Stl, v: u32) -> P {
    surface
        .vertices
        .get(v as usize)
        .copied()
        .unwrap_or_default()
}

/// The sheet of each triangle: triangles joined through edges that are not sharp and do not
/// part two named pieces. Numbered in the order they first appear.
fn sheets(surface: &Stl, part_of: &[usize], sharp: f64) -> (Vec<usize>, usize) {
    let n = surface.triangles.len();
    let normal: Vec<P> = surface
        .triangles
        .iter()
        .map(|&[a, b, c]| {
            let p = corner(surface, a);
            unit(cross(
                sub(corner(surface, b), p),
                sub(corner(surface, c), p),
            ))
        })
        .collect();
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (t, &[a, b, c]) in surface.triangles.iter().enumerate() {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            edges
                .entry((from.min(to), from.max(to)))
                .or_default()
                .push(t);
        }
    }
    let least = sharp.to_radians().cos();
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); n];
    for pair in edges.values() {
        if let [s, t] = pair.as_slice()
            && part_of.get(*s) == part_of.get(*t)
            && let (Some(&u), Some(&v)) = (normal.get(*s), normal.get(*t))
            && dot(u, v) >= least
        {
            if let Some(l) = near.get_mut(*s) {
                l.push(*t);
            }
            if let Some(l) = near.get_mut(*t) {
                l.push(*s);
            }
        }
    }
    let mut sheet = vec![usize::MAX; n];
    let mut count = 0;
    for start in 0..n {
        if sheet.get(start).copied() != Some(usize::MAX) {
            continue;
        }
        let mut stack = vec![start];
        while let Some(t) = stack.pop() {
            let Some(s) = sheet.get_mut(t) else { continue };
            if *s != usize::MAX {
                continue;
            }
            *s = count;
            stack.extend(near.get(t).into_iter().flatten().copied());
        }
        count += 1;
    }
    (sheet, count)
}

/// The surface with a part for each smooth sheet (`face1`, `face2`…), split at edges sharper
/// than `sharp` degrees: what a file that names no pieces has to choose inlets from.
pub fn split_at_sharp_edges(surface: &Stl, sharp: f64) -> Result<Stl> {
    let (sheet, count) = sheets(surface, &vec![0; surface.triangles.len()], sharp);
    if count > MAX_SHEETS {
        return invalid(format!(
            "the surface falls into {count} smooth faces: give it named pieces instead"
        ));
    }
    let mut order: Vec<usize> = (0..surface.triangles.len()).collect();
    order.sort_by_key(|&t| sheet.get(t).copied().unwrap_or(0));
    let mut parts: Vec<SurfacePart> = Vec::new();
    for (k, &t) in order.iter().enumerate() {
        let s = sheet.get(t).copied().unwrap_or(0);
        if parts.len() == s {
            parts.push(SurfacePart {
                name: format!("face{}", s + 1),
                start: k,
                end: k,
            });
        }
        if let Some(p) = parts.last_mut() {
            p.end = k + 1;
        }
    }
    Ok(Stl {
        vertices: surface.vertices.clone(),
        triangles: order
            .iter()
            .filter_map(|&t| surface.triangles.get(t).copied())
            .collect(),
        parts,
    })
}

/// The edges between sheets, and the corners where three or more meet.
struct Creases {
    /// The segments between two sheets, by the pair (lower first).
    edges: HashMap<(usize, usize), Vec<(P, P)>>,
    corners: Vec<(P, Vec<usize>)>,
}

impl Creases {
    fn new(surface: &Stl, sheet: &[usize]) -> Self {
        let mut of_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
        let mut of_vertex: HashMap<u32, Vec<usize>> = HashMap::new();
        for (&[a, b, c], &s) in surface.triangles.iter().zip(sheet) {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                of_edge
                    .entry((from.min(to), from.max(to)))
                    .or_default()
                    .push(s);
                let list = of_vertex.entry(from).or_default();
                if !list.contains(&s) {
                    list.push(s);
                }
            }
        }
        let mut edges: HashMap<(usize, usize), Vec<(P, P)>> = HashMap::new();
        for (&(a, b), pair) in &of_edge {
            if let [s, t] = pair.as_slice()
                && s != t
            {
                edges
                    .entry((*s.min(t), *s.max(t)))
                    .or_default()
                    .push((corner(surface, a), corner(surface, b)));
            }
        }
        let mut corners: Vec<(u32, Vec<usize>)> =
            of_vertex.into_iter().filter(|(_, l)| l.len() > 2).collect();
        corners.sort_unstable_by_key(|(v, _)| *v);
        for list in edges.values_mut() {
            list.sort_by(|x, y| {
                let flat = |(a, b): &(P, P)| [a[0], a[1], a[2], b[0], b[1], b[2]];
                flat(x)
                    .partial_cmp(&flat(y))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        Self {
            edges,
            corners: corners
                .into_iter()
                .map(|(v, l)| (corner(surface, v), l))
                .collect(),
        }
    }

    /// The nearest point to `x`, within `reach`, that lies on all the sheets of `of` (two or
    /// more): a corner for three, or the edge between two.
    fn nearest(&self, x: P, of: &[usize], reach: f64) -> Option<P> {
        let mut best: Option<(f64, P)> = None;
        let mut take = |q: P| {
            let d = sub(q, x);
            let d2 = dot(d, d);
            if d2 <= reach * reach && best.is_none_or(|(b, _)| d2 < b) {
                best = Some((d2, q));
            }
        };
        if of.len() > 2 {
            for (q, sheets) in &self.corners {
                if of.iter().all(|s| sheets.contains(s)) {
                    take(*q);
                }
            }
        } else if let [s, t] = of {
            for &(a, b) in self
                .edges
                .get(&(*s.min(t), *s.max(t)))
                .into_iter()
                .flatten()
            {
                let ab = sub(b, a);
                let along =
                    (dot(sub(x, a), ab) / dot(ab, ab).max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
                take([
                    a[0] + along * ab[0],
                    a[1] + along * ab[1],
                    a[2] + along * ab[2],
                ]);
            }
        }
        best.map(|(_, q)| q)
    }
}

fn check_spec(surface: &Stl, spec: &InsideSpec) -> Result<Vec<usize>> {
    let summary = surface.summary();
    if !summary.closed() {
        return invalid(format!(
            "the surface is not watertight ({} open edges, {} edges shared by more than two \
             triangles): its openings need a face each, to be the inlets and outlets",
            summary.open_edges, summary.non_manifold_edges
        ));
    }
    if summary.degenerate > 0 {
        return invalid(format!("{} triangles have no area", summary.degenerate));
    }
    let Some(part_of) = surface.part_of_each().filter(|_| !surface.parts.is_empty()) else {
        return invalid("the surface has no named pieces to tell the inlets from the walls");
    };
    if spec.patches.len() != surface.parts.len() {
        return invalid(format!(
            "the surface has {} pieces and {} were described",
            surface.parts.len(),
            spec.patches.len()
        ));
    }
    if let Some(p) = spec.patches.iter().find(|p| p.level > MAX_LEVEL) {
        return invalid(format!(
            "'{}' can be refined {MAX_LEVEL} times at most",
            p.name
        ));
    }
    for (k, p) in spec.patches.iter().enumerate() {
        if p.name.is_empty() {
            return invalid("a piece of the surface has no patch name");
        }
        if spec
            .patches
            .iter()
            .take(k)
            .any(|q| q.name == p.name && q.kind != p.kind)
        {
            return invalid(format!("'{}' is asked to be two kinds of patch", p.name));
        }
    }
    if !(spec.cell.is_finite() && spec.cell > 0.0) {
        return invalid("the cells need a size above zero");
    }
    if spec.regions.iter().any(|r| {
        r.level > MAX_LEVEL
            || (0..3).any(|a| {
                let (l, h) = (at(&r.low, a), at(&r.high, a));
                !l.is_finite() || !h.is_finite() || l > h
            })
    }) {
        return invalid("a refinement region has a bad box or a level over the maximum");
    }
    Ok(part_of)
}

/// Meshes the inside of `surface`, a closed surface made of named pieces.
pub fn mesh_inside(surface: &Stl, spec: &InsideSpec) -> Result<(RawPolyMesh, InsideStats)> {
    let part_of = check_spec(surface, spec)?;
    let (sheet, n_sheets) = sheets(surface, &part_of, SHARP_ANGLE);
    if n_sheets > MAX_SHEETS {
        return invalid(format!(
            "the surface falls into {n_sheets} smooth faces: it is too rough to follow its edges"
        ));
    }
    let grid = TriGrid::new(surface);
    let summary = surface.summary();
    let mut base = [1u32; 3];
    let mut size = [0.0; 3];
    for a in 0..3 {
        let extent = at(&summary.high, a) - at(&summary.low, a);
        let n = (extent / spec.cell).round().max(1.0);
        if n > 4096.0 {
            return invalid("the cells are over 4096 times smaller than the part");
        }
        put(&mut base, a, n as u32);
        put(&mut size, a, extent / n);
    }
    let total: u64 = base.iter().map(|&n| u64::from(n)).product();
    if total > spec.max_cells.saturating_mul(8) as u64 {
        return invalid("the box round the part alone has far more cells than the limit");
    }

    // The part is refined piece by piece, each to its own level.
    let mut levels: Vec<u8> = spec.patches.iter().map(|p| p.level).collect();
    levels.sort_unstable();
    levels.dedup();
    let surfaces: Vec<(TriGrid, u8)> = levels
        .iter()
        .filter(|&&l| l > 0)
        .map(|&level| {
            let triangles = surface
                .triangles
                .iter()
                .zip(&part_of)
                .filter(|(_, p)| spec.patches.get(**p).is_some_and(|q| q.level == level))
                .map(|(&t, _)| t)
                .collect();
            let piece = Stl {
                vertices: surface.vertices.clone(),
                triangles,
                parts: Vec::new(),
            };
            (TriGrid::new(&piece), level)
        })
        .collect();
    let max_level = levels
        .last()
        .copied()
        .unwrap_or(0)
        .max(spec.regions.iter().map(|r| r.level).max().unwrap_or(0));
    let tree = Octree::build(
        Lattice {
            low: summary.low,
            base_size: size,
            base,
            max_level,
        },
        &Refinement {
            surfaces: &surfaces,
            regions: &spec.regions,
            // The cubes of the box outside the part do not count: they are dropped.
            max_cells: spec.max_cells.saturating_mul(8),
        },
    )?;
    let (made, dropped) = assemble::assemble_inside(&tree, &grid, "boundary")?;
    let mut mesh = made.mesh;
    if made.stats.cells > spec.max_cells {
        return invalid(format!(
            "the mesh would have {} cells, over the limit of {}: use larger cells",
            made.stats.cells, spec.max_cells
        ));
    }
    let mut stats = InsideStats {
        cells: made.stats.cells,
        dropped,
        ..InsideStats::default()
    };

    let largest = size.iter().copied().fold(0.0, f64::max);
    let reach = 2.5 * largest;
    let boundary: Vec<usize> = (mesh.neighbour.len()..mesh.faces.len()).collect();
    let mut scratch = Vec::new();

    // The sheet each boundary face follows: the nearest, or one about as near that faces the same
    // way (beside a rim the inlet can be nearer than the wall a face is on).
    let mut of_face: Vec<usize> = boundary
        .iter()
        .map(|&f| {
            let ring = mesh.faces.face(f);
            let (c, n, size) = middle(&mesh, ring);
            let first = grid.nearest_triangle(c, reach, &mut scratch);
            let away = |hit: &Option<(usize, P)>| {
                hit.map_or(f64::INFINITY, |(_, q)| {
                    let d = sub(q, c);
                    dot(d, d).sqrt()
                })
            };
            let within = (away(&first) + 0.5 * size).min(reach);
            grid.nearest_where(c, within, &mut scratch, |_, t| dot(t, n).abs() > 0.3)
                .or(first)
                .and_then(|(t, _)| sheet.get(t).copied())
                .unwrap_or(0)
        })
        .collect();
    drop_islands(&mesh, &boundary, &mut of_face, |f, s| {
        // Only onto a sheet that passes close by and faces about the same way.
        let (c, n, size) = middle(&mesh, mesh.faces.face(f));
        grid.nearest_where(c, size, &mut scratch, |t, m| {
            sheet.get(t) == Some(&s) && dot(m, n).abs() > 0.5
        })
        .is_some()
    });

    // The sheets each boundary point is on.
    let mut on: HashMap<usize, Vec<usize>> = HashMap::new();
    for (&f, &s) in boundary.iter().zip(&of_face) {
        for &p in mesh.faces.face(f) {
            let list = on.entry(p).or_default();
            if !list.contains(&s) {
                list.push(s);
            }
        }
    }
    // Each is spaced out between its neighbours on the boundary that are on the same sheets, so
    // a point of a rim moves along the rim.
    let mut spacing: snap::Spacing = HashMap::new();
    for &f in &boundary {
        let ring = mesh.faces.face(f);
        for (k, &a) in ring.iter().enumerate() {
            let b = ring.get(k + 1).or(ring.first()).copied().unwrap_or(a);
            for (p, q) in [(a, b), (b, a)] {
                if let (Some(of), Some(other)) = (on.get(&p), on.get(&q))
                    && of.iter().all(|s| other.contains(s))
                {
                    let list = spacing.entry(p).or_default();
                    if !list.contains(&q) {
                        list.push(q);
                    }
                }
            }
        }
    }
    let creases = Creases::new(surface, &sheet);
    stats.snapping = snap::snap_to(&mut mesh, reach, &boundary, &spacing, |p, x| {
        let of = on.get(&p).map(Vec::as_slice).unwrap_or_default();
        if of.len() > 1
            && let Some(q) = creases.nearest(x, of, reach)
        {
            return Some(q);
        }
        grid.nearest_where(x, reach, &mut scratch, |t, _| {
            sheet.get(t).is_some_and(|s| of.contains(s))
        })
        .map(|(_, q)| q)
        .or_else(|| grid.nearest(x, reach, &mut scratch))
    });

    // Each face goes to the patch of the piece its sheet is part of.
    let mut names: Vec<&InsidePatch> = Vec::new();
    for p in &spec.patches {
        if !names.iter().any(|q| q.name == p.name) {
            names.push(p);
        }
    }
    let mut patch_of_sheet = vec![0usize; n_sheets];
    for (&s, &p) in sheet.iter().zip(&part_of) {
        let to = spec
            .patches
            .get(p)
            .and_then(|p| names.iter().position(|q| q.name == p.name))
            .unwrap_or(0);
        if let Some(x) = patch_of_sheet.get_mut(s) {
            *x = to;
        }
    }
    let patch_of_face: Vec<usize> = of_face
        .iter()
        .map(|&s| patch_of_sheet.get(s).copied().unwrap_or(0))
        .collect();
    set_patches(&mut mesh, &patch_of_face, &names);
    let missing: HashSet<&str> = names
        .iter()
        .zip(&mesh.patches)
        .filter(|(_, p)| p.n_faces == 0)
        .map(|(q, _)| q.name.as_str())
        .collect();
    if let Some(name) = missing.iter().min() {
        return invalid(format!(
            "'{name}' got no cell faces: it is smaller than the cells there, refine it"
        ));
    }

    if let Some(layers) = &spec.layers {
        let walls: Vec<&str> = names
            .iter()
            .filter(|p| p.kind == SideKind::Wall)
            .map(|p| p.name.as_str())
            .collect();
        if !walls.is_empty() {
            stats.layering = super::layers::add_open_layers(&mut mesh, &walls, layers)?;
            stats.cells += stats.layering.cells;
        }
    }
    stats.faces = mesh.faces.len();
    stats.patches = mesh
        .patches
        .iter()
        .map(|p| (p.name.clone(), p.n_faces))
        .collect();
    Ok((mesh, stats))
}

/// Gives a face that is among faces of another sheet to that sheet: more than half its sides
/// are against it. The steps of a slanted face make such strays, which would tear the edge
/// between the two. `fits` says whether a face may go to a sheet.
fn drop_islands(
    mesh: &RawPolyMesh,
    boundary: &[usize],
    of_face: &mut [usize],
    mut fits: impl FnMut(usize, usize) -> bool,
) {
    let mut sides: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (k, &f) in boundary.iter().enumerate() {
        let ring = mesh.faces.face(f);
        for (i, &a) in ring.iter().enumerate() {
            let b = ring.get(i + 1).or(ring.first()).copied().unwrap_or(a);
            sides.entry((a.min(b), a.max(b))).or_default().push(k);
        }
    }
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); boundary.len()];
    for pair in sides.values() {
        if let [k, l] = pair.as_slice() {
            for (from, to) in [(*k, *l), (*l, *k)] {
                if let Some(list) = near.get_mut(from) {
                    list.push(to);
                }
            }
        }
    }
    for _ in 0..4 {
        let old = of_face.to_vec();
        let mut changed = false;
        for (k, list) in near.iter().enumerate() {
            let mut count: Vec<(usize, usize)> = Vec::new();
            for s in list.iter().filter_map(|&l| old.get(l)) {
                match count.iter_mut().find(|(t, _)| t == s) {
                    Some((_, n)) => *n += 1,
                    None => count.push((*s, 1)),
                }
            }
            if let Some(&(s, n)) = count.iter().max_by_key(|(s, n)| (*n, usize::MAX - s))
                && 2 * n > list.len()
                && let Some(mine) = of_face.get_mut(k)
                && *mine != s
                && boundary.get(k).is_some_and(|&f| fits(f, s))
            {
                *mine = s;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// The middle of a ring, the unit normal by its winding and its size (the root of its area).
fn middle(mesh: &RawPolyMesh, ring: &[usize]) -> (P, P, f64) {
    let at = |p: usize| {
        mesh.points
            .get(p)
            .map(|v| [v.x, v.y, v.z])
            .unwrap_or_default()
    };
    let mut c = [0.0; 3];
    for &p in ring {
        let x = at(p);
        c = [c[0] + x[0], c[1] + x[1], c[2] + x[2]];
    }
    let c = c.map(|x| x / ring.len().max(1) as f64);
    let mut n = [0.0; 3];
    for (k, &a) in ring.iter().enumerate() {
        let b = ring.get(k + 1).or(ring.first()).copied().unwrap_or(a);
        let s = cross(sub(at(a), c), sub(at(b), c));
        n = [n[0] + s[0], n[1] + s[1], n[2] + s[2]];
    }
    (c, unit(n), (0.5 * dot(n, n).sqrt()).sqrt())
}

/// Puts the boundary faces in the order of their patches, whose list replaces the old one.
fn set_patches(mesh: &mut RawPolyMesh, of: &[usize], patches: &[&InsidePatch]) {
    let first = mesh.neighbour.len();
    let mut order: Vec<usize> = (0..of.len()).collect();
    order.sort_by_key(|&k| of.get(k).copied().unwrap_or(0));
    let mut faces = FaceList {
        offsets: vec![0],
        points: Vec::with_capacity(mesh.faces.points.len()),
    };
    let mut owner = Vec::with_capacity(mesh.owner.len());
    for f in (0..first).chain(order.iter().map(|k| first + k)) {
        faces.points.extend_from_slice(mesh.faces.face(f));
        faces.offsets.push(faces.points.len());
        owner.push(mesh.owner.get(f).copied().unwrap_or(0));
    }
    mesh.faces = faces;
    mesh.owner = owner;
    let mut start = first;
    mesh.patches = patches
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let n = of.iter().filter(|&&q| q == k).count();
            let patch = RawPatch {
                name: p.name.clone(),
                kind: p.kind.foam_name().to_owned(),
                start_face: start,
                n_faces: n,
                groups: Vec::new(),
                dict: Dictionary::new(),
            };
            start += n;
            patch
        })
        .collect();
}

#[cfg(test)]
mod tests;
