// SPDX-License-Identifier: GPL-3.0-or-later
//! Three-dimensional linear elasticity on a mesh of any of the usual solid elements.
//!
//! Where [`crate::solid`] cuts a block of its own, this takes a mesh somebody else made: linear
//! and quadratic tetrahedra and hexahedra, each with the numbering the Abaqus family of programs
//! uses (corner nodes first, then the nodes in the middle of the edges), so a deck from
//! one of them describes the same element here. Elements are isoparametric, integrated with Gauss
//! rules (the hexahedra fully, or reduced for the 20-node one when asked), and loads are
//! nodal forces, pressures on element faces, body weight and prescribed displacements.
//!
//! Units are whatever the model uses, as long as they are consistent; nothing here converts them.
//!
//! The elements are checked in the tests against closed forms (a uniform stress state is
//! reproduced exactly by every element, a cantilever approaches the beam-theory deflection, the
//! supports balance the loads) and the real decks in the Abaqus reader's tests against the
//! results another program wrote for the same models.

use crate::Error;
use crate::elasticity::Material;
use crate::solid::{constitutive, von_mises};
use crate::sparse::{Triplets, solve};

/// The most elements a model may have.
pub const MAX_ELEMENTS: usize = 200_000;
/// The most nodes a model may have.
pub const MAX_NODES: usize = 400_000;

/// The kind of an element: how many nodes it has and what they mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Four nodes, constant strain.
    Tet4,
    /// Ten nodes: four corners and the six edge midpoints.
    Tet10,
    /// Eight nodes, trilinear.
    Hex8,
    /// Twenty nodes: eight corners and the twelve edge midpoints, integrated fully (3 × 3 × 3).
    Hex20,
    /// The same twenty nodes integrated with the reduced 2 × 2 × 2 rule.
    Hex20Reduced,
    /// Six nodes, a triangular prism (linear).
    Wedge6,
    /// Fifteen nodes, a quadratic prism.
    Wedge15,
}

impl Kind {
    pub fn node_count(self) -> usize {
        match self {
            Kind::Tet4 => 4,
            Kind::Tet10 => 10,
            Kind::Hex8 => 8,
            Kind::Hex20 | Kind::Hex20Reduced => 20,
            Kind::Wedge6 => 6,
            Kind::Wedge15 => 15,
        }
    }

    /// The corner nodes of the faces, numbered from 1 as the Abaqus family does, each with the
    /// nodes of the face in the order the face's own element wants (corners, then midpoints).
    /// Seen from outside, the order of the corners runs clockwise: the right-hand normal points
    /// into the element, which is where a positive pressure pushes.
    pub fn faces(self) -> &'static [&'static [usize]] {
        match self {
            Kind::Tet4 => &[&[1, 2, 3], &[1, 4, 2], &[2, 4, 3], &[3, 4, 1]],
            Kind::Tet10 => &[
                &[1, 2, 3, 5, 6, 7],
                &[1, 4, 2, 8, 9, 5],
                &[2, 4, 3, 9, 10, 6],
                &[3, 4, 1, 10, 8, 7],
            ],
            Kind::Hex8 => &[
                &[1, 2, 3, 4],
                &[5, 8, 7, 6],
                &[1, 5, 6, 2],
                &[2, 6, 7, 3],
                &[3, 7, 8, 4],
                &[4, 8, 5, 1],
            ],
            Kind::Hex20 | Kind::Hex20Reduced => &[
                &[1, 2, 3, 4, 9, 10, 11, 12],
                &[5, 8, 7, 6, 16, 15, 14, 13],
                &[1, 5, 6, 2, 17, 13, 18, 9],
                &[2, 6, 7, 3, 18, 14, 19, 10],
                &[3, 7, 8, 4, 19, 15, 20, 11],
                &[4, 8, 5, 1, 20, 16, 17, 12],
            ],
            Kind::Wedge6 => &[
                &[1, 2, 3],
                &[4, 6, 5],
                &[1, 4, 5, 2],
                &[2, 5, 6, 3],
                &[3, 6, 4, 1],
            ],
            Kind::Wedge15 => &[
                &[1, 2, 3, 7, 8, 9],
                &[4, 6, 5, 12, 11, 10],
                &[1, 4, 5, 2, 13, 10, 14, 7],
                &[2, 5, 6, 3, 14, 11, 15, 8],
                &[3, 6, 4, 1, 15, 12, 13, 9],
            ],
        }
    }
}

/// One element: its kind, its nodes in order (indices into the model's nodes) and its material.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshElement {
    pub kind: Kind,
    pub nodes: Vec<usize>,
    pub material: usize,
}

/// A mesh with its material, supports and loads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshModel {
    pub nodes: Vec<[f64; 3]>,
    pub elements: Vec<MeshElement>,
    pub materials: Vec<Material>,
    /// A held displacement: node, component (0 = x, 1 = y, 2 = z) and its value.
    pub fixed: Vec<(usize, usize, f64)>,
    /// A force on a node: node, component and force.
    pub forces: Vec<(usize, usize, f64)>,
    /// A pressure on the face of an element, pushing into it when positive: element, face (from 1)
    /// and pressure.
    pub pressures: Vec<(usize, usize, f64)>,
    /// The acceleration of gravity along x, y and z (zero for none).
    pub gravity: [f64; 3],
}

/// What the solver found.
#[derive(Clone, Debug)]
pub struct MeshSolution {
    /// The displacement of every node.
    pub displacement: Vec<[f64; 3]>,
    /// The six stress components of every element, averaged over its integration points:
    /// `[σx, σy, σz, τxy, τyz, τzx]`.
    pub stress: Vec<[f64; 6]>,
    /// The von Mises stress of every element.
    pub von_mises: Vec<f64>,
    pub max_von_mises: f64,
    pub max_displacement: f64,
    /// The force the supports exert on the body.
    pub reactions: [f64; 3],
    /// The force the loads and gravity put on the body.
    pub applied: [f64; 3],
    pub volume: f64,
    pub iterations: usize,
}

/// Shape functions and their derivatives with respect to the natural coordinates at a point.
fn shape(kind: Kind, p: [f64; 3]) -> (Vec<f64>, Vec<[f64; 3]>) {
    match kind {
        Kind::Hex8 | Kind::Hex20 | Kind::Hex20Reduced => hex_shape(kind.node_count(), p),
        Kind::Tet4 | Kind::Tet10 => tet_shape(kind.node_count(), p),
        Kind::Wedge6 | Kind::Wedge15 => wedge_shape(kind.node_count(), p),
    }
}

/// The natural coordinates of the nodes of a hexahedron of 8 or 20 nodes.
fn hex_node(i: usize) -> [f64; 3] {
    const CORNER: [[f64; 3]; 8] = [
        [-1.0, -1.0, -1.0],
        [1.0, -1.0, -1.0],
        [1.0, 1.0, -1.0],
        [-1.0, 1.0, -1.0],
        [-1.0, -1.0, 1.0],
        [1.0, -1.0, 1.0],
        [1.0, 1.0, 1.0],
        [-1.0, 1.0, 1.0],
    ];
    // The pairs of corners the midpoints sit between.
    const EDGE: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    if i < 8 {
        CORNER[i]
    } else {
        let (a, b) = EDGE[(i - 8) % 12];
        let (a, b) = (CORNER[a], CORNER[b]);
        [
            0.5 * (a[0] + b[0]),
            0.5 * (a[1] + b[1]),
            0.5 * (a[2] + b[2]),
        ]
    }
}

fn hex_shape(count: usize, p: [f64; 3]) -> (Vec<f64>, Vec<[f64; 3]>) {
    let mut n = Vec::with_capacity(count);
    let mut dn = Vec::with_capacity(count);
    let [x, y, z] = p;
    for i in 0..count {
        let [a, b, c] = hex_node(i);
        let (pp, qq, rr) = (1.0 + a * x, 1.0 + b * y, 1.0 + c * z);
        if count == 8 {
            n.push(pp * qq * rr / 8.0);
            dn.push([a * qq * rr / 8.0, b * pp * rr / 8.0, c * pp * qq / 8.0]);
        } else if a != 0.0 && b != 0.0 && c != 0.0 {
            let s = a * x + b * y + c * z - 2.0;
            n.push(pp * qq * rr * s / 8.0);
            dn.push([
                a * qq * rr * (s + pp) / 8.0,
                b * pp * rr * (s + qq) / 8.0,
                c * pp * qq * (s + rr) / 8.0,
            ]);
        } else if a == 0.0 {
            let w = 1.0 - x * x;
            n.push(w * qq * rr / 4.0);
            dn.push([-2.0 * x * qq * rr / 4.0, w * b * rr / 4.0, w * qq * c / 4.0]);
        } else if b == 0.0 {
            let w = 1.0 - y * y;
            n.push(w * pp * rr / 4.0);
            dn.push([w * a * rr / 4.0, -2.0 * y * pp * rr / 4.0, w * pp * c / 4.0]);
        } else {
            let w = 1.0 - z * z;
            n.push(w * pp * qq / 4.0);
            dn.push([w * a * qq / 4.0, w * pp * b / 4.0, -2.0 * z * pp * qq / 4.0]);
        }
    }
    (n, dn)
}

fn tet_shape(count: usize, p: [f64; 3]) -> (Vec<f64>, Vec<[f64; 3]>) {
    let l = [1.0 - p[0] - p[1] - p[2], p[0], p[1], p[2]];
    let dl = [
        [-1.0, -1.0, -1.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    ];
    if count == 4 {
        return (l.to_vec(), dl.to_vec());
    }
    let mut n = Vec::with_capacity(10);
    let mut dn = Vec::with_capacity(10);
    for i in 0..4 {
        n.push(l[i] * (2.0 * l[i] - 1.0));
        dn.push(dl[i].map(|d| (4.0 * l[i] - 1.0) * d));
    }
    for (a, b) in [(0, 1), (1, 2), (2, 0), (0, 3), (1, 3), (2, 3)] {
        n.push(4.0 * l[a] * l[b]);
        let mut d = [0.0; 3];
        for c in 0..3 {
            d[c] = 4.0 * (l[b] * dl[a][c] + l[a] * dl[b][c]);
        }
        dn.push(d);
    }
    (n, dn)
}

/// Prism of 6 or 15 nodes: a triangle in (ξ, η) extruded along ζ from -1 to 1. Nodes 1-3 are the
/// bottom corners (ζ = -1), 4-6 the top ones; the 15-node prism then has the midpoints of the
/// bottom edges (7-9), of the top edges (10-12) and of the vertical edges (13-15).
fn wedge_shape(count: usize, p: [f64; 3]) -> (Vec<f64>, Vec<[f64; 3]>) {
    let z = p[2];
    let l = [1.0 - p[0] - p[1], p[0], p[1]];
    let dl = [[-1.0, -1.0], [1.0, 0.0], [0.0, 1.0]];
    let mut n = Vec::with_capacity(count);
    let mut dn = Vec::with_capacity(count);
    if count == 6 {
        for zc in [-1.0, 1.0] {
            let f = 0.5 * (1.0 + zc * z);
            for i in 0..3 {
                n.push(l[i] * f);
                dn.push([dl[i][0] * f, dl[i][1] * f, l[i] * 0.5 * zc]);
            }
        }
        return (n, dn);
    }
    for zc in [-1.0, 1.0] {
        let f = 1.0 + zc * z;
        for i in 0..3 {
            n.push(0.5 * l[i] * (2.0 * l[i] - 1.0) * f - 0.5 * l[i] * (1.0 - z * z));
            let g =
                |k: usize| 0.5 * (4.0 * l[i] - 1.0) * dl[i][k] * f - 0.5 * dl[i][k] * (1.0 - z * z);
            dn.push([g(0), g(1), 0.5 * l[i] * (2.0 * l[i] - 1.0) * zc + l[i] * z]);
        }
    }
    for zc in [-1.0, 1.0] {
        let f = 1.0 + zc * z;
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            n.push(2.0 * l[a] * l[b] * f);
            let g = |k: usize| 2.0 * (dl[a][k] * l[b] + l[a] * dl[b][k]) * f;
            dn.push([g(0), g(1), 2.0 * l[a] * l[b] * zc]);
        }
    }
    for i in 0..3 {
        let w = 1.0 - z * z;
        n.push(l[i] * w);
        dn.push([dl[i][0] * w, dl[i][1] * w, -2.0 * z * l[i]]);
    }
    (n, dn)
}

/// The integration points and weights of an element.
fn rule(kind: Kind) -> Vec<([f64; 3], f64)> {
    let g2 = 1.0 / 3.0_f64.sqrt();
    let g3 = (0.6_f64).sqrt();
    let line2 = [(-g2, 1.0), (g2, 1.0)];
    let line3 = [(-g3, 5.0 / 9.0), (0.0, 8.0 / 9.0), (g3, 5.0 / 9.0)];
    let mut out = Vec::new();
    match kind {
        Kind::Hex8 | Kind::Hex20Reduced => {
            for &(x, wx) in &line2 {
                for &(y, wy) in &line2 {
                    for &(z, wz) in &line2 {
                        out.push(([x, y, z], wx * wy * wz));
                    }
                }
            }
        }
        Kind::Hex20 => {
            for &(x, wx) in &line3 {
                for &(y, wy) in &line3 {
                    for &(z, wz) in &line3 {
                        out.push(([x, y, z], wx * wy * wz));
                    }
                }
            }
        }
        Kind::Tet4 => out.push(([0.25, 0.25, 0.25], 1.0 / 6.0)),
        Kind::Tet10 => {
            let (a, b) = (0.138_196_601_125_010_5, 0.585_410_196_624_968_5);
            for p in [[a, a, a], [b, a, a], [a, b, a], [a, a, b]] {
                out.push((p, 1.0 / 24.0));
            }
        }
        Kind::Wedge6 | Kind::Wedge15 => {
            // Three points on the triangle times two (or three) along the axis.
            let tri = [
                ([1.0 / 6.0, 1.0 / 6.0], 1.0 / 6.0),
                ([2.0 / 3.0, 1.0 / 6.0], 1.0 / 6.0),
                ([1.0 / 6.0, 2.0 / 3.0], 1.0 / 6.0),
            ];
            let line: &[(f64, f64)] = if kind == Kind::Wedge6 { &line2 } else { &line3 };
            for &(t, wt) in &tri {
                for &(z, wz) in line {
                    out.push(([t[0], t[1], z], wt * wz));
                }
            }
        }
    }
    out
}

/// The shape functions and derivatives of a face (a triangle or a quadrilateral of 3, 4, 6 or 8
/// nodes) at a point of its parent square or triangle.
fn face_shape(count: usize, s: f64, t: f64) -> (Vec<f64>, Vec<[f64; 2]>) {
    match count {
        3 | 6 => {
            let l = [1.0 - s - t, s, t];
            let dl = [[-1.0, -1.0], [1.0, 0.0], [0.0, 1.0]];
            if count == 3 {
                return (l.to_vec(), dl.to_vec());
            }
            let mut n = Vec::new();
            let mut dn = Vec::new();
            for i in 0..3 {
                n.push(l[i] * (2.0 * l[i] - 1.0));
                dn.push([(4.0 * l[i] - 1.0) * dl[i][0], (4.0 * l[i] - 1.0) * dl[i][1]]);
            }
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                n.push(4.0 * l[a] * l[b]);
                dn.push([
                    4.0 * (l[b] * dl[a][0] + l[a] * dl[b][0]),
                    4.0 * (l[b] * dl[a][1] + l[a] * dl[b][1]),
                ]);
            }
            (n, dn)
        }
        _ => {
            let corner = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
            let mid = [[0.0, -1.0], [1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]];
            let mut n = Vec::new();
            let mut dn = Vec::new();
            for i in 0..count {
                let [a, b] = if i < 4 { corner[i] } else { mid[i - 4] };
                let (p, q) = (1.0 + a * s, 1.0 + b * t);
                if count == 4 {
                    n.push(p * q / 4.0);
                    dn.push([a * q / 4.0, b * p / 4.0]);
                } else if i < 4 {
                    let w = a * s + b * t - 1.0;
                    n.push(p * q * w / 4.0);
                    dn.push([a * q * (w + p) / 4.0, b * p * (w + q) / 4.0]);
                } else if a == 0.0 {
                    n.push((1.0 - s * s) * q / 2.0);
                    dn.push([-s * q, (1.0 - s * s) * b / 2.0]);
                } else {
                    n.push((1.0 - t * t) * p / 2.0);
                    dn.push([(1.0 - t * t) * a / 2.0, -t * p]);
                }
            }
            (n, dn)
        }
    }
}

fn face_rule(count: usize) -> Vec<([f64; 2], f64)> {
    match count {
        3 | 6 => vec![
            ([1.0 / 6.0, 1.0 / 6.0], 1.0 / 6.0),
            ([2.0 / 3.0, 1.0 / 6.0], 1.0 / 6.0),
            ([1.0 / 6.0, 2.0 / 3.0], 1.0 / 6.0),
        ],
        _ => {
            let g = (0.6_f64).sqrt();
            let line = [(-g, 5.0 / 9.0), (0.0, 8.0 / 9.0), (g, 5.0 / 9.0)];
            let mut out = Vec::new();
            for &(s, ws) in &line {
                for &(t, wt) in &line {
                    out.push(([s, t], ws * wt));
                }
            }
            out
        }
    }
}

fn inverse3(m: [[f64; 3]; 3]) -> Option<([[f64; 3]; 3], f64)> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if !det.is_finite() || det.abs() < 1e-300 {
        return None;
    }
    let inv = [
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) / det,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) / det,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) / det,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) / det,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) / det,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) / det,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) / det,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) / det,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) / det,
        ],
    ];
    Some((inv, det))
}

/// At one integration point: the weight times the Jacobian, the shape functions and the
/// strain-displacement matrix (6 × 3n, row-major).
struct Point {
    weight: f64,
    n: Vec<f64>,
    b: Vec<f64>,
}

fn point(kind: Kind, coords: &[[f64; 3]], at: [f64; 3], w: f64) -> Result<Point, Error> {
    let (n, dn) = shape(kind, at);
    let mut jac = [[0.0; 3]; 3];
    for (x, d) in coords.iter().zip(&dn) {
        for r in 0..3 {
            for c in 0..3 {
                jac[r][c] += d[r] * x[c];
            }
        }
    }
    let Some((inv, det)) = inverse3(jac) else {
        return Err(Error::Mesh(
            "The mesh has a flat or collapsed element".into(),
        ));
    };
    if det <= 0.0 {
        return Err(Error::Mesh(
            "The mesh has an inverted element (its nodes run the wrong way round)".into(),
        ));
    }
    let count = coords.len();
    let mut b = vec![0.0; 6 * 3 * count];
    for (i, d) in dn.iter().enumerate() {
        // The gradient of the shape function in global axes.
        let mut g = [0.0; 3];
        for c in 0..3 {
            g[c] = inv[c][0] * d[0] + inv[c][1] * d[1] + inv[c][2] * d[2];
        }
        let col = 3 * i;
        let stride = 3 * count;
        b[col] = g[0];
        b[stride + col + 1] = g[1];
        b[2 * stride + col + 2] = g[2];
        b[3 * stride + col] = g[1];
        b[3 * stride + col + 1] = g[0];
        b[4 * stride + col + 1] = g[2];
        b[4 * stride + col + 2] = g[1];
        b[5 * stride + col] = g[2];
        b[5 * stride + col + 2] = g[0];
    }
    Ok(Point {
        weight: w * det,
        n,
        b,
    })
}

fn validate(model: &MeshModel) -> Result<(), Error> {
    if model.nodes.is_empty() || model.elements.is_empty() {
        return Err(Error::Invalid("The model has no elements".into()));
    }
    if model.nodes.len() > MAX_NODES || model.elements.len() > MAX_ELEMENTS {
        return Err(Error::Invalid(format!(
            "The model is too large: at most {MAX_ELEMENTS} elements and {MAX_NODES} nodes"
        )));
    }
    if model.nodes.iter().any(|p| p.iter().any(|v| !v.is_finite())) {
        return Err(Error::Invalid(
            "A node has a coordinate that is not a number".into(),
        ));
    }
    for e in &model.elements {
        if e.nodes.len() != e.kind.node_count() || e.nodes.iter().any(|&n| n >= model.nodes.len()) {
            return Err(Error::Invalid(
                "An element names a node that does not exist".into(),
            ));
        }
        let Some(m) = model.materials.get(e.material) else {
            return Err(Error::Invalid("An element has no material".into()));
        };
        if !(m.young.is_finite() && m.young > 0.0) {
            return Err(Error::Invalid("Young's modulus must be positive".into()));
        }
        if !(m.poisson.is_finite() && m.poisson > -1.0 && m.poisson < 0.5) {
            return Err(Error::Invalid(
                "Poisson's ratio must be between -1 and 0.5".into(),
            ));
        }
        if !(m.density.is_finite() && m.density >= 0.0) {
            return Err(Error::Invalid("The density cannot be negative".into()));
        }
    }
    let n = model.nodes.len();
    if model
        .fixed
        .iter()
        .any(|&(nd, c, v)| nd >= n || c > 2 || !v.is_finite())
        || model
            .forces
            .iter()
            .any(|&(nd, c, v)| nd >= n || c > 2 || !v.is_finite())
    {
        return Err(Error::Invalid("A support or force is not valid".into()));
    }
    for &(e, face, p) in &model.pressures {
        let ok = model
            .elements
            .get(e)
            .is_some_and(|el| face >= 1 && face <= el.kind.faces().len())
            && p.is_finite();
        if !ok {
            return Err(Error::Invalid(
                "A pressure names a face that does not exist".into(),
            ));
        }
    }
    if model.gravity.iter().any(|g| !g.is_finite()) {
        return Err(Error::Invalid("Gravity is not a number".into()));
    }
    Ok(())
}

/// Solves the model.
pub fn solve_mesh(model: &MeshModel) -> Result<MeshSolution, Error> {
    validate(model)?;
    let n = model.nodes.len();
    // A node no element uses carries no stiffness: hold it so it does not make the system singular.
    let mut used = vec![false; n];
    for e in &model.elements {
        for &nd in &e.nodes {
            used[nd] = true;
        }
    }
    let mut value: Vec<Option<f64>> = (0..3 * n)
        .map(|dof| if used[dof / 3] { None } else { Some(0.0) })
        .collect();
    for &(nd, c, v) in &model.fixed {
        if let Some(slot) = value.get_mut(3 * nd + c) {
            *slot = Some(v);
        }
    }
    let mut free_index = vec![usize::MAX; 3 * n];
    let mut free = 0;
    for (dof, held) in value.iter().enumerate() {
        if held.is_none() {
            free_index[dof] = free;
            free += 1;
        }
    }
    if free == 0 {
        return Err(Error::Invalid(
            "Every node is held: nothing can move".into(),
        ));
    }
    if value.iter().all(|v| v.is_none()) {
        return Err(Error::Singular(
            "The body is not held: give it at least one support".into(),
        ));
    }

    let mut stiffness = Triplets::new(free);
    let mut force = vec![0.0; 3 * n];
    let mut applied = [0.0; 3];
    let mut volume = 0.0;
    let d_of: Vec<[[f64; 6]; 6]> = model.materials.iter().map(constitutive).collect();
    let mut points: Vec<Vec<Point>> = Vec::with_capacity(model.elements.len());
    let weight_on = model.gravity.iter().any(|&g| g != 0.0);
    // Prescribed values reach the right-hand side through the columns of the held degrees.
    let mut moved = vec![0.0; free];
    for (ei, e) in model.elements.iter().enumerate() {
        let coords: Vec<[f64; 3]> = e.nodes.iter().map(|&nd| model.nodes[nd]).collect();
        let d = &d_of[e.material];
        let count = e.nodes.len();
        let dofs: Vec<usize> = e
            .nodes
            .iter()
            .flat_map(|&nd| (0..3).map(move |c| 3 * nd + c))
            .collect();
        let m = 3 * count;
        let mut ke = vec![0.0; m * m];
        let mut pts = Vec::new();
        for (at, w) in rule(e.kind) {
            let p = point(e.kind, &coords, at, w).map_err(|_| {
                Error::Mesh(format!("Element {} is flat, collapsed or inverted", ei + 1))
            })?;
            volume += p.weight;
            // D·B, then Bᵀ·(D·B)·weight.
            let mut db = vec![0.0; 6 * m];
            for i in 0..6 {
                for j in 0..m {
                    db[i * m + j] = (0..6).map(|k| d[i][k] * p.b[k * m + j]).sum();
                }
            }
            for i in 0..m {
                for j in 0..m {
                    let k: f64 = (0..6).map(|r| p.b[r * m + i] * db[r * m + j]).sum();
                    ke[i * m + j] += k * p.weight;
                }
            }
            if weight_on {
                let rho = model.materials[e.material].density;
                for (i, &nd) in e.nodes.iter().enumerate() {
                    for c in 0..3 {
                        force[3 * nd + c] += rho * model.gravity[c] * p.n[i] * p.weight;
                    }
                }
                for (a, g) in applied.iter_mut().zip(model.gravity) {
                    *a += rho * g * p.weight;
                }
            }
            pts.push(p);
        }
        for i in 0..m {
            let row = free_index[dofs[i]];
            for j in 0..m {
                let k = ke[i * m + j];
                if row != usize::MAX {
                    let col = free_index[dofs[j]];
                    if col != usize::MAX {
                        stiffness.add(row, col, k);
                    } else if let Some(v) = value[dofs[j]] {
                        moved[row] += k * v;
                    }
                }
            }
        }
        points.push(pts);
    }

    // Pressures: the force on each node is the integral of its shape function times the pressure
    // along the face's normal, which points into the element for a positive pressure.
    for &(ei, face, p) in &model.pressures {
        let e = &model.elements[ei];
        let nodes: Vec<usize> = e.kind.faces()[face - 1]
            .iter()
            .map(|&k| e.nodes[k - 1])
            .collect();
        let corners = if nodes.len() == 3 || nodes.len() == 6 {
            3
        } else {
            4
        };
        let _ = corners;
        for (at, w) in face_rule(nodes.len()) {
            let (nf, dnf) = face_shape(nodes.len(), at[0], at[1]);
            let mut ds = [0.0; 3];
            let mut dt = [0.0; 3];
            for ((&nd, dn), _) in nodes.iter().zip(&dnf).zip(&nf) {
                for c in 0..3 {
                    ds[c] += dn[0] * model.nodes[nd][c];
                    dt[c] += dn[1] * model.nodes[nd][c];
                }
            }
            let normal = [
                ds[1] * dt[2] - ds[2] * dt[1],
                ds[2] * dt[0] - ds[0] * dt[2],
                ds[0] * dt[1] - ds[1] * dt[0],
            ];
            for (&nd, &shape) in nodes.iter().zip(&nf) {
                for c in 0..3 {
                    force[3 * nd + c] += p * normal[c] * shape * w;
                }
            }
            for c in 0..3 {
                applied[c] += p * normal[c] * w;
            }
        }
    }
    for &(nd, c, f) in &model.forces {
        force[3 * nd + c] += f;
        applied[c] += f;
    }

    let rhs: Vec<f64> = (0..3 * n)
        .filter(|&dof| value[dof].is_none())
        .map(|dof| force[dof] - moved[free_index[dof]])
        .collect();
    let (x, convergence) = solve(&stiffness.to_csr(), &rhs, None, 1e-11, 60_000)?;
    let mut u = vec![0.0; 3 * n];
    for (dof, slot) in u.iter_mut().enumerate() {
        *slot = match value[dof] {
            Some(v) => v,
            None => x[free_index[dof]],
        };
    }
    if u.iter().any(|v| !v.is_finite()) {
        return Err(Error::Singular("The solution is not finite".into()));
    }

    // Stress averaged over the points of each element, and the force the elements put on the
    // held degrees of freedom.
    let mut stress = Vec::with_capacity(model.elements.len());
    let mut internal = vec![0.0; 3 * n];
    for (e, pts) in model.elements.iter().zip(&points) {
        let d = &d_of[e.material];
        let m = 3 * e.nodes.len();
        let dofs: Vec<usize> = e
            .nodes
            .iter()
            .flat_map(|&nd| (0..3).map(move |c| 3 * nd + c))
            .collect();
        let ue: Vec<f64> = dofs.iter().map(|&dof| u[dof]).collect();
        let mut mean = [0.0; 6];
        let mut vol = 0.0;
        for p in pts {
            let strain: Vec<f64> = (0..6)
                .map(|i| (0..m).map(|j| p.b[i * m + j] * ue[j]).sum())
                .collect();
            let mut s = [0.0; 6];
            for i in 0..6 {
                s[i] = (0..6).map(|k| d[i][k] * strain[k]).sum();
            }
            for (j, &dof) in dofs.iter().enumerate() {
                internal[dof] += (0..6).map(|i| p.b[i * m + j] * s[i]).sum::<f64>() * p.weight;
            }
            for i in 0..6 {
                mean[i] += s[i] * p.weight;
            }
            vol += p.weight;
        }
        if vol > 0.0 {
            mean = mean.map(|v| v / vol);
        }
        stress.push(mean);
    }
    let mut reactions = [0.0; 3];
    for dof in 0..3 * n {
        if value[dof].is_some() && used[dof / 3] {
            reactions[dof % 3] += internal[dof] - force[dof];
        }
    }
    let von: Vec<f64> = stress.iter().map(von_mises).collect();
    let displacement: Vec<[f64; 3]> = (0..n)
        .map(|nd| [u[3 * nd], u[3 * nd + 1], u[3 * nd + 2]])
        .collect();
    let max_displacement = displacement
        .iter()
        .map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
        .fold(0.0, f64::max);
    Ok(MeshSolution {
        max_von_mises: von.iter().cloned().fold(0.0, f64::max),
        displacement,
        stress,
        von_mises: von,
        max_displacement,
        reactions,
        applied,
        volume,
        iterations: convergence.iterations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEEL: Material = Material::STEEL;

    /// A unit-sided brick of the given element kind, cut `div` times along each side, with its
    /// nodes for the 8- and 20-node kinds in the Abaqus order, and for tetrahedra by splitting.
    fn brick(kind: Kind, size: [f64; 3], div: [usize; 3]) -> MeshModel {
        let mut model = MeshModel {
            materials: vec![STEEL],
            ..MeshModel::default()
        };
        let quad = matches!(kind, Kind::Hex20 | Kind::Hex20Reduced | Kind::Tet10);
        let step = if quad { 2 } else { 1 };
        let grid = [div[0] * step, div[1] * step, div[2] * step];
        let id = |i: usize, j: usize, k: usize| i + (grid[0] + 1) * (j + (grid[1] + 1) * k);
        for k in 0..=grid[2] {
            for j in 0..=grid[1] {
                for i in 0..=grid[0] {
                    model.nodes.push([
                        size[0] * i as f64 / grid[0] as f64,
                        size[1] * j as f64 / grid[1] as f64,
                        size[2] * k as f64 / grid[2] as f64,
                    ]);
                }
            }
        }
        let hex_nodes = |i: usize, j: usize, k: usize| -> Vec<usize> {
            let (i, j, k) = (step * i, step * j, step * k);
            let s = step;
            let corner = |a: usize, b: usize, c: usize| id(i + a * s, j + b * s, k + c * s);
            let mut v = vec![
                corner(0, 0, 0),
                corner(1, 0, 0),
                corner(1, 1, 0),
                corner(0, 1, 0),
                corner(0, 0, 1),
                corner(1, 0, 1),
                corner(1, 1, 1),
                corner(0, 1, 1),
            ];
            if quad {
                let mid = |a: [usize; 3], b: [usize; 3]| {
                    id(
                        i + (a[0] + b[0]) * s / 2,
                        j + (a[1] + b[1]) * s / 2,
                        k + (a[2] + b[2]) * s / 2,
                    )
                };
                let c = [
                    [0, 0, 0],
                    [1, 0, 0],
                    [1, 1, 0],
                    [0, 1, 0],
                    [0, 0, 1],
                    [1, 0, 1],
                    [1, 1, 1],
                    [0, 1, 1],
                ];
                for (a, b) in [
                    (0, 1),
                    (1, 2),
                    (2, 3),
                    (3, 0),
                    (4, 5),
                    (5, 6),
                    (6, 7),
                    (7, 4),
                    (0, 4),
                    (1, 5),
                    (2, 6),
                    (3, 7),
                ] {
                    v.push(mid(c[a], c[b]));
                }
            }
            v
        };
        for k in 0..div[2] {
            for j in 0..div[1] {
                for i in 0..div[0] {
                    let h = hex_nodes(i, j, k);
                    match kind {
                        Kind::Hex8 | Kind::Hex20 | Kind::Hex20Reduced => {
                            model.elements.push(MeshElement {
                                kind,
                                nodes: h,
                                material: 0,
                            });
                        }
                        Kind::Tet4 | Kind::Tet10 => {
                            // Six tetrahedra round the diagonal 1-7 of the cell.
                            let tets: [[usize; 4]; 6] = [
                                [0, 1, 2, 6],
                                [0, 2, 3, 6],
                                [0, 3, 7, 6],
                                [0, 7, 4, 6],
                                [0, 4, 5, 6],
                                [0, 5, 1, 6],
                            ];
                            for t in tets {
                                let corners: Vec<usize> = t.iter().map(|&c| h[c]).collect();
                                let mut nodes = corners.clone();
                                if kind == Kind::Tet10 {
                                    let at = |a: usize, b: usize| {
                                        let (p, q) =
                                            (model.nodes[corners[a]], model.nodes[corners[b]]);
                                        let mid = [
                                            0.5 * (p[0] + q[0]),
                                            0.5 * (p[1] + q[1]),
                                            0.5 * (p[2] + q[2]),
                                        ];
                                        let gi = |v: f64, l: f64, d: usize| {
                                            (v / l * (d * step) as f64).round() as usize
                                        };
                                        id(
                                            gi(mid[0], size[0], div[0]),
                                            gi(mid[1], size[1], div[1]),
                                            gi(mid[2], size[2], div[2]),
                                        )
                                    };
                                    for (a, b) in [(0, 1), (1, 2), (2, 0), (0, 3), (1, 3), (2, 3)] {
                                        nodes.push(at(a, b));
                                    }
                                }
                                // Keep the orientation positive.
                                let p: Vec<[f64; 3]> =
                                    nodes.iter().take(4).map(|&n| model.nodes[n]).collect();
                                let e1 = crate::solid::sub(p[1], p[0]);
                                let e2 = crate::solid::sub(p[2], p[0]);
                                let e3 = crate::solid::sub(p[3], p[0]);
                                if crate::solid::dot(e1, crate::solid::cross(e2, e3)) < 0.0 {
                                    nodes.swap(1, 2);
                                    if kind == Kind::Tet10 {
                                        // Edges 1-2 (5), 2-3 (6), 3-1 (7), 1-4 (8), 2-4 (9), 3-4 (10)
                                        // become 1-3 (7), 3-2 (6), 2-1 (5), 1-4, 3-4, 2-4.
                                        nodes.swap(4, 6);
                                        nodes.swap(8, 9);
                                    }
                                }
                                model.elements.push(MeshElement {
                                    kind,
                                    nodes,
                                    material: 0,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        model
    }

    /// The nodes some element uses (a grid for quadratic elements has nodes nothing needs).
    fn used(model: &MeshModel) -> Vec<bool> {
        let mut used = vec![false; model.nodes.len()];
        for e in &model.elements {
            for &n in &e.nodes {
                used[n] = true;
            }
        }
        used
    }

    /// Holds the x = 0 face on rollers so only the bar's stretch is free, and pulls the far face.
    fn pulled(mut model: MeshModel, size: [f64; 3], stress: f64) -> MeshModel {
        let tol = 1e-9;
        for (i, p) in model.nodes.iter().enumerate() {
            if p[0].abs() < tol {
                model.fixed.push((i, 0, 0.0));
            }
            if p[1].abs() < tol {
                model.fixed.push((i, 1, 0.0));
            }
            if p[2].abs() < tol {
                model.fixed.push((i, 2, 0.0));
            }
        }
        // A pressure of -σ on the face x = size[0]: find the faces by their nodes.
        for (ei, e) in model.elements.iter().enumerate() {
            for (fi, face) in e.kind.faces().iter().enumerate() {
                if face
                    .iter()
                    .all(|&k| (model.nodes[e.nodes[k - 1]][0] - size[0]).abs() < tol)
                {
                    model.pressures.push((ei, fi + 1, -stress));
                }
            }
        }
        model
    }

    #[test]
    fn every_element_reproduces_a_uniform_stress_state() {
        // Constant stress lies in every element's space, so a pulled bar must give σ = F/A and
        // δ = σ·L/E to solver tolerance, whatever the order or the integration rule.
        let size = [2.0, 0.5, 0.25];
        let sigma = 100e6;
        for kind in [
            Kind::Tet4,
            Kind::Tet10,
            Kind::Hex8,
            Kind::Hex20,
            Kind::Hex20Reduced,
        ] {
            let model = pulled(brick(kind, size, [3, 1, 1]), size, sigma);
            let sol = solve_mesh(&model).expect("solves");
            for s in &sol.stress {
                assert!((s[0] - sigma).abs() < 1e-6 * sigma, "{kind:?}: σx {}", s[0]);
                assert!(s[1].abs() < 1e-6 * sigma && s[2].abs() < 1e-6 * sigma);
            }
            let tip = model
                .nodes
                .iter()
                .zip(&sol.displacement)
                .filter(|(p, _)| (p[0] - size[0]).abs() < 1e-9)
                .map(|(_, d)| d[0])
                .fold(0.0, f64::max);
            let expected = sigma * size[0] / 210e9;
            assert!(
                (tip - expected).abs() < 1e-6 * expected,
                "{kind:?}: {tip} against {expected}"
            );
            assert!((sol.volume - size[0] * size[1] * size[2]).abs() < 1e-9);
            // The supports balance the pull.
            let pull = sigma * size[1] * size[2];
            assert!(
                (sol.applied[0] - pull).abs() < 1e-6 * pull,
                "{kind:?}: {:?}",
                sol.applied
            );
            assert!(
                (sol.reactions[0] + sol.applied[0]).abs() < 1e-6 * pull,
                "{kind:?}: {:?} against {:?}",
                sol.reactions,
                sol.applied
            );
        }
    }

    #[test]
    fn a_cantilever_of_quadratic_hexahedra_approaches_the_beam_deflection() {
        // P·L³/(3·E·I) plus the shear part P·L/(κ·G·A); quadratic elements reach it within a
        // few per cent on a coarse mesh where linear ones are far too stiff.
        let (l, side, p) = (1.0_f64, 0.1_f64, 1000.0_f64);
        let size = [l, side, side];
        let mut model = brick(Kind::Hex20, size, [8, 1, 1]);
        for (i, q) in model.nodes.iter().enumerate() {
            if q[0].abs() < 1e-9 {
                for c in 0..3 {
                    model.fixed.push((i, c, 0.0));
                }
            }
        }
        let used = used(&model);
        let tip: Vec<usize> = model
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, q)| used[*i] && (q[0] - l).abs() < 1e-9)
            .map(|(i, _)| i)
            .collect();
        // The consistent share of a uniform force among the eight nodes of a square quadratic
        // face: -1/12 for a corner and 1/3 for a midpoint.
        for &i in &tip {
            let q = model.nodes[i];
            let on_edge = |v: f64| v.abs() < 1e-9 || (v - side).abs() < 1e-9;
            let share = if on_edge(q[1]) && on_edge(q[2]) {
                -1.0 / 12.0
            } else {
                1.0 / 3.0
            };
            model.forces.push((i, 2, -p * share));
        }
        let sol = solve_mesh(&model).expect("solves");
        let deflection =
            tip.iter().map(|&i| -sol.displacement[i][2]).sum::<f64>() / tip.len() as f64;
        let e = 210e9;
        let inertia = side.powi(4) / 12.0;
        let beam = p * l.powi(3) / (3.0 * e * inertia);
        assert!(
            deflection > 0.95 * beam && deflection < 1.10 * beam,
            "{deflection} against {beam}"
        );
    }

    #[test]
    fn quadratic_elements_reproduce_pure_bending_exactly() {
        // The field of a beam bent to curvature κ is quadratic in the coordinates, so quadratic
        // elements must carry it exactly: hold the two ends to it and leave the rest free, and
        // every node must land on the field.
        let (size, kappa, nu) = ([2.0, 0.4, 0.3], 0.01_f64, 0.30_f64);
        let field = |p: [f64; 3]| {
            let (x, y, z) = (p[0], p[1], p[2]);
            [
                kappa * x * z,
                -nu * kappa * y * z,
                -0.5 * kappa * (x * x + nu * (z * z - y * y)),
            ]
        };
        for kind in [Kind::Hex20, Kind::Tet10] {
            let mut model = brick(kind, size, [2, 1, 1]);
            for (i, q) in model.nodes.clone().iter().enumerate() {
                if q[0].abs() < 1e-9 || (q[0] - size[0]).abs() < 1e-9 {
                    for (c, v) in field(*q).into_iter().enumerate() {
                        model.fixed.push((i, c, v));
                    }
                }
            }
            let sol = solve_mesh(&model).expect("solves");
            let used = used(&model);
            for ((q, d), _) in model
                .nodes
                .iter()
                .zip(&sol.displacement)
                .zip(&used)
                .filter(|(_, u)| **u)
            {
                let exact = field(*q);
                for c in 0..3 {
                    assert!(
                        (d[c] - exact[c]).abs() < 1e-8 * kappa * 4.0,
                        "{kind:?} at {q:?}: {d:?} against {exact:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_hanging_column_carries_its_own_weight() {
        let size = [0.1, 0.1, 2.0];
        let mut model = brick(Kind::Hex8, size, [1, 1, 8]);
        for (i, q) in model.nodes.iter().enumerate() {
            if (q[2] - size[2]).abs() < 1e-9 {
                for c in 0..3 {
                    model.fixed.push((i, c, 0.0));
                }
            }
        }
        model.gravity = [0.0, 0.0, -9.80665];
        let sol = solve_mesh(&model).expect("solves");
        let weight = 7850.0 * 9.80665 * 0.1 * 0.1 * 2.0;
        assert!((sol.applied[2] + weight).abs() < 1e-9 * weight);
        assert!((sol.reactions[2] - weight).abs() < 1e-6 * weight);
    }

    #[test]
    fn a_held_displacement_stretches_the_bar() {
        let size = [1.0, 0.2, 0.2];
        let mut model = brick(Kind::Hex8, size, [2, 1, 1]);
        for (i, q) in model.nodes.iter().enumerate() {
            if q[0].abs() < 1e-9 {
                model.fixed.push((i, 0, 0.0));
                if q[1].abs() < 1e-9 && q[2].abs() < 1e-9 {
                    model.fixed.push((i, 1, 0.0));
                    model.fixed.push((i, 2, 0.0));
                }
                if q[1].abs() < 1e-9 && (q[2] - 0.2).abs() < 1e-9 {
                    model.fixed.push((i, 1, 0.0));
                }
            }
            if (q[0] - 1.0).abs() < 1e-9 {
                model.fixed.push((i, 0, 1e-3));
            }
        }
        let sol = solve_mesh(&model).expect("solves");
        let strain = 1e-3;
        // Lateral contraction is free, so σx = E·ε on every element.
        for s in &sol.stress {
            assert!(
                (s[0] - 210e9 * strain).abs() < 1e-6 * 210e9 * strain,
                "{}",
                s[0]
            );
        }
    }

    #[test]
    fn a_pressure_pushes_into_the_element_and_the_supports_balance_it() {
        let size = [1.0, 1.0, 1.0];
        let mut model = brick(Kind::Hex20, size, [1, 1, 1]);
        for (i, q) in model.nodes.iter().enumerate() {
            if q[2].abs() < 1e-9 {
                model.fixed.push((i, 2, 0.0));
            }
        }
        model.fixed.push((0, 0, 0.0));
        model.fixed.push((0, 1, 0.0));
        model.fixed.push((1, 1, 0.0));
        // The top face is the element's face 2.
        model.pressures.push((0, 2, 1e6));
        let sol = solve_mesh(&model).expect("solves");
        assert!((sol.applied[2] + 1e6).abs() < 1e-3, "{:?}", sol.applied);
        assert!((sol.reactions[2] - 1e6).abs() < 1e-3, "{:?}", sol.reactions);
        assert!(sol.stress[0][2] < 0.0, "pushed in: compression");
    }

    #[test]
    fn a_wedge_reproduces_a_uniform_stress_state() {
        // A triangular prism 1 × 1 (a half of a unit square) by 2 long, nodes 1-3 at the bottom.
        for count in [6usize, 15] {
            let kind = if count == 6 {
                Kind::Wedge6
            } else {
                Kind::Wedge15
            };
            let tri = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
            let (z0, z1) = (0.0, 2.0);
            let mut nodes: Vec<[f64; 3]> = Vec::new();
            for z in [z0, z1] {
                for t in tri {
                    nodes.push([t[0], t[1], z]);
                }
            }
            if count == 15 {
                for z in [z0, z1] {
                    for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                        nodes.push([
                            0.5 * (tri[a][0] + tri[b][0]),
                            0.5 * (tri[a][1] + tri[b][1]),
                            z,
                        ]);
                    }
                }
                for t in tri {
                    nodes.push([t[0], t[1], 0.5 * (z0 + z1)]);
                }
            }
            let mut model = MeshModel {
                nodes,
                elements: vec![MeshElement {
                    kind,
                    nodes: (0..count).collect(),
                    material: 0,
                }],
                materials: vec![STEEL],
                ..MeshModel::default()
            };
            let sigma = 50e6;
            for i in 0..model.nodes.len() {
                let q = model.nodes[i];
                if q[2].abs() < 1e-9 {
                    model.fixed.push((i, 2, 0.0));
                }
                if q[0].abs() < 1e-9 {
                    model.fixed.push((i, 0, 0.0));
                }
                if q[1].abs() < 1e-9 {
                    model.fixed.push((i, 1, 0.0));
                }
            }
            // The top face is face 2 of the prism.
            model.pressures.push((0, 2, -sigma));
            let sol = solve_mesh(&model).expect("solves");
            assert!(
                (sol.stress[0][2] - sigma).abs() < 1e-6 * sigma,
                "{kind:?}: {:?}",
                sol.stress[0]
            );
            assert!(
                (sol.volume - 1.0).abs() < 1e-12,
                "{kind:?} volume {}",
                sol.volume
            );
        }
    }

    #[test]
    fn bad_meshes_are_refused_with_a_reason() {
        let mut model = brick(Kind::Hex8, [1.0, 1.0, 1.0], [1, 1, 1]);
        for i in 0..4 {
            model.fixed.push((i, 0, 0.0));
        }
        // Flatten it.
        let flat = {
            let mut m = model.clone();
            for p in &mut m.nodes {
                p[2] = 0.0;
            }
            m
        };
        assert!(matches!(solve_mesh(&flat), Err(Error::Mesh(_))));
        // Turn it inside out.
        let inside_out = {
            let mut m = model.clone();
            m.elements[0].nodes.swap(0, 4);
            m.elements[0].nodes.swap(1, 5);
            m.elements[0].nodes.swap(2, 6);
            m.elements[0].nodes.swap(3, 7);
            m
        };
        assert!(matches!(solve_mesh(&inside_out), Err(Error::Mesh(_))));
        // Nothing holds it.
        let mut loose = brick(Kind::Hex8, [1.0, 1.0, 1.0], [1, 1, 1]);
        loose.forces.push((0, 0, 1.0));
        assert!(solve_mesh(&loose).is_err());
        // A node that does not exist.
        let mut bad = model.clone();
        bad.elements[0].nodes[0] = 999;
        assert!(matches!(solve_mesh(&bad), Err(Error::Invalid(_))));
    }
}
