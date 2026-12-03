// SPDX-License-Identifier: GPL-3.0-or-later
//! Plane elasticity by linear triangles (constant-strain triangles).
//!
//! The model is a region of the plane with a thickness, one linear-elastic material, either
//! plane stress (a thin plate, `σzz = 0`) or plane strain (a long body held between walls,
//! `εzz = 0`), an optional gravity field and a condition on each named boundary line: free, a
//! support that holds one or both displacements, a traction or a pressure. Solving `K u = f`
//! gives the displacements; the stress is constant in each triangle and is smoothed to the
//! points for drawing.
//!
//! Units are SI: metres, pascals, newtons (loads per unit area on a line are N/m², the line
//! carrying them being as deep as the plate is thick).

use std::collections::HashMap;

use vortia_mesh::tri2d::{self, Extrusion, Options, Region};

use crate::sparse::{self, Triplets};
use crate::{Error, MAX_TRIANGLES};

/// Which of the two plane idealisations the body is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A thin plate loaded in its plane: the stress through the thickness is zero.
    PlaneStress,
    /// A long body whose ends are held: the strain along its length is zero.
    PlaneStrain,
}

/// A linear-elastic material: Young's modulus in Pa, Poisson's ratio and density in kg/m³.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub young: f64,
    pub poisson: f64,
    pub density: f64,
}

impl Material {
    pub const STEEL: Material = Material {
        young: 210e9,
        poisson: 0.30,
        density: 7850.0,
    };
    pub const ALUMINIUM: Material = Material {
        young: 70e9,
        poisson: 0.33,
        density: 2700.0,
    };
    pub const TITANIUM: Material = Material {
        young: 110e9,
        poisson: 0.34,
        density: 4500.0,
    };
    pub const CONCRETE: Material = Material {
        young: 30e9,
        poisson: 0.20,
        density: 2400.0,
    };
    pub const WOOD: Material = Material {
        young: 11e9,
        poisson: 0.35,
        density: 600.0,
    };

    /// The constitutive matrix `D` (stress = D · strain, engineering shear strain).
    pub fn matrix(&self, kind: Kind) -> [[f64; 3]; 3] {
        let (e, v) = (self.young, self.poisson);
        match kind {
            Kind::PlaneStress => {
                let c = e / (1.0 - v * v);
                [
                    [c, c * v, 0.0],
                    [c * v, c, 0.0],
                    [0.0, 0.0, c * (1.0 - v) / 2.0],
                ]
            }
            Kind::PlaneStrain => {
                let c = e / ((1.0 + v) * (1.0 - 2.0 * v));
                [
                    [c * (1.0 - v), c * v, 0.0],
                    [c * v, c * (1.0 - v), 0.0],
                    [0.0, 0.0, c * (1.0 - 2.0 * v) / 2.0],
                ]
            }
        }
    }
}

/// What a boundary line does to the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Condition {
    /// Nothing holds or loads it (the default).
    Free,
    /// A support: each component is held at the value given (zero for a wall), or left free
    /// (`None`), so a roller is `ux: Some(0.0), uy: None`.
    Support { ux: Option<f64>, uy: Option<f64> },
    /// A traction on the line, in N/m² along x and y.
    Traction { tx: f64, ty: f64 },
    /// A pressure in N/m² pressing into the body, normal to the line (negative pulls).
    Pressure(f64),
}

impl Condition {
    /// A wall: both displacements held at zero.
    pub const FIXED: Condition = Condition::Support {
        ux: Some(0.0),
        uy: Some(0.0),
    };
}

/// A plane-elasticity problem.
#[derive(Clone, Debug, PartialEq)]
pub struct ElasticModel {
    pub region: Region,
    /// The size of the triangles along the boundary, in metres.
    pub size: f64,
    /// The depth of the body in metres.
    pub thickness: f64,
    pub kind: Kind,
    pub material: Material,
    /// Gravity in m/s² along x and y (zero for none).
    pub gravity: [f64; 2],
    /// A condition per boundary-line name; a name not listed is free.
    pub conditions: Vec<(String, Condition)>,
}

/// The force a boundary line exerts on the body to hold it, in newtons.
#[derive(Clone, Debug, PartialEq)]
pub struct LineReaction {
    pub name: String,
    pub force: [f64; 2],
}

/// The result: the mesh, the displacements and the stresses.
#[derive(Clone, Debug, PartialEq)]
pub struct ElasticSolution {
    pub points: Vec<[f64; 2]>,
    pub triangles: Vec<[usize; 3]>,
    /// The displacement of each point in metres.
    pub displacement: Vec<[f64; 2]>,
    /// `[σxx, σyy, τxy]` in each triangle, in Pa.
    pub stress: Vec<[f64; 3]>,
    /// The von Mises equivalent stress in each triangle, in Pa.
    pub von_mises: Vec<f64>,
    /// The principal stresses `[σ1, σ2]` (σ1 ≥ σ2) in each triangle, in Pa.
    pub principal: Vec<[f64; 2]>,
    /// The von Mises stress smoothed to the points (area-weighted), in Pa.
    pub nodal_von_mises: Vec<f64>,
    /// The largest displacement magnitude, in metres.
    pub max_displacement: f64,
    /// The largest von Mises stress of any triangle, in Pa.
    pub max_von_mises: f64,
    /// The largest and smallest principal stress of any triangle, in Pa.
    pub max_principal: f64,
    pub min_principal: f64,
    /// What each supported line holds, and whether the forces add up.
    pub reactions: Vec<LineReaction>,
    /// The applied loads plus the reactions, in newtons: zero when the body is in equilibrium.
    pub imbalance: [f64; 2],
    /// The sum of the applied loads' magnitudes, to read the imbalance against.
    pub load_scale: f64,
    pub iterations: usize,
}

impl ElasticSolution {
    /// The displacement at a point of the body (linear inside each triangle), or `None`
    /// outside.
    pub fn displacement_at(&self, x: f64, y: f64) -> Option<[f64; 2]> {
        for tri in &self.triangles {
            let p = |k: usize| self.points.get(*tri.get(k)?).copied();
            let (a, b, c) = (p(0)?, p(1)?, p(2)?);
            let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            if det == 0.0 {
                continue;
            }
            let l1 = ((x - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (y - a[1])) / det;
            let l2 = ((b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])) / det;
            let l0 = 1.0 - l1 - l2;
            let eps = -1e-9;
            if l0 >= eps && l1 >= eps && l2 >= eps {
                let u = |k: usize| self.displacement.get(*tri.get(k)?).copied();
                let (ua, ub, uc) = (u(0)?, u(1)?, u(2)?);
                return Some([
                    l0 * ua[0] + l1 * ub[0] + l2 * uc[0],
                    l0 * ua[1] + l1 * ub[1] + l2 * uc[1],
                ]);
            }
        }
        None
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn finite(name: &str, v: f64) -> Result<(), Error> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(invalid(format!("{name} must be a finite number, got {v}")))
    }
}

fn positive(name: &str, v: f64) -> Result<(), Error> {
    if v.is_finite() && v > 0.0 {
        Ok(())
    } else {
        Err(invalid(format!(
            "{name} must be a positive number, got {v}"
        )))
    }
}

fn validate(model: &ElasticModel) -> Result<(), Error> {
    positive("cell size", model.size)?;
    positive("thickness", model.thickness)?;
    positive("Young's modulus", model.material.young)?;
    let v = model.material.poisson;
    let limit = match model.kind {
        Kind::PlaneStress => 0.5,
        Kind::PlaneStrain => 0.499,
    };
    if !(v.is_finite() && (-0.99..=limit).contains(&v)) {
        return Err(invalid(format!(
            "Poisson's ratio is between -0.99 and {limit}, not {v}"
        )));
    }
    finite("density", model.material.density)?;
    for g in model.gravity {
        finite("gravity", g)?;
    }
    for (_, c) in &model.conditions {
        match *c {
            Condition::Free => {}
            Condition::Support { ux, uy } => {
                for u in [ux, uy].into_iter().flatten() {
                    finite("support displacement", u)?;
                }
            }
            Condition::Traction { tx, ty } => {
                finite("traction", tx)?;
                finite("traction", ty)?;
            }
            Condition::Pressure(p) => finite("pressure", p)?,
        }
    }
    Ok(())
}

/// The gradient basis of a triangle: `(b, c, area)` with `N_i = (a_i + b_i x + c_i y)/(2A)`.
fn basis(p: [[f64; 2]; 3]) -> Option<([f64; 3], [f64; 3], f64)> {
    let [p0, p1, p2] = p;
    let b = [p1[1] - p2[1], p2[1] - p0[1], p0[1] - p1[1]];
    let c = [p2[0] - p1[0], p0[0] - p2[0], p1[0] - p0[0]];
    let area = 0.5 * (b[0] * c[1] - b[1] * c[0]);
    (area.is_finite() && area > 1e-300).then_some((b, c, area))
}

/// The strain-displacement matrix of a triangle, 3 × 6.
fn strain_matrix(b: [f64; 3], c: [f64; 3], area: f64) -> [[f64; 6]; 3] {
    let k = 1.0 / (2.0 * area);
    let mut m = [[0.0; 6]; 3];
    for i in 0..3 {
        let (bi, ci) = (
            b.get(i).copied().unwrap_or(0.0),
            c.get(i).copied().unwrap_or(0.0),
        );
        if let Some(row) = m.get_mut(0) {
            row[2 * i] = k * bi;
        }
        if let Some(row) = m.get_mut(1) {
            row[2 * i + 1] = k * ci;
        }
        if let Some(row) = m.get_mut(2) {
            row[2 * i] = k * ci;
            row[2 * i + 1] = k * bi;
        }
    }
    m
}

/// `D · B`, 3 × 6.
fn d_times_b(d: &[[f64; 3]; 3], bm: &[[f64; 6]; 3]) -> [[f64; 6]; 3] {
    let mut out = [[0.0; 6]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            *slot = (0..3)
                .map(|k| {
                    d.get(i).and_then(|r| r.get(k)).copied().unwrap_or(0.0)
                        * bm.get(k).and_then(|r| r.get(j)).copied().unwrap_or(0.0)
                })
                .sum();
        }
    }
    out
}

/// The principal stresses and the von Mises stress from a state `[σxx, σyy, τxy]`.
pub fn invariants(s: [f64; 3], kind: Kind, poisson: f64) -> ([f64; 2], f64) {
    let [sx, sy, txy] = s;
    let mean = 0.5 * (sx + sy);
    let radius = (0.25 * (sx - sy) * (sx - sy) + txy * txy).sqrt();
    let principal = [mean + radius, mean - radius];
    let sz = match kind {
        Kind::PlaneStress => 0.0,
        Kind::PlaneStrain => poisson * (sx + sy),
    };
    let vm = (0.5 * ((sx - sy).powi(2) + (sy - sz).powi(2) + (sz - sx).powi(2)) + 3.0 * txy * txy)
        .sqrt();
    (principal, vm)
}

/// Solves the model.
pub fn solve_elastic(model: &ElasticModel) -> Result<ElasticSolution, Error> {
    validate(model)?;
    let mesh = tri2d::triangulate(
        &model.region,
        &Options::new(model.size, Extrusion::Planar { thickness: 1.0 }),
    )?;
    if mesh.triangles.len() > MAX_TRIANGLES {
        return Err(invalid(format!(
            "The mesh would have {} triangles, more than the {MAX_TRIANGLES} allowed: make the size larger",
            mesh.triangles.len()
        )));
    }
    let known: HashMap<&str, usize> = mesh
        .patches
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    let mut by_patch: Vec<Condition> = vec![Condition::Free; mesh.patches.len()];
    for (name, condition) in &model.conditions {
        let Some(&i) = known.get(name.as_str()) else {
            return Err(invalid(format!(
                "There is no boundary line called '{name}'"
            )));
        };
        if let Some(slot) = by_patch.get_mut(i) {
            *slot = *condition;
        }
    }
    let n = mesh.points.len();
    let dofs = 2 * n;
    let t = model.thickness;
    let d = model.material.matrix(model.kind);
    let gravity_load = [
        model.material.density * model.gravity[0],
        model.material.density * model.gravity[1],
    ];

    let mut stiffness = Triplets::new(dofs);
    let mut load = vec![0.0; dofs];
    let mut recipes: Vec<([usize; 3], [[f64; 6]; 3], f64)> =
        Vec::with_capacity(mesh.triangles.len());
    for tri in &mesh.triangles {
        let p = [0, 1, 2].map(|i| {
            tri.get(i)
                .and_then(|&v| mesh.points.get(v))
                .copied()
                .unwrap_or([0.0, 0.0])
        });
        let (b, c, area) = basis(p)
            .ok_or_else(|| Error::Mesh("The mesher made a triangle with no area".into()))?;
        let bm = strain_matrix(b, c, area);
        let db = d_times_b(&d, &bm);
        let nodes = [0, 1, 2].map(|i| tri.get(i).copied().unwrap_or(0));
        for i in 0..6 {
            let gi = 2 * nodes.get(i / 2).copied().unwrap_or(0) + i % 2;
            for j in 0..6 {
                let gj = 2 * nodes.get(j / 2).copied().unwrap_or(0) + j % 2;
                let ke: f64 = (0..3)
                    .map(|k| {
                        bm.get(k).and_then(|r| r.get(i)).copied().unwrap_or(0.0)
                            * db.get(k).and_then(|r| r.get(j)).copied().unwrap_or(0.0)
                    })
                    .sum::<f64>()
                    * t
                    * area;
                stiffness.add(gi, gj, ke);
            }
        }
        for &node in &nodes {
            for (axis, g) in gravity_load.iter().enumerate() {
                if let Some(l) = load.get_mut(2 * node + axis) {
                    *l += g * t * area / 3.0;
                }
            }
        }
        recipes.push((nodes, db, area));
    }

    // The side of each boundary edge the body is on, to point its normal outwards.
    let mut third: HashMap<(usize, usize), usize> = HashMap::new();
    for tri in &mesh.triangles {
        let v = |k: usize| tri.get(k).copied().unwrap_or(0);
        for (a, b, c) in [(v(0), v(1), v(2)), (v(1), v(2), v(0)), (v(2), v(0), v(1))] {
            third.insert((a.min(b), a.max(b)), c);
        }
    }

    let mut fixed: Vec<Option<f64>> = vec![None; dofs];
    for &(a, b, patch) in &mesh.edges {
        let (Some(&pa), Some(&pb)) = (mesh.points.get(a), mesh.points.get(b)) else {
            continue;
        };
        let (dx, dy) = (pb[0] - pa[0], pb[1] - pa[1]);
        let length = dx.hypot(dy);
        let traction = match by_patch.get(patch).copied().unwrap_or(Condition::Free) {
            Condition::Free => None,
            Condition::Support { ux, uy } => {
                for v in [a, b] {
                    for (axis, value) in [ux, uy].into_iter().enumerate() {
                        if let (Some(value), Some(slot)) = (value, fixed.get_mut(2 * v + axis)) {
                            *slot = Some(value);
                        }
                    }
                }
                None
            }
            Condition::Traction { tx, ty } => Some([tx, ty]),
            Condition::Pressure(p) => {
                let inside = third
                    .get(&(a.min(b), a.max(b)))
                    .and_then(|&c| mesh.points.get(c))
                    .copied()
                    .unwrap_or(pa);
                let mut normal = [dy / length, -dx / length];
                if normal[0] * (inside[0] - pa[0]) + normal[1] * (inside[1] - pa[1]) > 0.0 {
                    normal = [-normal[0], -normal[1]];
                }
                Some([-p * normal[0], -p * normal[1]])
            }
        };
        if let Some([tx, ty]) = traction {
            for v in [a, b] {
                for (axis, value) in [tx, ty].into_iter().enumerate() {
                    if let Some(l) = load.get_mut(2 * v + axis) {
                        *l += value * t * length / 2.0;
                    }
                }
            }
        }
    }
    if fixed.iter().all(Option::is_none) {
        return Err(invalid(
            "Nothing holds the body: give a boundary line a support",
        ));
    }
    let stiffness = stiffness.to_csr();
    let tolerance = 1e-10;
    let max_iterations = (60 * dofs).clamp(4_000, 400_000);
    let (reduced, rhs, free) = stiffness.reduce(&load, &fixed);
    let (solution, convergence) = sparse::solve(&reduced, &rhs, None, tolerance, max_iterations)?;
    let mut u: Vec<f64> = fixed.iter().map(|f| f.unwrap_or(0.0)).collect();
    for (&i, v) in free.iter().zip(solution) {
        if let Some(slot) = u.get_mut(i) {
            *slot = v;
        }
    }
    let displacement: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            [
                u.get(2 * i).copied().unwrap_or(0.0),
                u.get(2 * i + 1).copied().unwrap_or(0.0),
            ]
        })
        .collect();

    // Stresses, constant in each triangle, and their smoothing to the points.
    let poisson = model.material.poisson;
    let mut stress = Vec::with_capacity(recipes.len());
    let mut von_mises = Vec::with_capacity(recipes.len());
    let mut principal = Vec::with_capacity(recipes.len());
    let mut weight = vec![0.0; n];
    let mut smoothed = vec![0.0; n];
    for (nodes, db, area) in &recipes {
        let mut s = [0.0; 3];
        for (row, slot) in s.iter_mut().enumerate() {
            *slot = (0..6)
                .map(|j| {
                    db.get(row).and_then(|r| r.get(j)).copied().unwrap_or(0.0)
                        * u.get(2 * nodes.get(j / 2).copied().unwrap_or(0) + j % 2)
                            .copied()
                            .unwrap_or(0.0)
                })
                .sum();
        }
        let (pr, vm) = invariants(s, model.kind, poisson);
        stress.push(s);
        principal.push(pr);
        von_mises.push(vm);
        for &node in nodes {
            if let (Some(w), Some(a)) = (weight.get_mut(node), smoothed.get_mut(node)) {
                *w += area;
                *a += area * vm;
            }
        }
    }
    let nodal_von_mises: Vec<f64> = smoothed
        .iter()
        .zip(&weight)
        .map(|(s, w)| if *w > 0.0 { s / w } else { 0.0 })
        .collect();

    // Reactions: at a held displacement, `K u − f` is the force the support supplies.
    let residual: Vec<f64> = stiffness
        .mul(&u)
        .iter()
        .zip(&load)
        .map(|(ku, f)| ku - f)
        .collect();
    let mut owner: Vec<Option<usize>> = vec![None; n];
    for &(a, b, patch) in &mesh.edges {
        if matches!(by_patch.get(patch), Some(Condition::Support { .. })) {
            for v in [a, b] {
                if let Some(o) = owner.get_mut(v) {
                    o.get_or_insert(patch);
                }
            }
        }
    }
    let mut per_patch = vec![[0.0_f64; 2]; mesh.patches.len()];
    let mut held_total = [0.0_f64; 2];
    for v in 0..n {
        for axis in 0..2 {
            if fixed.get(2 * v + axis).copied().flatten().is_some() {
                let r = residual.get(2 * v + axis).copied().unwrap_or(0.0);
                held_total[axis] += r;
                if let Some(Some(p)) = owner.get(v)
                    && let Some(slot) = per_patch.get_mut(*p)
                {
                    slot[axis] += r;
                }
            }
        }
    }
    let applied = [
        load.iter().step_by(2).sum::<f64>(),
        load.iter().skip(1).step_by(2).sum::<f64>(),
    ];
    let load_scale = load.iter().map(|v| v.abs()).sum::<f64>().max(1e-300);
    let reactions: Vec<LineReaction> = mesh
        .patches
        .iter()
        .zip(&per_patch)
        .zip(&by_patch)
        .filter(|(_, c)| matches!(c, Condition::Support { .. }))
        .map(|((name, force), _)| LineReaction {
            name: name.clone(),
            force: *force,
        })
        .collect();
    let max_displacement = displacement
        .iter()
        .map(|d| d[0].hypot(d[1]))
        .fold(0.0, f64::max);
    let max_von_mises = von_mises.iter().copied().fold(0.0, f64::max);
    let max_principal = principal.iter().map(|p| p[0]).fold(f64::MIN, f64::max);
    let min_principal = principal.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
    Ok(ElasticSolution {
        points: mesh.points,
        triangles: mesh.triangles,
        displacement,
        stress,
        von_mises,
        principal,
        nodal_von_mises,
        max_displacement,
        max_von_mises,
        max_principal,
        min_principal,
        reactions,
        imbalance: [applied[0] + held_total[0], applied[1] + held_total[1]],
        load_scale,
        iterations: convergence.iterations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    fn rect(w: f64, h: f64) -> Region {
        Region {
            loops: vec![shapes::rectangle(
                0.0,
                0.0,
                w,
                h,
                ["bottom", "right", "top", "left"],
            )],
        }
    }

    fn model(region: Region, size: f64, conditions: Vec<(&str, Condition)>) -> ElasticModel {
        ElasticModel {
            region,
            size,
            thickness: 0.01,
            kind: Kind::PlaneStress,
            material: Material::STEEL,
            gravity: [0.0, 0.0],
            conditions: conditions
                .into_iter()
                .map(|(n, c)| (n.to_owned(), c))
                .collect(),
        }
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-300)
    }

    /// A bar pulled by a uniform traction: the constant-strain triangle represents it exactly.
    fn tension(kind: Kind) -> (ElasticModel, f64) {
        let sigma = 100e6;
        let mut m = model(
            rect(1.0, 0.2),
            0.1,
            vec![
                (
                    "left",
                    Condition::Support {
                        ux: Some(0.0),
                        uy: None,
                    },
                ),
                (
                    "bottom",
                    Condition::Support {
                        ux: None,
                        uy: Some(0.0),
                    },
                ),
                ("right", Condition::Traction { tx: sigma, ty: 0.0 }),
            ],
        );
        m.kind = kind;
        (m, sigma)
    }

    #[test]
    fn a_bar_in_plane_stress_stretches_by_sigma_l_over_e_and_narrows_by_poisson() {
        let (m, sigma) = tension(Kind::PlaneStress);
        let s = solve_elastic(&m).expect("solves");
        let e = m.material.young;
        let v = m.material.poisson;
        let end = s.displacement_at(1.0, 0.1).expect("inside");
        assert!(rel(end[0], sigma / e) < 1e-6, "{end:?} vs {}", sigma / e);
        let top = s.displacement_at(0.5, 0.2).expect("inside");
        assert!(rel(top[1], -v * sigma / e * 0.2) < 1e-6, "{top:?}");
        for (st, vm) in s.stress.iter().zip(&s.von_mises) {
            assert!(
                rel(st[0], sigma) < 1e-6
                    && st[1].abs() < 1e-3 * sigma
                    && st[2].abs() < 1e-3 * sigma
            );
            assert!(rel(*vm, sigma) < 1e-6);
        }
        assert!(rel(s.max_von_mises, sigma) < 1e-6);
    }

    #[test]
    fn a_bar_in_plane_strain_is_stiffer_and_carries_the_out_of_plane_stress() {
        let (m, sigma) = tension(Kind::PlaneStrain);
        let s = solve_elastic(&m).expect("solves");
        let e = m.material.young;
        let v = m.material.poisson;
        let end = s.displacement_at(1.0, 0.1).expect("inside");
        assert!(rel(end[0], sigma * (1.0 - v * v) / e) < 1e-6, "{end:?}");
        let top = s.displacement_at(0.5, 0.2).expect("inside");
        assert!(
            rel(top[1], -v * (1.0 + v) * sigma / e * 0.2) < 1e-6,
            "{top:?}"
        );
        // σzz = ν σxx, so the von Mises stress is below σ.
        let vm = (0.5 * (sigma * sigma + (v * sigma).powi(2) + ((1.0 - v) * sigma).powi(2))).sqrt();
        assert!(
            rel(s.max_von_mises, vm) < 1e-6,
            "{} vs {vm}",
            s.max_von_mises
        );
    }

    #[test]
    fn the_supports_balance_the_load_and_the_reaction_is_the_traction_times_the_area() {
        let (m, sigma) = tension(Kind::PlaneStress);
        let s = solve_elastic(&m).expect("solves");
        let total = sigma * 0.2 * m.thickness;
        assert!(s.imbalance[0].abs() < 1e-6 * total, "{:?}", s.imbalance);
        assert!(s.imbalance[1].abs() < 1e-6 * total, "{:?}", s.imbalance);
        let left = s.reactions.iter().find(|r| r.name == "left").expect("left");
        assert!(rel(left.force[0], -total) < 1e-6, "{left:?}");
    }

    #[test]
    fn a_pressure_pushes_into_the_body_whichever_way_the_line_is_drawn() {
        // The same bar squeezed by a pressure on the right edge: compression, shorter by σL/E.
        let p = 50e6;
        let m = model(
            rect(1.0, 0.2),
            0.1,
            vec![
                (
                    "left",
                    Condition::Support {
                        ux: Some(0.0),
                        uy: None,
                    },
                ),
                (
                    "bottom",
                    Condition::Support {
                        ux: None,
                        uy: Some(0.0),
                    },
                ),
                ("right", Condition::Pressure(p)),
            ],
        );
        let s = solve_elastic(&m).expect("solves");
        let end = s.displacement_at(1.0, 0.1).expect("inside");
        assert!(rel(end[0], -p / m.material.young) < 1e-6, "{end:?}");
        // Pulling (negative pressure) reverses it.
        let mut pull = m.clone();
        pull.conditions[2].1 = Condition::Pressure(-p);
        let s = solve_elastic(&pull).expect("solves");
        let end = s.displacement_at(1.0, 0.1).expect("inside");
        assert!(rel(end[0], p / m.material.young) < 1e-6, "{end:?}");
    }

    #[test]
    fn a_hanging_column_stretches_under_its_own_weight() {
        let (l, w) = (1.0, 0.1);
        let mut m = model(rect(w, l), 0.02, vec![("top", Condition::FIXED)]);
        m.gravity = [0.0, -9.81];
        let s = solve_elastic(&m).expect("solves");
        let tip = s.displacement_at(w / 2.0, 0.0).expect("inside");
        let want = m.material.density * 9.81 * l * l / (2.0 * m.material.young);
        assert!(rel(tip[1], -want) < 0.06, "{} vs {want}", tip[1]);
        // The weight is carried by the support.
        let weight = m.material.density * 9.81 * l * w * m.thickness;
        let top = s.reactions.iter().find(|r| r.name == "top").expect("top");
        assert!(rel(top.force[1], weight) < 1e-6, "{top:?} vs {weight}");
    }

    /// A cantilever with an end load: Timoshenko's deflection, which the constant-strain
    /// triangle approaches from below as the mesh is refined.
    fn cantilever(size: f64) -> (f64, f64) {
        let (l, h, t, load) = (1.0, 0.1, 0.05, 1_000.0);
        let mut m = model(
            rect(l, h),
            size,
            vec![
                ("left", Condition::FIXED),
                (
                    "right",
                    Condition::Traction {
                        tx: 0.0,
                        ty: -load / (h * t),
                    },
                ),
            ],
        );
        m.thickness = t;
        let s = solve_elastic(&m).expect("solves");
        let tip = s.displacement_at(l, h / 2.0).expect("inside")[1].abs();
        let e = m.material.young;
        let i = t * h * h * h / 12.0;
        let g = e / (2.0 * (1.0 + m.material.poisson));
        let exact = load * l * l * l / (3.0 * e * i) + load * l / (5.0 / 6.0 * g * h * t);
        (tip, exact)
    }

    #[test]
    fn a_cantilever_approaches_the_beam_deflection_as_the_mesh_is_refined() {
        let (coarse, exact) = cantilever(0.05);
        let (fine, _) = cantilever(0.0125);
        assert!(
            coarse < exact && fine < exact * 1.02,
            "{coarse} {fine} {exact}"
        );
        assert!(
            fine > coarse,
            "refining must not make it stiffer: {coarse} {fine}"
        );
        assert!(fine > 0.8 * exact, "{fine} vs {exact}");
    }

    #[test]
    fn a_hole_concentrates_the_stress_about_three_times() {
        let (w, len, a) = (0.2, 0.6, 0.02);
        let sigma = 100e6;
        let region = Region {
            loops: vec![
                shapes::rectangle(
                    -len / 2.0,
                    -w / 2.0,
                    len / 2.0,
                    w / 2.0,
                    ["bottom", "right", "top", "left"],
                ),
                shapes::circle(0.0, 0.0, a, "hole", 72, true),
            ],
        };
        let m = model(
            region,
            0.012,
            vec![
                (
                    "left",
                    Condition::Support {
                        ux: Some(0.0),
                        uy: None,
                    },
                ),
                (
                    "bottom",
                    Condition::Support {
                        ux: None,
                        uy: Some(0.0),
                    },
                ),
                ("right", Condition::Traction { tx: sigma, ty: 0.0 }),
            ],
        );
        let s = solve_elastic(&m).expect("solves");
        // Peterson's net-section factor for 2a/W = 0.2 is 2.51 on σ/(1 − 2a/W): 3.1σ on the gross
        // stress. A mesh this coarse smooths the peak, so it is held to a band.
        assert!(
            s.max_principal > 2.4 * sigma && s.max_principal < 3.5 * sigma,
            "peak {} σ",
            s.max_principal / sigma
        );
        assert!(
            s.imbalance[0].abs() < 1e-6 * s.load_scale,
            "{:?}",
            s.imbalance
        );
    }

    #[test]
    fn a_body_nothing_holds_and_bad_numbers_are_refused() {
        let free = model(
            rect(1.0, 1.0),
            0.2,
            vec![("right", Condition::Traction { tx: 1.0, ty: 0.0 })],
        );
        assert!(matches!(solve_elastic(&free), Err(Error::Invalid(_))));
        let mut bad = model(rect(1.0, 1.0), 0.2, vec![("left", Condition::FIXED)]);
        bad.material.young = -1.0;
        assert!(matches!(solve_elastic(&bad), Err(Error::Invalid(_))));
        let mut incompressible = model(rect(1.0, 1.0), 0.2, vec![("left", Condition::FIXED)]);
        incompressible.kind = Kind::PlaneStrain;
        incompressible.material.poisson = 0.5;
        assert!(matches!(
            solve_elastic(&incompressible),
            Err(Error::Invalid(_))
        ));
        let missing = model(rect(1.0, 1.0), 0.2, vec![("nowhere", Condition::FIXED)]);
        assert!(matches!(solve_elastic(&missing), Err(Error::Invalid(_))));
        let mut nan = model(rect(1.0, 1.0), 0.2, vec![("left", Condition::FIXED)]);
        nan.gravity = [f64::NAN, 0.0];
        assert!(matches!(solve_elastic(&nan), Err(Error::Invalid(_))));
    }

    #[test]
    fn the_invariants_of_a_known_state() {
        // Pure shear τ: principal ±τ, von Mises √3 τ.
        let (p, vm) = invariants([0.0, 0.0, 10.0], Kind::PlaneStress, 0.3);
        assert!(rel(p[0], 10.0) < 1e-12 && rel(p[1], -10.0) < 1e-12);
        assert!(rel(vm, 10.0 * 3.0_f64.sqrt()) < 1e-12);
    }
}
