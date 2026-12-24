// SPDX-License-Identifier: GPL-3.0-or-later
//! The direct stiffness solver.
//!
//! The model is validated first, so every index used below was checked there; the matrix code
//! indexes arrays it sized itself.
#![allow(clippy::indexing_slicing)]

use crate::diagram::{Diagram, Extremes, member_diagram};
use crate::element::{
    Condensed, Mat6, Vec6, condense, equivalent_loads, geometric_stiffness, local_stiffness,
};
use crate::model::{Kind, LoadKind, Model};
use crate::{Error, Result};

/// A support reaction: forces (N) and moment (N·m) the support exerts on the structure.
#[derive(Debug, Clone, PartialEq)]
pub struct Reaction {
    /// Index of the node.
    pub node: usize,
    /// Fx, Fy, Mz.
    pub f: [f64; 3],
    /// Which of the three directions are held (or sprung); the others carry nothing.
    pub held: [bool; 3],
}

/// The results for one member.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberResult {
    /// Length (m).
    pub length: f64,
    /// Angle of the member's axis from the global x axis (radians).
    pub angle: f64,
    /// The forces the ends exert on the member in local axes `[N1, V1, M1, N2, V2, M2]`.
    pub end_forces: Vec6,
    /// Local displacements of the ends `[u1, v1, θ1, u2, v2, θ2]` (m, rad), hinge rotations
    /// included.
    pub end_displacements: Vec6,
    /// The diagrams along the member.
    pub diagram: Diagram,
    /// Their largest and smallest values.
    pub extremes: Extremes,
    /// The largest normal stress of the extreme fibres, `|N|/A + |M| c/I` (Pa), and where.
    pub max_stress: f64,
    /// The largest average shear stress `|V|/Av` (Pa).
    pub max_shear_stress: f64,
    /// `max_stress` over the yield strength; `None` when the material has none.
    pub utilisation: Option<f64>,
}

/// What the solver finds.
#[derive(Debug, Clone, PartialEq)]
pub struct Solution {
    /// The displacement of every node: horizontal (m), vertical (m), rotation (rad).
    pub displacements: Vec<[f64; 3]>,
    /// The support reactions.
    pub reactions: Vec<Reaction>,
    /// The members' results, in the order of the model.
    pub members: Vec<MemberResult>,
    /// Sum of the loads and the reactions: horizontal, vertical (N) and moment about the origin
    /// (N·m). It should be zero apart from round-off.
    pub residual: [f64; 3],
    /// The largest size of a load or reaction, to read the residual against.
    pub scale: f64,
    /// How large the residual may be, relative to `scale`, for the check to pass: round-off for
    /// a first-order solution, a little more for second order, whose geometric stiffness is
    /// linear in the rotations.
    pub tolerance: f64,
    /// Things the engineer should know (a held rotation, a node with nothing attached…).
    pub notes: Vec<String>,
}

impl Solution {
    /// The node with the largest translation, and its size (m).
    pub fn max_displacement(&self) -> (usize, f64) {
        let mut best = (0, 0.0);
        for (i, d) in self.displacements.iter().enumerate() {
            let s = d[0].hypot(d[1]);
            if s > best.1 {
                best = (i, s);
            }
        }
        best
    }
}

pub(crate) struct Geo {
    pub(crate) l: f64,
    pub(crate) c: f64,
    pub(crate) s: f64,
}

pub(crate) fn rotation(g: &Geo) -> Mat6 {
    let (c, s) = (g.c, g.s);
    let mut t = [[0.0; 6]; 6];
    for n in 0..2 {
        let o = 3 * n;
        t[o][o] = c;
        t[o][o + 1] = s;
        t[o + 1][o] = -s;
        t[o + 1][o + 1] = c;
        t[o + 2][o + 2] = 1.0;
    }
    t
}

pub(crate) fn to_global(k: &Mat6, t: &Mat6) -> Mat6 {
    let mut kt = [[0.0; 6]; 6];
    for i in 0..6 {
        for j in 0..6 {
            for m in 0..6 {
                kt[i][j] += k[i][m] * t[m][j];
            }
        }
    }
    let mut out = [[0.0; 6]; 6];
    for i in 0..6 {
        for j in 0..6 {
            for m in 0..6 {
                out[i][j] += t[m][i] * kt[m][j];
            }
        }
    }
    out
}

pub(crate) const DIRECTIONS: [&str; 3] = ["horizontal movement", "vertical movement", "rotation"];

/// Solves `a x = b` for symmetric positive-definite `a` (row-major, `n × n`) by Cholesky
/// factorisation. Returns the index of the first pivot that is not positive on failure.
fn cholesky_solve(
    mut a: Vec<f64>,
    n: usize,
    b: &mut [f64],
    diag: &[f64],
) -> std::result::Result<(), usize> {
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        if d <= 1e-11 * diag[j].max(f64::MIN_POSITIVE) {
            return Err(j);
        }
        let d = d.sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s -= a[i * n + k] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    for i in (0..n).rev() {
        let mut s = b[i];
        for k in i + 1..n {
            s -= a[k * n + i] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    Ok(())
}

/// Solves the model.
pub fn solve(model: &Model) -> Result<Solution> {
    solve_with(model, None)
}

/// Solves the model; with the axial force of every member (tension positive) the members get
/// their geometric stiffness, which is the second-order (P-Δ) analysis of those forces.
pub(crate) fn solve_with(model: &Model, axial: Option<&[f64]>) -> Result<Solution> {
    model.validate()?;
    let nn = model.nodes.len();
    let n = 3 * nn;
    let mut notes = Vec::new();

    let mut geos = Vec::with_capacity(model.members.len());
    let mut conds: Vec<Condensed> = Vec::with_capacity(model.members.len());
    let mut loads_by_member: Vec<Vec<LoadKind>> = vec![Vec::new(); model.members.len()];
    for ml in &model.member_loads {
        loads_by_member[ml.member].push(ml.kind);
    }

    let mut k_glob = vec![0.0; n * n];
    let mut f_glob = vec![0.0; n];
    let mut has_rotation = vec![false; nn];
    let mut has_member = vec![false; nn];

    for (idx, m) in model.members.iter().enumerate() {
        let (a, b) = (&model.nodes[m.start], &model.nodes[m.end]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let l = dx.hypot(dy);
        let geo = Geo {
            l,
            c: dx / l,
            s: dy / l,
        };
        let mat = &model.materials[m.material];
        let sec = &model.sections[m.section];
        let mut k = local_stiffness(mat.e * sec.a, mat.e * sec.i, l, m.kind);
        if let Some(ax) = axial {
            let g = geometric_stiffness(ax.get(idx).copied().unwrap_or(0.0), l, m.kind);
            for (row, grow) in k.iter_mut().zip(&g) {
                for (v, gv) in row.iter_mut().zip(grow) {
                    *v += gv;
                }
            }
        }
        let mut f = [0.0; 6];
        for load in &loads_by_member[idx] {
            let e = equivalent_loads(l, *load);
            for i in 0..6 {
                f[i] += e[i];
            }
        }
        let (rs, re) = if m.kind == Kind::Frame {
            (m.release_start, m.release_end)
        } else {
            (false, false)
        };
        let cond = condense(k, f, rs, re, &m.name)?;
        let t = rotation(&geo);
        let kg = to_global(&cond.k_eff, &t);
        let nodes = [m.start, m.end];
        for (ia, &na) in nodes.iter().enumerate() {
            has_member[na] = true;
            if m.kind == Kind::Frame && !(ia == 0 && rs) && !(ia == 1 && re) {
                has_rotation[na] = true;
            }
            for d in 0..3 {
                let mut s = 0.0;
                for (row, f) in t.iter().zip(cond.f_eff.iter()) {
                    s += row[3 * ia + d] * f;
                }
                f_glob[3 * na + d] += s;
                for (ib, &nb) in nodes.iter().enumerate() {
                    for e in 0..3 {
                        k_glob[(3 * na + d) * n + 3 * nb + e] += kg[3 * ia + d][3 * ib + e];
                    }
                }
            }
        }
        geos.push(geo);
        conds.push(cond);
    }

    for l in &model.node_loads {
        for d in 0..3 {
            f_glob[3 * l.node + d] += l.f[d];
        }
    }

    // Supports.
    let mut fixed = vec![false; n];
    let mut prescribed = vec![0.0; n];
    let mut spring = vec![0.0; n];
    let mut supported = vec![false; nn];
    for s in &model.supports {
        supported[s.node] = true;
        for d in 0..3 {
            let g = 3 * s.node + d;
            if s.fixed[d] {
                fixed[g] = true;
                if s.prescribed[d] != 0.0 {
                    prescribed[g] = s.prescribed[d];
                }
            }
            spring[g] += s.spring[d];
        }
    }
    for g in 0..n {
        if !fixed[g] && spring[g] > 0.0 {
            k_glob[g * n + g] += spring[g];
        }
    }
    // Rotations nothing resists, and nodes nothing is attached to.
    for i in 0..nn {
        let name = &model.nodes[i].name;
        if !has_member[i] {
            notes.push(format!("Node {name} has no member; it is held in place."));
            for d in 0..3 {
                fixed[3 * i + d] = true;
            }
        } else if !has_rotation[i] && !fixed[3 * i + 2] && spring[3 * i + 2] == 0.0 {
            fixed[3 * i + 2] = true;
            notes.push(format!(
                "The rotation of node {name} is resisted by no member; it is held at zero."
            ));
        }
    }

    let free: Vec<usize> = (0..n).filter(|&g| !fixed[g]).collect();
    let mut u = vec![0.0; n];
    for g in 0..n {
        if fixed[g] {
            u[g] = prescribed[g];
        }
    }
    if !free.is_empty() {
        let nf = free.len();
        let mut a = vec![0.0; nf * nf];
        let mut diag = vec![0.0; nf];
        let mut rhs = vec![0.0; nf];
        for (i, &gi) in free.iter().enumerate() {
            for (j, &gj) in free.iter().enumerate() {
                a[i * nf + j] = k_glob[gi * n + gj];
            }
            diag[i] = k_glob[gi * n + gi];
            let mut r = f_glob[gi];
            for g in 0..n {
                if fixed[g] && prescribed[g] != 0.0 {
                    r -= k_glob[gi * n + g] * prescribed[g];
                }
            }
            rhs[i] = r;
        }
        if let Err(j) = cholesky_solve(a, nf, &mut rhs, &diag) {
            let g = free[j];
            return Err(Error::Mechanism(format!(
                "The structure is not stable: nothing stops the {} of node {}. \
                 Check that the supports hold it and that its members are connected",
                DIRECTIONS[g % 3],
                model.nodes[g / 3].name
            )));
        }
        for (i, &g) in free.iter().enumerate() {
            u[g] = rhs[i];
        }
        if u.iter().any(|v| !v.is_finite()) {
            return Err(Error::Mechanism(
                "The structure is so close to a mechanism that the solution is not a number".into(),
            ));
        }
    }

    // Reactions at held directions and springs.
    let mut reactions = Vec::new();
    let mut react_vec = vec![0.0; n];
    for s_node in 0..nn {
        let mut held = [false; 3];
        let mut f = [0.0; 3];
        let mut any = false;
        for d in 0..3 {
            let g = 3 * s_node + d;
            let user_fixed = model
                .supports
                .iter()
                .any(|s| s.node == s_node && s.fixed[d]);
            if user_fixed {
                let mut r = -f_glob[g];
                for j in 0..n {
                    r += k_glob[g * n + j] * u[j];
                }
                f[d] = r;
                held[d] = true;
                any = true;
            } else if spring[g] > 0.0 {
                f[d] = -spring[g] * u[g];
                held[d] = true;
                any = true;
            }
            react_vec[g] = f[d];
        }
        if any {
            reactions.push(Reaction {
                node: s_node,
                f,
                held,
            });
        }
    }
    // Reaction forces on auto-held rotations are zero by construction; the check below keeps the
    // accounting honest for all of them.
    for g in 0..n {
        if fixed[g] && react_vec[g] == 0.0 {
            let node = g / 3;
            let user = model
                .supports
                .iter()
                .any(|s| s.node == node && s.fixed[g % 3]);
            if !user {
                let mut r = -f_glob[g];
                for j in 0..n {
                    r += k_glob[g * n + j] * u[j];
                }
                react_vec[g] = r;
            }
        }
    }

    // Global equilibrium of loads and reactions.
    let mut residual = [0.0; 3];
    let mut scale: f64 = 0.0;
    for (i, node) in model.nodes.iter().enumerate() {
        let fx = f_glob[3 * i] + react_vec[3 * i];
        let fy = f_glob[3 * i + 1] + react_vec[3 * i + 1];
        let mz = f_glob[3 * i + 2] + react_vec[3 * i + 2];
        residual[0] += fx;
        residual[1] += fy;
        // With the geometric stiffness the equilibrium holds on the deformed geometry, so the
        // moment about the origin is taken at the displaced node.
        let (px, py) = if axial.is_some() {
            (node.x + u[3 * i], node.y + u[3 * i + 1])
        } else {
            (node.x, node.y)
        };
        residual[2] += mz + px * fy - py * fx;
        for d in 0..3 {
            scale = scale
                .max(f_glob[3 * i + d].abs())
                .max(react_vec[3 * i + d].abs());
        }
    }

    // Member results.
    let mut members = Vec::with_capacity(model.members.len());
    for (idx, m) in model.members.iter().enumerate() {
        let geo = &geos[idx];
        let t = rotation(geo);
        let mut ug = [0.0; 6];
        for d in 0..3 {
            ug[d] = u[3 * m.start + d];
            ug[3 + d] = u[3 * m.end + d];
        }
        let mut ul = [0.0; 6];
        for i in 0..6 {
            for j in 0..6 {
                ul[i] += t[i][j] * ug[j];
            }
        }
        let cond = &conds[idx];
        let end_displacements = cond.complete(ul);
        let f_end = cond.end_forces(ul);
        let mat = &model.materials[m.material];
        let sec = &model.sections[m.section];
        let diagram = member_diagram(
            geo.l,
            mat.e * sec.i,
            mat.e * sec.a,
            f_end,
            end_displacements,
            &loads_by_member[idx],
        );
        let extremes = diagram.extremes();
        let c = sec.depth / 2.0;
        let mut max_stress: f64 = 0.0;
        let mut max_v: f64 = 0.0;
        for k in 0..diagram.x.len() {
            let s = diagram.n[k].abs() / sec.a + diagram.m[k].abs() * c / sec.i;
            max_stress = max_stress.max(s);
            max_v = max_v.max(diagram.v[k].abs());
        }
        let utilisation = (mat.fy > 0.0).then_some(max_stress / mat.fy);
        members.push(MemberResult {
            length: geo.l,
            angle: geo.s.atan2(geo.c),
            end_forces: f_end,
            end_displacements,
            diagram,
            extremes,
            max_stress,
            max_shear_stress: max_v / sec.shear_area,
            utilisation,
        });
    }

    let displacements = (0..nn)
        .map(|i| [u[3 * i], u[3 * i + 1], u[3 * i + 2]])
        .collect();
    Ok(Solution {
        displacements,
        reactions,
        members,
        residual,
        scale,
        tolerance: if axial.is_some() { 1e-4 } else { 1e-6 },
        notes,
    })
}
