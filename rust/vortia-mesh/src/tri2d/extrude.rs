//! From triangles to prisms: each triangle of the region becomes a cell one layer thick, either
//! of a given thickness (a planar case, the two ends `empty`) or a thin wedge of a body of
//! revolution about the `x` axis (the two ends `wedge`, the axis collapsed).

use std::collections::{HashMap, VecDeque};

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, FaceList, RawPatch, RawPolyMesh};

use super::delaunay::{Dt, NONE, P};
use crate::error::{MeshError, Result};

#[derive(Clone, Debug, PartialEq)]
pub enum Extrusion {
    /// A layer of this thickness in `z`, in the region's units.
    Planar { thickness: f64 },
    /// A wedge of this opening in degrees (0.01 to 5) about the `x` axis; `y` is the radius.
    Wedge { degrees: f64 },
}

impl Extrusion {
    pub fn validate(&self) -> Result<()> {
        match *self {
            Extrusion::Planar { thickness } if thickness.is_finite() && thickness > 0.0 => Ok(()),
            Extrusion::Planar { thickness } => Err(MeshError::Invalid(format!(
                "the thickness must be above zero, not {thickness}"
            ))),
            Extrusion::Wedge { degrees }
                if degrees.is_finite() && (0.01..=5.0).contains(&degrees) =>
            {
                Ok(())
            }
            Extrusion::Wedge { degrees } => Err(MeshError::Invalid(format!(
                "the wedge angle must be above 0.01° and at most 5°, not {degrees}"
            ))),
        }
    }
}

/// A cell of a [`Flat`] mesh: a triangle, or a quadrilateral in the layers on a wall.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cell {
    /// The corners, counter-clockwise; the first `k` are used.
    pub v: [usize; 4],
    /// `n[i]` is the cell across the edge from `v[i]` to the next corner, or `NONE`.
    pub n: [usize; 4],
    pub k: usize,
}

impl Cell {
    const NONE: Cell = Cell {
        v: [NONE; 4],
        n: [NONE; 4],
        k: 0,
    };

    pub fn vertex(&self, i: usize) -> usize {
        if self.k == 0 {
            return NONE;
        }
        self.v.get(i % self.k).copied().unwrap_or(NONE)
    }

    pub fn neighbour(&self, i: usize) -> usize {
        if self.k == 0 {
            return NONE;
        }
        self.n.get(i % self.k).copied().unwrap_or(NONE)
    }

    /// The edge from corner `i` to the next, in counter-clockwise order.
    pub fn edge(&self, i: usize) -> (usize, usize) {
        (self.vertex(i), self.vertex(i + 1))
    }
}

/// The cells of a region and nothing else: the points, the cells inside it and which edges are
/// boundary, so a mesh that did not come from one triangulation can be extruded too.
pub(super) struct Flat {
    pub pts: Vec<P>,
    pub tris: Vec<Cell>,
    /// A boundary edge (the smaller corner first) and the patch it belongs to.
    pub segs: HashMap<(usize, usize), usize>,
}

impl Flat {
    /// The triangles inside `dt`.
    pub fn from_dt(dt: &Dt) -> Self {
        let mut at = vec![NONE; dt.tris.len()];
        let mut tris = Vec::new();
        for t in 0..dt.tris.len() {
            let tri = dt.tri(t);
            if tri.alive && tri.inside {
                if let Some(slot) = at.get_mut(t) {
                    *slot = tris.len();
                }
                // `tri.n[i]` is across the edge opposite corner `i`: the edge from corner `j`
                // to the next is opposite corner `j + 2`.
                tris.push(Cell {
                    v: [tri.vertex(0), tri.vertex(1), tri.vertex(2), NONE],
                    n: [tri.neighbour(2), tri.neighbour(0), tri.neighbour(1), NONE],
                    k: 3,
                });
            }
        }
        for tri in &mut tris {
            for n in &mut tri.n {
                *n = if *n == NONE {
                    NONE
                } else {
                    at.get(*n).copied().unwrap_or(NONE)
                };
            }
        }
        Self {
            pts: dt.pts.clone(),
            tris,
            segs: dt.segs.clone(),
        }
    }

    /// Cells given by their corners (three or four, counter-clockwise); neighbours are found by
    /// the edges they share.
    pub fn from_parts(
        pts: Vec<P>,
        corners: &[Vec<usize>],
        segs: HashMap<(usize, usize), usize>,
    ) -> Self {
        let mut across: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
        let mut tris: Vec<Cell> = corners
            .iter()
            .map(|c| {
                let mut v = [NONE; 4];
                for (slot, &x) in v.iter_mut().zip(c) {
                    *slot = x;
                }
                Cell {
                    v,
                    n: [NONE; 4],
                    k: c.len().min(4),
                }
            })
            .collect();
        for t in 0..tris.len() {
            let Some(tri) = tris.get(t).copied() else {
                continue;
            };
            for i in 0..tri.k {
                let (a, b) = tri.edge(i);
                let k = if a < b { (a, b) } else { (b, a) };
                if let Some((u, j)) = across.remove(&k) {
                    if let Some(x) = tris.get_mut(t).and_then(|x| x.n.get_mut(i)) {
                        *x = u;
                    }
                    if let Some(x) = tris.get_mut(u).and_then(|x| x.n.get_mut(j)) {
                        *x = t;
                    }
                } else {
                    across.insert(k, (t, i));
                }
            }
        }
        Self { pts, tris, segs }
    }
}

fn tri_of(flat: &Flat, t: usize) -> Cell {
    flat.tris.get(t).copied().unwrap_or(Cell::NONE)
}

/// A polygon with the repeats next to each other taken out; `None` if nothing like a face is left.
fn face(mut ids: Vec<usize>) -> Option<Vec<usize>> {
    ids.dedup();
    while ids.len() > 1 && ids.first() == ids.last() {
        ids.pop();
    }
    (ids.len() >= 3).then_some(ids)
}

pub(super) fn prisms(
    dt: &Dt,
    patch_names: &[String],
    patch_kinds: &[String],
    extrusion: &Extrusion,
    to_world: impl Fn(P) -> P,
    tol: f64,
    max_cells: usize,
) -> Result<RawPolyMesh> {
    prisms_flat(
        &Flat::from_dt(dt),
        patch_names,
        patch_kinds,
        extrusion,
        to_world,
        tol,
        max_cells,
    )
}

pub(super) fn prisms_flat(
    dt: &Flat,
    patch_names: &[String],
    patch_kinds: &[String],
    extrusion: &Extrusion,
    to_world: impl Fn(P) -> P,
    tol: f64,
    max_cells: usize,
) -> Result<RawPolyMesh> {
    let inside: Vec<usize> = (0..dt.tris.len()).collect();
    if inside.is_empty() {
        return Err(MeshError::Invalid(
            "the boundary does not enclose any area".into(),
        ));
    }
    if inside.len() > max_cells {
        return Err(MeshError::Invalid(format!(
            "the mesh would have {} cells, more than the {max_cells} allowed: make the size larger",
            inside.len()
        )));
    }

    // Number the cells breadth first from the left, so neighbours get near numbers.
    let centroid_x = |t: usize| {
        let tri = tri_of(dt, t);
        (0..tri.k)
            .map(|i| dt.pts.get(tri.vertex(i)).map_or(0.0, |p| p[0]))
            .sum::<f64>()
            / tri.k.max(1) as f64
    };
    let mut seeds = inside.clone();
    seeds.sort_by(|&a, &b| centroid_x(a).total_cmp(&centroid_x(b)));
    let mut cell_of = vec![NONE; dt.tris.len()];
    let mut queued = vec![false; dt.tris.len()];
    let mut order: Vec<usize> = Vec::with_capacity(inside.len());
    for seed in seeds {
        if queued.get(seed).copied() != Some(false) {
            continue;
        }
        if let Some(q) = queued.get_mut(seed) {
            *q = true;
        }
        let mut queue = VecDeque::from([seed]);
        while let Some(t) = queue.pop_front() {
            if let Some(c) = cell_of.get_mut(t) {
                *c = order.len();
            }
            order.push(t);
            let tri = tri_of(dt, t);
            for i in 0..tri.k {
                let nb = tri.neighbour(i);
                if nb == NONE || !false {
                    continue;
                }
                if queued.get(nb).copied() == Some(false) {
                    if let Some(q) = queued.get_mut(nb) {
                        *q = true;
                    }
                    queue.push_back(nb);
                }
            }
        }
    }

    // The points: a back and a front for each vertex in use, one for a vertex on the axis.
    let wedge = matches!(extrusion, Extrusion::Wedge { .. });
    let mut vertex_of = vec![NONE; dt.pts.len()];
    let (mut back, mut front): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let mut points: Vec<Vec3> = Vec::new();
    for &t in &order {
        let tri = tri_of(dt, t);
        for i in 0..tri.k {
            let v = tri.vertex(i);
            if vertex_of.get(v).copied() != Some(NONE) {
                continue;
            }
            let [x, y] = to_world(dt.pts.get(v).copied().unwrap_or([0.0, 0.0]));
            let index = back.len();
            if let Some(slot) = vertex_of.get_mut(v) {
                *slot = index;
            }
            match *extrusion {
                Extrusion::Planar { thickness } => {
                    points.push(Vec3::new(x, y, 0.0));
                    back.push(points.len() - 1);
                    points.push(Vec3::new(x, y, thickness));
                    front.push(points.len() - 1);
                }
                Extrusion::Wedge { degrees } => {
                    if y.abs() <= tol {
                        points.push(Vec3::new(x, 0.0, 0.0));
                        back.push(points.len() - 1);
                        front.push(points.len() - 1);
                    } else {
                        let half = degrees.to_radians() / 2.0;
                        let (r, z) = (y * half.cos(), y * half.sin());
                        points.push(Vec3::new(x, r, -z));
                        back.push(points.len() - 1);
                        points.push(Vec3::new(x, r, z));
                        front.push(points.len() - 1);
                    }
                }
            }
        }
    }
    let side = |a: usize, b: usize| {
        let (a, b) = (
            vertex_of.get(a).copied().unwrap_or(NONE),
            vertex_of.get(b).copied().unwrap_or(NONE),
        );
        let get = |list: &Vec<usize>, i: usize| list.get(i).copied().unwrap_or(0);
        face(vec![
            get(&back, a),
            get(&back, b),
            get(&front, b),
            get(&front, a),
        ])
    };

    // The side faces: between two cells (the lower number owns it) or on the boundary.
    let mut internal: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut boundary: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); patch_names.len()];
    for (c, &t) in order.iter().enumerate() {
        let tri = tri_of(dt, t);
        for i in 0..tri.k {
            let (a, b) = tri.edge(i);
            let nb = tri.neighbour(i);
            let k = if a < b { (a, b) } else { (b, a) };
            if let Some(&patch) = dt.segs.get(&k) {
                if let Some(list) = boundary.get_mut(patch) {
                    list.push((c, a, b));
                }
            } else if nb != NONE {
                let n = cell_of.get(nb).copied().unwrap_or(NONE);
                if n != NONE && n > c {
                    internal.push((c, n, a, b));
                }
            }
        }
    }
    internal.sort_by_key(|&(c, n, _, _)| (c, n));

    let mut faces = FaceList {
        offsets: vec![0],
        points: Vec::new(),
    };
    let mut owner = Vec::new();
    let mut neighbour = Vec::new();
    let add = |faces: &mut FaceList, f: &[usize]| {
        faces.points.extend_from_slice(f);
        faces.offsets.push(faces.points.len());
    };
    for &(c, n, a, b) in &internal {
        if let Some(f) = side(a, b) {
            add(&mut faces, &f);
            owner.push(c);
            neighbour.push(n);
        }
    }
    let mut patches = Vec::new();
    let mut make = |name: &str, kind: &str, start: usize, owner: &Vec<usize>| {
        patches.push(RawPatch {
            name: name.to_owned(),
            kind: kind.to_owned(),
            start_face: start,
            n_faces: owner.len() - start,
            groups: Vec::new(),
            dict: Dictionary::new(),
        });
    };
    for ((name, kind), list) in patch_names.iter().zip(patch_kinds).zip(&boundary) {
        let start = owner.len();
        let mut sorted = list.clone();
        sorted.sort_by_key(|&(c, _, _)| c);
        for &(c, a, b) in &sorted {
            if let Some(f) = side(a, b) {
                add(&mut faces, &f);
                owner.push(c);
            }
        }
        if owner.len() > start {
            make(name, kind, start, &owner);
        }
    }
    let corner = |list: &Vec<usize>, tri: &Cell, i: usize| {
        let v = vertex_of.get(tri.vertex(i)).copied().unwrap_or(NONE);
        list.get(v).copied().unwrap_or(0)
    };
    let ends = |front_side: bool, faces: &mut FaceList, owner: &mut Vec<usize>| {
        for (c, &t) in order.iter().enumerate() {
            let tri = tri_of(dt, t);
            let f: Vec<usize> = if front_side {
                (0..tri.k).map(|i| corner(&front, &tri, i)).collect()
            } else {
                (0..tri.k).rev().map(|i| corner(&back, &tri, i)).collect()
            };
            faces.points.extend_from_slice(&f);
            faces.offsets.push(faces.points.len());
            owner.push(c);
        }
    };
    if wedge {
        let start = owner.len();
        ends(true, &mut faces, &mut owner);
        make("wedgeFront", "wedge", start, &owner);
        let start = owner.len();
        ends(false, &mut faces, &mut owner);
        make("wedgeBack", "wedge", start, &owner);
    } else {
        let start = owner.len();
        ends(true, &mut faces, &mut owner);
        ends(false, &mut faces, &mut owner);
        make("frontAndBack", "empty", start, &owner);
    }

    Ok(RawPolyMesh {
        points,
        faces,
        owner,
        neighbour,
        patches,
        cell_zones: Vec::new(),
        face_zones: Vec::new(),
    })
}
