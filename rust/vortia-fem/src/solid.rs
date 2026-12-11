// SPDX-License-Identifier: GPL-3.0-or-later
//! Three-dimensional linear elasticity on tetrahedra.
//!
//! A rectangular block is cut into linear (four-node, constant-strain) tetrahedra, six to each
//! brick cell, with the cells sharing their long diagonal so the mesh is conforming. Faces of the
//! block take supports (fully fixed, or a roller that only holds the normal direction, which is
//! how symmetry planes are modelled) and loads (a traction vector or a pressure). Gravity acts
//! along -z.
//!
//! The solution is checked against closed forms in the tests: a constant-strain element
//! reproduces uniform stress exactly, so a uniaxial bar must match `F/A` and `F·L/(E·A)` to
//! solver tolerance, and a cantilever must converge to the Euler–Bernoulli deflection as the mesh
//! is refined.

use std::collections::HashMap;

use crate::Error;
use crate::elasticity::Material;
use crate::sparse::{Triplets, solve};

/// The most tetrahedra a model may have.
pub const MAX_TETS: usize = 300_000;
/// The most tetrahedra a model of quadratic elements may have: each carries ten nodes.
pub const MAX_QUADRATIC_TETS: usize = 60_000;

/// The order of the elements: four nodes with a constant strain, or ten with a linear one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Linear,
    /// Ten-node tetrahedra ([`crate::tet10`]): no locking in bending.
    Quadratic,
}

impl Order {
    /// The most tetrahedra a model of this order may have.
    pub fn max_tets(self) -> usize {
        match self {
            Order::Linear => MAX_TETS,
            Order::Quadratic => MAX_QUADRATIC_TETS,
        }
    }
}
/// The most divisions along one side of the block.
pub const MAX_DIVISIONS: usize = 120;
/// Standard gravity in m/s².
pub const GRAVITY: f64 = 9.806_65;

/// One of the six faces of the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    XMin,
    XMax,
    YMin,
    YMax,
    ZMin,
    ZMax,
}

impl Face {
    /// The axis the face is perpendicular to (0 = x, 1 = y, 2 = z).
    pub fn axis(self) -> usize {
        match self {
            Face::XMin | Face::XMax => 0,
            Face::YMin | Face::YMax => 1,
            Face::ZMin | Face::ZMax => 2,
        }
    }

    /// Whether the face is at the far end of its axis.
    pub fn is_max(self) -> bool {
        matches!(self, Face::XMax | Face::YMax | Face::ZMax)
    }

    /// The outward unit normal.
    pub fn normal(self) -> [f64; 3] {
        let mut n = [0.0; 3];
        n[self.axis()] = if self.is_max() { 1.0 } else { -1.0 };
        n
    }
}

/// What a face does to the displacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// Nothing moves: all three components are zero.
    Fixed,
    /// The face slides in its plane and cannot move along its normal.
    Roller,
}

/// What a face pushes on the body with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Load {
    /// A force per area in Pa, in global axes.
    Traction([f64; 3]),
    /// A pressure in Pa, pushing into the body when positive.
    Pressure(f64),
}

/// A block of linear-elastic material, its supports and its loads.
#[derive(Clone, Debug, PartialEq)]
pub struct SolidModel {
    /// The block's sides along x, y and z in metres.
    pub size: [f64; 3],
    /// The cells along each side.
    pub divisions: [usize; 3],
    pub material: Material,
    pub supports: Vec<(Face, Support)>,
    pub loads: Vec<(Face, Load)>,
    /// Whether the body's own weight acts (along -z).
    pub gravity: bool,
}

/// What the solver found.
#[derive(Clone, Debug)]
pub struct SolidSolution {
    pub nodes: Vec<[f64; 3]>,
    pub tets: Vec<[usize; 4]>,
    /// The displacement of every node in metres.
    pub displacement: Vec<[f64; 3]>,
    /// The six stress components of every element in Pa: `[σx, σy, σz, τxy, τyz, τzx]`.
    pub stress: Vec<[f64; 6]>,
    /// The von Mises stress of every element in Pa.
    pub von_mises: Vec<f64>,
    pub max_von_mises: f64,
    /// The largest displacement magnitude in metres.
    pub max_displacement: f64,
    /// The force the supports exert on the body in N.
    pub reactions: [f64; 3],
    /// The force the loads (and gravity) put on the body in N.
    pub applied: [f64; 3],
    /// The body's volume in m³.
    pub volume: f64,
    pub iterations: usize,
    /// The names of the patches of the skin, when the solid has named ones (a drawn piece); empty
    /// for a block, whose patches are its six faces.
    pub patches: Vec<String>,
    /// For a solid with named patches: each triangle of the skin (corners as indices) and the
    /// index into `patches` it belongs to.
    pub skin: Vec<([usize; 3], usize)>,
}

/// Cuts the block into tetrahedra: nodes and elements.
fn mesh(size: [f64; 3], div: [usize; 3]) -> (Vec<[f64; 3]>, Vec<[usize; 4]>) {
    let [nx, ny, nz] = div;
    let id = |i: usize, j: usize, k: usize| i + (nx + 1) * (j + (ny + 1) * k);
    let mut nodes = Vec::with_capacity((nx + 1) * (ny + 1) * (nz + 1));
    for k in 0..=nz {
        for j in 0..=ny {
            for i in 0..=nx {
                nodes.push([
                    size[0] * i as f64 / nx as f64,
                    size[1] * j as f64 / ny as f64,
                    size[2] * k as f64 / nz as f64,
                ]);
            }
        }
    }
    // The six monotone paths from one corner of a cell to the opposite one (Kuhn's split).
    const PATHS: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut tets = Vec::with_capacity(6 * nx * ny * nz);
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                for path in PATHS {
                    let mut at = [i, j, k];
                    let mut tet = [id(at[0], at[1], at[2]); 4];
                    for (step, &axis) in path.iter().enumerate() {
                        at[axis] += 1;
                        tet[step + 1] = id(at[0], at[1], at[2]);
                    }
                    tets.push(tet);
                }
            }
        }
    }
    (nodes, tets)
}

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The volume and the gradients of the four shape functions of a tetrahedron, or `None` when it
/// is flat.
pub(crate) fn gradients(p: [[f64; 3]; 4]) -> Option<(f64, [[f64; 3]; 4])> {
    let e1 = sub(p[1], p[0]);
    let e2 = sub(p[2], p[0]);
    let e3 = sub(p[3], p[0]);
    let det = dot(e1, cross(e2, e3));
    if !det.is_finite() || det.abs() < 1e-300 {
        return None;
    }
    // The gradients of N1..N3 are the rows of the inverse of [e1 e2 e3] (columns).
    let g1 = cross(e2, e3).map(|v| v / det);
    let g2 = cross(e3, e1).map(|v| v / det);
    let g3 = cross(e1, e2).map(|v| v / det);
    let g0 = [
        -(g1[0] + g2[0] + g3[0]),
        -(g1[1] + g2[1] + g3[1]),
        -(g1[2] + g2[2] + g3[2]),
    ];
    Some((det.abs() / 6.0, [g0, g1, g2, g3]))
}

/// The strain-displacement matrix of one element (6 × 12).
fn strain_matrix(g: &[[f64; 3]; 4]) -> [[f64; 12]; 6] {
    let mut b = [[0.0; 12]; 6];
    for (i, &[a, bb, c]) in g.iter().enumerate() {
        let col = 3 * i;
        b[0][col] = a;
        b[1][col + 1] = bb;
        b[2][col + 2] = c;
        b[3][col] = bb;
        b[3][col + 1] = a;
        b[4][col + 1] = c;
        b[4][col + 2] = bb;
        b[5][col] = c;
        b[5][col + 2] = a;
    }
    b
}

/// The constitutive matrix (stress = D · strain, engineering shear strains).
pub(crate) fn constitutive(m: &Material) -> [[f64; 6]; 6] {
    let (e, v) = (m.young, m.poisson);
    let lambda = e * v / ((1.0 + v) * (1.0 - 2.0 * v));
    let mu = e / (2.0 * (1.0 + v));
    let mut d = [[0.0; 6]; 6];
    for (i, row) in d.iter_mut().enumerate() {
        match i {
            0..=2 => {
                for (j, v) in row.iter_mut().take(3).enumerate() {
                    *v = if i == j { lambda + 2.0 * mu } else { lambda };
                }
            }
            _ => row[i] = mu,
        }
    }
    d
}

pub(crate) fn von_mises(s: &[f64; 6]) -> f64 {
    (0.5 * ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2))
        + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5]))
        .sqrt()
}

fn validate(model: &SolidModel, order: Order) -> Result<(), Error> {
    if model.size.iter().any(|&s| !(s.is_finite() && s > 0.0)) {
        return Err(Error::Invalid(
            "Every side of the block must be positive".into(),
        ));
    }
    if model.divisions.iter().any(|&d| d == 0 || d > MAX_DIVISIONS) {
        return Err(Error::Invalid(format!(
            "The block needs between 1 and {MAX_DIVISIONS} divisions along each side"
        )));
    }
    let cells: usize = model.divisions.iter().product();
    if cells.saturating_mul(6) > order.max_tets() {
        return Err(Error::Invalid(format!(
            "The block would have {} tetrahedra; the most is {}",
            cells.saturating_mul(6),
            order.max_tets()
        )));
    }
    let m = &model.material;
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
    for (_, load) in &model.loads {
        let ok = match load {
            Load::Traction(t) => t.iter().all(|v| v.is_finite()),
            Load::Pressure(p) => p.is_finite(),
        };
        if !ok {
            return Err(Error::Invalid("A load is not a finite number".into()));
        }
    }
    if model.supports.is_empty() {
        return Err(Error::Singular(
            "The block is not held: give at least one face a support".into(),
        ));
    }
    Ok(())
}

/// What holds and loads a mesh.
pub(crate) struct Conditions {
    /// A flag per degree of freedom (three per node): held.
    pub fixed: Vec<bool>,
    /// The skin triangles a support holds, with the degrees of freedom it holds.
    pub held: Vec<([usize; 3], [bool; 3])>,
    /// Each skin triangle that is loaded, with the force per area on it.
    pub tractions: Vec<([usize; 3], [f64; 3])>,
    /// The acceleration in m/s² along x, y and z.
    pub gravity: [f64; 3],
}

/// Solves the model with linear elements.
pub fn solve_solid(model: &SolidModel) -> Result<SolidSolution, Error> {
    solve_solid_with(model, Order::Linear)
}

/// Solves the model with elements of the given order.
pub fn solve_solid_with(model: &SolidModel, order: Order) -> Result<SolidSolution, Error> {
    validate(model, order)?;
    let (nodes, tets) = mesh(model.size, model.divisions);
    let n = nodes.len();
    let tolerance = 1e-9 * model.size.iter().cloned().fold(0.0, f64::max);
    let on_face = |node: usize, face: Face| {
        nodes.get(node).is_some_and(|p| {
            let at = if face.is_max() {
                model.size[face.axis()]
            } else {
                0.0
            };
            (p[face.axis()] - at).abs() <= tolerance
        })
    };

    // Which degrees of freedom are held.
    let mut fixed = vec![false; 3 * n];
    let mut held: Vec<([usize; 3], [bool; 3])> = Vec::new();
    let skin = boundary_triangles(&tets);
    for &(face, support) in &model.supports {
        for node in 0..n {
            if !on_face(node, face) {
                continue;
            }
            match support {
                Support::Fixed => (0..3).for_each(|c| fixed[3 * node + c] = true),
                Support::Roller => fixed[3 * node + face.axis()] = true,
            }
        }
        let mut flags = [false; 3];
        match support {
            Support::Fixed => flags = [true; 3],
            Support::Roller => flags[face.axis()] = true,
        }
        held.extend(
            skin.iter()
                .filter(|tri| tri.iter().all(|&nd| on_face(nd, face)))
                .map(|&tri| (tri, flags)),
        );
    }
    // Loads on the faces: each boundary triangle on the face shares its force among its nodes.
    let mut tractions = Vec::new();
    for &(face, load) in &model.loads {
        let traction = match load {
            Load::Traction(t) => t,
            Load::Pressure(p) => face.normal().map(|n| -p * n),
        };
        for &tri in &skin {
            if tri.iter().all(|&nd| on_face(nd, face)) {
                tractions.push((tri, traction));
            }
        }
    }
    assemble(
        order,
        nodes,
        tets,
        &model.material,
        Conditions {
            fixed,
            held,
            tractions,
            gravity: if model.gravity {
                [0.0, 0.0, -GRAVITY]
            } else {
                [0.0; 3]
            },
        },
    )
}

/// The triangles that belong to a single tetrahedron: the skin of the mesh.
pub(crate) fn boundary_triangles(tets: &[[usize; 4]]) -> Vec<[usize; 3]> {
    let mut faces: HashMap<[usize; 3], (usize, [usize; 3])> = HashMap::new();
    for tet in tets {
        for skip in 0..4 {
            let mut tri = [0usize; 3];
            let mut at = 0;
            for (i, &nd) in tet.iter().enumerate() {
                if i != skip {
                    tri[at] = nd;
                    at += 1;
                }
            }
            let mut key = tri;
            key.sort_unstable();
            let entry = faces.entry(key).or_insert((0, tri));
            entry.0 += 1;
        }
    }
    let mut skin: Vec<[usize; 3]> = faces
        .into_values()
        .filter(|(count, _)| *count == 1)
        .map(|(_, tri)| tri)
        .collect();
    skin.sort_unstable();
    skin
}

/// Assembles and solves a tetrahedral mesh: `fixed` holds a flag per degree of freedom (three per
/// node), every `(triangle, traction)` spreads `traction × area` over the triangle's nodes, and
/// `gravity` is the acceleration in m/s² along x, y and z.
///
/// `held` lists the skin triangles a support holds with the degrees of freedom it holds, which the
/// quadratic elements need to hold the nodes in the middle of their edges.
pub(crate) fn assemble(
    order: Order,
    nodes: Vec<[f64; 3]>,
    tets: Vec<[usize; 4]>,
    material: &Material,
    conditions: Conditions,
) -> Result<SolidSolution, Error> {
    if order == Order::Quadratic {
        return crate::tet10::assemble10(nodes, tets, material, conditions);
    }
    let Conditions {
        fixed,
        held: _,
        tractions,
        gravity,
    } = conditions;
    let tractions = &tractions[..];
    let n = nodes.len();
    let mut free_index = vec![usize::MAX; 3 * n];
    let mut free = 0;
    for (dof, held) in fixed.iter().enumerate() {
        if !held {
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
    let mut stiffness = Triplets::new(free);
    let mut force = vec![0.0; 3 * n];
    let mut elements = Vec::with_capacity(tets.len());
    let mut volume = 0.0;
    let mut applied = [0.0; 3];
    for tet in &tets {
        let corners = [nodes[tet[0]], nodes[tet[1]], nodes[tet[2]], nodes[tet[3]]];
        let Some((v, g)) = gradients(corners) else {
            return Err(Error::Mesh("The mesh has a flat tetrahedron".into()));
        };
        volume += v;
        let b = strain_matrix(&g);
        // D·B once, then Bᵀ·(D·B)·V.
        let mut db = [[0.0; 12]; 6];
        for i in 0..6 {
            for j in 0..12 {
                db[i][j] = (0..6).map(|k| d[i][k] * b[k][j]).sum();
            }
        }
        let dofs: Vec<usize> = tet
            .iter()
            .flat_map(|&nd| (0..3).map(move |c| 3 * nd + c))
            .collect();
        for i in 0..12 {
            let row = free_index[dofs[i]];
            if row == usize::MAX {
                continue;
            }
            for j in 0..12 {
                let col = free_index[dofs[j]];
                if col == usize::MAX {
                    continue;
                }
                let k: f64 = (0..6).map(|m| b[m][i] * db[m][j]).sum::<f64>() * v;
                stiffness.add(row, col, k);
            }
        }
        if gravity.iter().any(|&g| g != 0.0) {
            for c in 0..3 {
                let weight = material.density * gravity[c] * v;
                for &nd in tet {
                    force[3 * nd + c] += weight / 4.0;
                }
                applied[c] += weight;
            }
        }
        elements.push((dofs, v, b));
    }

    for (tri, traction) in tractions {
        let a = sub(nodes[tri[1]], nodes[tri[0]]);
        let b = sub(nodes[tri[2]], nodes[tri[0]]);
        let area = 0.5 * dot(cross(a, b), cross(a, b)).sqrt();
        for &nd in tri {
            for c in 0..3 {
                force[3 * nd + c] += traction[c] * area / 3.0;
            }
        }
        for c in 0..3 {
            applied[c] += traction[c] * area;
        }
    }

    let rhs: Vec<f64> = (0..3 * n)
        .filter(|&dof| !fixed[dof])
        .map(|dof| force[dof])
        .collect();
    let (x, convergence) = solve(&stiffness.to_csr(), &rhs, None, 1e-11, 40_000)?;
    let mut u = vec![0.0; 3 * n];
    for (dof, slot) in u.iter_mut().enumerate() {
        if !fixed[dof] {
            *slot = x[free_index[dof]];
        }
    }
    if u.iter().any(|v| !v.is_finite()) {
        return Err(Error::Singular("The solution is not finite".into()));
    }

    // Stress in every element, and the force the elements put on the held degrees of freedom.
    let mut stress = Vec::with_capacity(tets.len());
    let mut internal = vec![0.0; 3 * n];
    for (dofs, v, b) in &elements {
        let ue: Vec<f64> = dofs.iter().map(|&dof| u[dof]).collect();
        let strain: Vec<f64> = (0..6)
            .map(|i| (0..12).map(|j| b[i][j] * ue[j]).sum())
            .collect();
        let mut s = [0.0; 6];
        for i in 0..6 {
            s[i] = (0..6).map(|k| d[i][k] * strain[k]).sum();
        }
        for (j, &dof) in dofs.iter().enumerate() {
            internal[dof] += (0..6).map(|i| b[i][j] * s[i]).sum::<f64>() * v;
        }
        stress.push(s);
    }
    let mut reactions = [0.0; 3];
    for dof in 0..3 * n {
        if fixed[dof] {
            reactions[dof % 3] += internal[dof] - force[dof];
        }
    }
    let von: Vec<f64> = stress.iter().map(von_mises).collect();
    let displacement: Vec<[f64; 3]> = (0..n)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(divisions: [usize; 3]) -> SolidModel {
        SolidModel {
            size: [1.0, 0.1, 0.1],
            divisions,
            material: Material::STEEL,
            supports: vec![
                (Face::XMin, Support::Roller),
                (Face::YMin, Support::Roller),
                (Face::ZMin, Support::Roller),
            ],
            loads: vec![(Face::XMax, Load::Traction([100e6, 0.0, 0.0]))],
            gravity: false,
        }
    }

    #[test]
    fn the_mesh_fills_the_block_exactly() {
        let (nodes, tets) = mesh([2.0, 3.0, 4.0], [3, 2, 4]);
        assert_eq!(tets.len(), 6 * 3 * 2 * 4);
        let volume: f64 = tets
            .iter()
            .map(|t| {
                gradients([nodes[t[0]], nodes[t[1]], nodes[t[2]], nodes[t[3]]])
                    .map_or(0.0, |(v, _)| v)
            })
            .sum();
        assert!((volume - 24.0).abs() < 1e-9, "volume {volume}");
    }

    #[test]
    fn a_uniaxial_bar_matches_the_closed_form() {
        // σ = F/A and δ = σ·L/E; ν·σ/E of lateral contraction. Constant-strain elements
        // reproduce a uniform state exactly, so this holds to solver tolerance on any mesh.
        let sol = solve_solid(&bar([4, 1, 1])).expect("solves");
        let (sigma, e, nu) = (100e6, 210e9, 0.30);
        for s in &sol.stress {
            assert!((s[0] - sigma).abs() < 1e-6 * sigma, "σx {}", s[0]);
            assert!(s[1].abs() < 1e-6 * sigma && s[2].abs() < 1e-6 * sigma);
        }
        let tip = sol
            .nodes
            .iter()
            .zip(&sol.displacement)
            .filter(|(p, _)| (p[0] - 1.0).abs() < 1e-12)
            .map(|(_, d)| *d)
            .collect::<Vec<_>>();
        for d in tip {
            assert!((d[0] - sigma / e).abs() < 1e-6 * sigma / e, "δ {}", d[0]);
        }
        let widest = sol
            .nodes
            .iter()
            .zip(&sol.displacement)
            .filter(|(p, _)| (p[1] - 0.1).abs() < 1e-12)
            .map(|(_, d)| d[1])
            .fold(0.0, |a: f64, b| if b.abs() > a.abs() { b } else { a });
        assert!((widest + nu * sigma / e * 0.1).abs() < 1e-6 * nu * sigma / e * 0.1);
        assert!((sol.max_von_mises - sigma).abs() < 1e-6 * sigma);
    }

    #[test]
    fn the_supports_balance_the_loads() {
        let sol = solve_solid(&bar([3, 2, 2])).expect("solves");
        for c in 0..3 {
            assert!(
                (sol.reactions[c] + sol.applied[c]).abs() < 1e-6 * sol.applied[0].abs(),
                "component {c}: {:?} against {:?}",
                sol.reactions,
                sol.applied
            );
        }
        assert!((sol.applied[0] - 100e6 * 0.1 * 0.1).abs() < 1e-3);
    }

    #[test]
    fn a_pressure_is_a_traction_into_the_body() {
        let mut pushed = bar([2, 1, 1]);
        pushed.loads = vec![(Face::XMax, Load::Pressure(100e6))];
        let a = solve_solid(&pushed).expect("solves");
        let mut pulled = bar([2, 1, 1]);
        pulled.loads = vec![(Face::XMax, Load::Traction([-100e6, 0.0, 0.0]))];
        let b = solve_solid(&pulled).expect("solves");
        assert!((a.max_displacement - b.max_displacement).abs() < 1e-12);
        assert!(a.stress[0][0] < 0.0, "pushed in: compression");
    }

    #[test]
    fn a_hanging_column_carries_its_own_weight() {
        let mut column = bar([1, 1, 6]);
        column.size = [0.1, 0.1, 2.0];
        column.supports = vec![(Face::ZMax, Support::Fixed)];
        column.loads = Vec::new();
        column.gravity = true;
        let sol = solve_solid(&column).expect("solves");
        let weight = 7850.0 * GRAVITY * 0.1 * 0.1 * 2.0;
        assert!((sol.applied[2] + weight).abs() < 1e-9 * weight);
        assert!((sol.reactions[2] - weight).abs() < 1e-6 * weight);
        // Each element holds what hangs below it, more at the top than at the bottom.
        let (top, bottom) = sol.tets.iter().zip(&sol.stress).fold(
            ((f64::MIN, 0.0), (f64::MAX, 0.0)),
            |(t, b), (tet, s)| {
                let z = tet.iter().map(|&n| sol.nodes[n][2]).sum::<f64>() / 4.0;
                (
                    if z > t.0 { (z, s[2]) } else { t },
                    if z < b.0 { (z, s[2]) } else { b },
                )
            },
        );
        assert!(
            top.1 > bottom.1,
            "σz at the top {} vs bottom {}",
            top.1,
            bottom.1
        );
    }

    #[test]
    fn a_cantilever_converges_to_the_beam_theory_deflection() {
        // P·L³/(3·E·I) for a square section; linear tetrahedra are stiff, so the answer
        // approaches it from below as the mesh is refined (0.81 of it at 48 × 4 × 4 cells).
        let (length, side, p) = (1.0_f64, 0.1_f64, 1000.0_f64);
        let reference = p * length.powi(3) / (3.0 * 210e9 * side.powi(4) / 12.0);
        let mut previous = 0.0;
        for divisions in [[12, 1, 1], [24, 2, 2], [36, 3, 3], [48, 4, 4]] {
            let model = SolidModel {
                size: [length, side, side],
                divisions,
                material: Material::STEEL,
                supports: vec![(Face::XMin, Support::Fixed)],
                loads: vec![(Face::XMax, Load::Traction([0.0, 0.0, -p / (side * side)]))],
                gravity: false,
            };
            let sol = solve_solid(&model).expect("solves");
            let tip = sol
                .nodes
                .iter()
                .zip(&sol.displacement)
                .filter(|(q, _)| (q[0] - length).abs() < 1e-12)
                .map(|(_, d)| -d[2])
                .sum::<f64>()
                / sol
                    .nodes
                    .iter()
                    .filter(|q| (q[0] - length).abs() < 1e-12)
                    .count() as f64;
            assert!(
                tip < reference * 1.05,
                "{divisions:?}: {tip} against {reference}"
            );
            assert!(
                tip > previous,
                "{divisions:?}: {tip} did not grow over {previous}"
            );
            previous = tip;
        }
        assert!(
            previous > 0.78 * reference,
            "finest mesh {previous} against {reference}"
        );
    }

    fn tip_deflection(sol: &SolidSolution, length: f64) -> f64 {
        let at: Vec<f64> = sol
            .nodes
            .iter()
            .zip(&sol.displacement)
            .filter(|(q, _)| (q[0] - length).abs() < 1e-12)
            .map(|(_, d)| -d[2])
            .collect();
        at.iter().sum::<f64>() / at.len() as f64
    }

    #[test]
    fn quadratic_elements_reproduce_a_uniaxial_bar() {
        // A quadratic field contains the uniform strain, so the bar is exact on any mesh.
        let sol = solve_solid_with(&bar([2, 1, 1]), Order::Quadratic).expect("solves");
        let (sigma, e) = (100e6, 210e9);
        for s in &sol.stress {
            assert!((s[0] - sigma).abs() < 1e-6 * sigma, "σx {}", s[0]);
            assert!(s[1].abs() < 1e-6 * sigma && s[2].abs() < 1e-6 * sigma);
        }
        let tip = sol
            .nodes
            .iter()
            .zip(&sol.displacement)
            .filter(|(p, _)| (p[0] - 1.0).abs() < 1e-12)
            .map(|(_, d)| d[0])
            .fold(0.0, f64::max);
        assert!((tip - sigma / e).abs() < 1e-6 * sigma / e, "δ {tip}");
        for c in 0..3 {
            assert!(
                (sol.reactions[c] + sol.applied[c]).abs() < 1e-6 * sol.applied[0].abs(),
                "component {c}: {:?} against {:?}",
                sol.reactions,
                sol.applied
            );
        }
    }

    #[test]
    fn a_quadratic_cantilever_is_within_a_few_percent_of_beam_theory() {
        // The linear mesh of 12 × 1 × 1 cells reaches a fraction of this; ten-node elements
        // do not lock. Beam theory ignores the shear deflection (0.8 % here) and the clamp's
        // restraint of the section, so the answer sits a little above it.
        let (length, side, p) = (1.0_f64, 0.1_f64, 1000.0_f64);
        let reference = p * length.powi(3) / (3.0 * 210e9 * side.powi(4) / 12.0);
        let model = SolidModel {
            size: [length, side, side],
            divisions: [10, 1, 1],
            material: Material::STEEL,
            supports: vec![(Face::XMin, Support::Fixed)],
            loads: vec![(Face::XMax, Load::Traction([0.0, 0.0, -p / (side * side)]))],
            gravity: false,
        };
        let linear = solve_solid(&model).expect("solves");
        let quadratic = solve_solid_with(&model, Order::Quadratic).expect("solves");
        let (lin, quad) = (
            tip_deflection(&linear, length) / reference,
            tip_deflection(&quadratic, length) / reference,
        );
        assert!(lin < 0.5, "linear {lin}");
        assert!(quad > 0.97 && quad < 1.06, "quadratic {quad}");
        for c in 0..3 {
            assert!(
                (quadratic.reactions[c] + quadratic.applied[c]).abs() < 1e-6 * p,
                "{:?} against {:?}",
                quadratic.reactions,
                quadratic.applied
            );
        }
    }

    #[test]
    fn a_quadratic_hanging_column_carries_exactly_its_weight() {
        let mut column = bar([1, 1, 3]);
        column.size = [0.1, 0.1, 2.0];
        column.supports = vec![(Face::ZMax, Support::Fixed)];
        column.loads = Vec::new();
        column.gravity = true;
        let sol = solve_solid_with(&column, Order::Quadratic).expect("solves");
        let weight = 7850.0 * GRAVITY * 0.1 * 0.1 * 2.0;
        assert!((sol.applied[2] + weight).abs() < 1e-9 * weight);
        assert!((sol.reactions[2] - weight).abs() < 1e-6 * weight);
        // The stress at the top is the whole weight over the section: a quadratic field holds it.
        let top = sol
            .tets
            .iter()
            .zip(&sol.stress)
            .filter(|(t, _)| t.iter().all(|&n| sol.nodes[n][2] > 1.3))
            .map(|(_, s)| s[2])
            .fold(0.0, f64::max);
        let expected = 7850.0 * GRAVITY * 2.0;
        assert!(top > 0.7 * expected && top < 1.01 * expected, "σz {top}");
    }

    #[test]
    fn the_quadratic_limit_is_lower_than_the_linear_one() {
        let mut m = bar([2, 1, 1]);
        m.divisions = [30, 20, 20];
        assert!(m.divisions.iter().product::<usize>() * 6 < MAX_TETS);
        assert!(matches!(
            solve_solid_with(&m, Order::Quadratic),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn a_bad_model_says_what_is_wrong() {
        let mut m = bar([2, 1, 1]);
        m.supports.clear();
        assert!(matches!(solve_solid(&m), Err(Error::Singular(_))));
        let mut m = bar([2, 1, 1]);
        m.material.poisson = 0.5;
        assert!(matches!(solve_solid(&m), Err(Error::Invalid(_))));
        let mut m = bar([2, 1, 1]);
        m.divisions = [0, 1, 1];
        assert!(matches!(solve_solid(&m), Err(Error::Invalid(_))));
        let mut m = bar([2, 1, 1]);
        m.divisions = [MAX_DIVISIONS, MAX_DIVISIONS, MAX_DIVISIONS];
        assert!(matches!(solve_solid(&m), Err(Error::Invalid(_))));
        let mut m = bar([2, 1, 1]);
        m.loads = vec![(Face::XMax, Load::Pressure(f64::NAN))];
        assert!(matches!(solve_solid(&m), Err(Error::Invalid(_))));
    }
}
