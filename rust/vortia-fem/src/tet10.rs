// SPDX-License-Identifier: GPL-3.0-or-later
//! Quadratic (ten-node) tetrahedra.
//!
//! The same mesh as the linear solver, with a node added at the middle of every edge. The
//! displacement is then quadratic inside an element, so bending no longer locks: a cantilever
//! that a linear mesh reaches 0.8 of with thousands of elements is within a percent of beam
//! theory with a few hundred. The stiffness integrand is quadratic, so the four-point rule is
//! exact; loads are the consistent ones (a corner carries `-V/20` of a body force and a middle
//! node `V/5`; a corner of a loaded triangle carries nothing and each middle node a third).
//!
//! Only the corner nodes are reported: the middle ones are internal to the solve. The stress of an
//! element is the value at its centre.

use std::collections::HashMap;

use crate::Error;
use crate::elasticity::Material;
use crate::solid::{
    Conditions, SolidSolution, constitutive, cross, dot, gradients, sub, von_mises,
};
use crate::sparse::{Triplets, solve};

/// The edges of a tetrahedron, in the order its middle nodes follow its corners.
const EDGES: [(usize, usize); 6] = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];

/// The four-point rule of degree two: the barycentric coordinates `(a, b, b, b)` and permutations,
/// each with a quarter of the volume.
const A: f64 = 0.585_410_196_624_968_5;
const B: f64 = 0.138_196_601_125_010_5;

fn gauss() -> [[f64; 4]; 4] {
    let mut points = [[B; 4]; 4];
    for (k, point) in points.iter_mut().enumerate() {
        point[k] = A;
    }
    points
}

/// The strain-displacement matrix (6 × 30) at barycentric coordinates `l`.
fn strain_matrix(g: &[[f64; 3]; 4], l: [f64; 4]) -> [[f64; 30]; 6] {
    let mut grad = [[0.0; 3]; 10];
    for i in 0..4 {
        for c in 0..3 {
            grad[i][c] = (4.0 * l[i] - 1.0) * g[i][c];
        }
    }
    for (m, &(i, j)) in EDGES.iter().enumerate() {
        for c in 0..3 {
            grad[4 + m][c] = 4.0 * (l[i] * g[j][c] + l[j] * g[i][c]);
        }
    }
    let mut b = [[0.0; 30]; 6];
    for (i, &[x, y, z]) in grad.iter().enumerate() {
        let col = 3 * i;
        b[0][col] = x;
        b[1][col + 1] = y;
        b[2][col + 2] = z;
        b[3][col] = y;
        b[3][col + 1] = x;
        b[4][col + 1] = z;
        b[4][col + 2] = y;
        b[5][col] = z;
        b[5][col + 2] = x;
    }
    b
}

/// Solves a tetrahedral mesh with quadratic elements. The conditions are those of
/// [`crate::solid::assemble`]; `held` lists the skin triangles a support holds, so the nodes in the
/// middle of their edges are held too.
pub(crate) fn assemble10(
    nodes: Vec<[f64; 3]>,
    tets: Vec<[usize; 4]>,
    material: &Material,
    conditions: Conditions,
) -> Result<SolidSolution, Error> {
    let Conditions {
        fixed,
        held,
        tractions,
        gravity,
    } = conditions;
    let corners = nodes.len();
    // A node in the middle of every edge, shared by the elements that meet there.
    let mut middle: HashMap<(usize, usize), usize> = HashMap::new();
    let mut all = nodes.clone();
    let mut quads: Vec<[usize; 10]> = Vec::with_capacity(tets.len());
    for tet in &tets {
        let mut quad = [0usize; 10];
        quad[..4].copy_from_slice(tet);
        for (m, &(i, j)) in EDGES.iter().enumerate() {
            let (a, b) = (tet[i].min(tet[j]), tet[i].max(tet[j]));
            let id = *middle.entry((a, b)).or_insert_with(|| {
                let (p, q) = (nodes[a], nodes[b]);
                all.push([
                    0.5 * (p[0] + q[0]),
                    0.5 * (p[1] + q[1]),
                    0.5 * (p[2] + q[2]),
                ]);
                all.len() - 1
            });
            quad[4 + m] = id;
        }
        quads.push(quad);
    }
    let n = all.len();
    let mid_of = |a: usize, b: usize| middle.get(&(a.min(b), a.max(b))).copied();

    let mut held_dof = fixed;
    held_dof.resize(3 * n, false);
    for (tri, flags) in &held {
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            if let Some(mid) = mid_of(tri[i], tri[j]) {
                for (c, &on) in flags.iter().enumerate() {
                    if on {
                        held_dof[3 * mid + c] = true;
                    }
                }
            }
        }
    }
    let mut free_index = vec![usize::MAX; 3 * n];
    let mut free = 0;
    for (dof, is_held) in held_dof.iter().enumerate() {
        if !is_held {
            free_index[dof] = free;
            free += 1;
        }
    }
    if free == 0 {
        return Err(Error::Invalid(
            "Every node is held: nothing can move".into(),
        ));
    }

    let d = constitutive(material);
    let rule = gauss();
    let mut stiffness = Triplets::new(free);
    let mut force = vec![0.0; 3 * n];
    let mut volume = 0.0;
    let mut applied = [0.0; 3];
    let mut elements = Vec::with_capacity(tets.len());
    for (tet, quad) in tets.iter().zip(&quads) {
        let c = [nodes[tet[0]], nodes[tet[1]], nodes[tet[2]], nodes[tet[3]]];
        let Some((v, g)) = gradients(c) else {
            return Err(Error::Mesh("The mesh has a flat tetrahedron".into()));
        };
        volume += v;
        let dofs: Vec<usize> = quad
            .iter()
            .flat_map(|&nd| (0..3).map(move |k| 3 * nd + k))
            .collect();
        let mut ke = vec![[0.0; 30]; 30];
        for l in rule {
            let b = strain_matrix(&g, l);
            let mut db = [[0.0; 30]; 6];
            for i in 0..6 {
                for j in 0..30 {
                    db[i][j] = (0..6).map(|k| d[i][k] * b[k][j]).sum();
                }
            }
            for i in 0..30 {
                for j in 0..30 {
                    ke[i][j] += (0..6).map(|m| b[m][i] * db[m][j]).sum::<f64>() * v / 4.0;
                }
            }
        }
        for i in 0..30 {
            let row = free_index[dofs[i]];
            if row == usize::MAX {
                continue;
            }
            for j in 0..30 {
                let col = free_index[dofs[j]];
                if col != usize::MAX {
                    stiffness.add(row, col, ke[i][j]);
                }
            }
        }
        if gravity.iter().any(|&a| a != 0.0) {
            for k in 0..3 {
                let weight = material.density * gravity[k] * v;
                for (slot, &nd) in quad.iter().enumerate() {
                    let share = if slot < 4 { -1.0 / 20.0 } else { 1.0 / 5.0 };
                    force[3 * nd + k] += weight * share;
                }
                applied[k] += weight;
            }
        }
        elements.push((dofs, v, g));
    }

    for (tri, traction) in &tractions {
        let a = sub(all[tri[1]], all[tri[0]]);
        let b = sub(all[tri[2]], all[tri[0]]);
        let area = 0.5 * dot(cross(a, b), cross(a, b)).sqrt();
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let Some(mid) = mid_of(tri[i], tri[j]) else {
                return Err(Error::Mesh(
                    "A loaded triangle is not on the skin of the mesh".into(),
                ));
            };
            for k in 0..3 {
                force[3 * mid + k] += traction[k] * area / 3.0;
            }
        }
        for k in 0..3 {
            applied[k] += traction[k] * area;
        }
    }

    let rhs: Vec<f64> = (0..3 * n)
        .filter(|&dof| !held_dof[dof])
        .map(|dof| force[dof])
        .collect();
    let (x, convergence) = solve(&stiffness.to_csr(), &rhs, None, 1e-11, 60_000)?;
    let mut u = vec![0.0; 3 * n];
    for (dof, slot) in u.iter_mut().enumerate() {
        if !held_dof[dof] {
            *slot = x[free_index[dof]];
        }
    }
    if u.iter().any(|v| !v.is_finite()) {
        return Err(Error::Singular("The solution is not finite".into()));
    }

    // The stress at the centre of every element, and what the elements push on the held dofs.
    let mut stress = Vec::with_capacity(tets.len());
    let mut internal = vec![0.0; 3 * n];
    for (dofs, v, g) in &elements {
        let ue: Vec<f64> = dofs.iter().map(|&dof| u[dof]).collect();
        let at = |l: [f64; 4]| -> [f64; 6] {
            let b = strain_matrix(g, l);
            let strain: Vec<f64> = (0..6)
                .map(|i| (0..30).map(|j| b[i][j] * ue[j]).sum())
                .collect();
            let mut s = [0.0; 6];
            for i in 0..6 {
                s[i] = (0..6).map(|k| d[i][k] * strain[k]).sum();
            }
            s
        };
        for l in rule {
            let s = at(l);
            let b = strain_matrix(g, l);
            for (j, &dof) in dofs.iter().enumerate() {
                internal[dof] += (0..6).map(|i| b[i][j] * s[i]).sum::<f64>() * v / 4.0;
            }
        }
        stress.push(at([0.25; 4]));
    }
    let mut reactions = [0.0; 3];
    for dof in 0..3 * n {
        if held_dof[dof] {
            reactions[dof % 3] += internal[dof] - force[dof];
        }
    }
    let von: Vec<f64> = stress.iter().map(von_mises).collect();
    let displacement: Vec<[f64; 3]> = (0..corners)
        .map(|nd| [u[3 * nd], u[3 * nd + 1], u[3 * nd + 2]])
        .collect();
    let max_displacement = displacement
        .iter()
        .map(|d| dot(*d, *d).sqrt())
        .fold(0.0, f64::max);
    Ok(SolidSolution {
        max_von_mises: von.iter().cloned().fold(0.0, f64::max),
        max_displacement,
        nodes,
        tets,
        displacement,
        stress,
        von_mises: von,
        reactions,
        applied,
        volume,
        iterations: convergence.iterations,
        patches: Vec::new(),
        skin: Vec::new(),
    })
}
