// SPDX-License-Identifier: GPL-3.0-or-later
//! Modal analysis of space frames: natural frequencies and mode shapes in three dimensions.
//!
//! Every member gets the consistent mass matrix of a 12-degree-of-freedom beam (axial, torsion
//! with the polar inertia of the section, and Euler–Bernoulli bending in both planes), with its
//! hinges condensed out through the same static map as the stiffness; lumped masses on nodes
//! move in the three translations. The generalised problem `K φ = ω² M φ` is solved on the free
//! degrees of freedom exactly as the plane analysis does ([`crate::modal`]). Rotary inertia of
//! the section in bending and shear deformation are ignored, as in the static element.
//!
//! The shapes are normalised to unit modal mass for the participation factors, then scaled so
//! the largest translation of each mode is one metre.

use super::{
    Mat12, Prepared, SpaceModel, assemble, local_mass_inputs, to_global_matrix, unit_vector,
};
use crate::modal::{Generalised, MAX_MODES, backward, generalised};
use crate::model::Kind;
use crate::{Error, Result, invalid};

/// The most free degrees of freedom a space modal analysis accepts (the eigenproblem is dense).
pub const MAX_SPACE_FREE_DOFS: usize = 900;

/// One natural mode of a space frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceMode {
    /// Its number, from 1 (the lowest frequency).
    pub number: usize,
    /// Circular frequency (rad/s).
    pub omega: f64,
    /// Frequency (Hz).
    pub frequency: f64,
    /// Period (s).
    pub period: f64,
    /// The shape at every node (ux, uy, uz, rx, ry, rz), scaled so that the largest translation
    /// is 1.
    pub shape: Vec<[f64; 6]>,
    /// Participation factors for a base motion along x, y and z, for the shape normalised to
    /// unit modal mass (√kg).
    pub participation: [f64; 3],
    /// Effective modal mass for each of the three directions (kg).
    pub effective_mass: [f64; 3],
    /// The effective modal mass over the total mass of the structure.
    pub mass_ratio: [f64; 3],
}

/// The result of a modal analysis of a space frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceModal {
    /// The modes, from the lowest frequency up.
    pub modes: Vec<SpaceMode>,
    /// The mass of the structure: its members and the lumped masses (kg).
    pub total_mass: f64,
    /// The sum of the mass ratios of the modes found, along x, y and z.
    pub cumulative: [f64; 3],
    /// Free degrees of freedom the problem had.
    pub free_dofs: usize,
    /// Things the engineer should know (a direction held for lack of stiffness, modes beyond the
    /// count asked).
    pub notes: Vec<String>,
}

/// The consistent mass matrix of a member in local axes. `m` is the mass per metre and `polar`
/// the rotary inertia about the axis per metre.
fn local_mass(m: f64, polar: f64, l: f64, kind: Kind) -> Mat12 {
    let mut out = [[0.0; 12]; 12];
    // Axial inertia, and for a bar with no bending the same shape in both transverse directions.
    let lines: &[[usize; 2]] = if kind == Kind::Truss {
        &[[0, 6], [1, 7], [2, 8]]
    } else {
        &[[0, 6]]
    };
    let c = m * l / 6.0;
    for &[a, b] in lines {
        out[a][a] = 2.0 * c;
        out[b][b] = 2.0 * c;
        out[a][b] = c;
        out[b][a] = c;
    }
    if kind == Kind::Truss {
        return out;
    }
    let t = polar * l / 6.0;
    out[3][3] = 2.0 * t;
    out[9][9] = 2.0 * t;
    out[3][9] = t;
    out[9][3] = t;
    // Hermite bending in the x–y plane (uy, rz) and, with the rotation running against the
    // slope, in the x–z plane (uz, ry).
    let c = m * l / 420.0;
    let plane = |s: f64| {
        [
            [156.0, 22.0 * l * s, 54.0, -13.0 * l * s],
            [22.0 * l * s, 4.0 * l * l, 13.0 * l * s, -3.0 * l * l],
            [54.0, 13.0 * l * s, 156.0, -22.0 * l * s],
            [-13.0 * l * s, -3.0 * l * l, -22.0 * l * s, 4.0 * l * l],
        ]
    };
    for (at, s) in [([1, 5, 7, 11], 1.0), ([2, 4, 8, 10], -1.0)] {
        let b = plane(s);
        for (i, &gi) in at.iter().enumerate() {
            for (j, &gj) in at.iter().enumerate() {
                out[gi][gj] += c * b[i][j];
            }
        }
    }
    out
}

/// `Tᵀ M T`, where `T` maps the retained degrees of freedom of a member to all twelve.
pub(super) fn condense_mass(m: &Mat12, p: &Prepared) -> Result<Mat12> {
    let mut t = [[0.0; 12]; 12];
    for j in (0..12).filter(|j| !p.condensed.released.contains(j)) {
        let full = p.condensed.complete(&p.k, &[0.0; 12], unit_vector(j))?;
        for (i, row) in t.iter_mut().enumerate() {
            row[j] = full[i];
        }
    }
    let mut mt = [[0.0; 12]; 12];
    for i in 0..12 {
        for j in 0..12 {
            mt[i][j] = (0..12).map(|k| m[i][k] * t[k][j]).sum();
        }
    }
    let mut out = [[0.0; 12]; 12];
    for i in 0..12 {
        for j in 0..12 {
            out[i][j] = (0..12).map(|k| t[k][i] * mt[k][j]).sum();
        }
    }
    Ok(out)
}

/// The global mass matrix of the model and its total mass (kg).
pub(super) fn assemble_mass(model: &SpaceModel, prepared: &[Prepared]) -> Result<(Vec<f64>, f64)> {
    let n = model.nodes.len() * 6;
    let mut mass = vec![0.0; n * n];
    let mut total = 0.0;
    for (i, (m, p)) in model.members.iter().zip(prepared).enumerate() {
        let (per_metre, polar) = local_mass_inputs(model, i);
        total += per_metre * p.length;
        let local = condense_mass(&local_mass(per_metre, polar, p.length, m.kind), p)?;
        let global = to_global_matrix(&p.axes, &local);
        let dofs: Vec<usize> = (0..12)
            .map(|d| if d < 6 { m.start } else { m.end } * 6 + d % 6)
            .collect();
        for (a, &ga) in dofs.iter().enumerate() {
            for (b, &gb) in dofs.iter().enumerate() {
                mass[ga * n + gb] += global[a][b];
            }
        }
    }
    for lump in &model.node_masses {
        total += lump.mass;
        for d in 0..3 {
            let g = lump.node * 6 + d;
            mass[g * n + g] += lump.mass;
        }
    }
    Ok((mass, total))
}

/// Scales a mode so its largest translation is one metre and flips it to point the same way as
/// its largest component.
pub(super) fn normalise(shape: &mut [[f64; 6]]) {
    let norm = |s: &[f64; 6]| (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    let biggest = shape.iter().map(norm).fold(0.0_f64, f64::max);
    let scale = if biggest > 0.0 {
        biggest
    } else {
        shape.iter().flatten().fold(0.0_f64, |m, v| m.max(v.abs()))
    };
    let flip = shape
        .iter()
        .flatten()
        .fold((0.0_f64, 1.0_f64), |(m, sign), &v| {
            if v.abs() > m {
                (v.abs(), v.signum())
            } else {
                (m, sign)
            }
        })
        .1;
    if scale > 0.0 {
        for v in shape.iter_mut().flatten() {
            *v *= flip / scale;
        }
    }
}

/// The natural modes of a space frame, the lowest `count` of them (at most [`MAX_MODES`]).
///
/// The loads of the model are ignored: this is the free vibration of the structure with its
/// supports and springs. The model needs mass, from the density of the materials or from lumped
/// masses on nodes.
pub fn space_modal(model: &SpaceModel, count: usize) -> Result<SpaceModal> {
    if count == 0 || count > MAX_MODES {
        return invalid(format!(
            "Ask for between 1 and {MAX_MODES} modes, got {count}"
        ));
    }
    let (system, prepared) = assemble(model)?;
    let (mass, total_mass) = assemble_mass(model, &prepared)?;
    if total_mass <= 0.0 {
        return invalid(
            "The model has no mass: give the materials a density (rho=) or put a mass on a node",
        );
    }
    let n = system.n;
    let nn = model.nodes.len();
    let free: Vec<usize> = (0..n).filter(|&g| !system.held[g]).collect();
    let nf = free.len();
    if nf == 0 {
        return Err(Error::Mechanism(
            "Nothing can move: every degree of freedom is held".into(),
        ));
    }
    if nf > MAX_SPACE_FREE_DOFS {
        return invalid(format!(
            "The model has {nf} free degrees of freedom; modal analysis takes at most {MAX_SPACE_FREE_DOFS}"
        ));
    }
    let mut kf = vec![0.0; nf * nf];
    let mut mf = vec![0.0; nf * nf];
    let mut diag = vec![0.0; nf];
    for (i, &gi) in free.iter().enumerate() {
        for (j, &gj) in free.iter().enumerate() {
            kf[i * nf + j] = system.k[gi * n + gj];
            mf[i * nf + j] = mass[gi * n + gj];
        }
        diag[i] = kf[i * nf + i];
    }
    let Generalised { mu, y, l } = generalised(kf, &mf, nf, &diag, |j| {
        let g = free[j];
        Error::Mechanism(format!(
            "The structure is not stable: nothing stops the {} of node {}. \
             Check that the supports hold it and that its members are connected",
            super::DOF_NAMES[g % 6],
            model.nodes[g / 6].name
        ))
    })?;
    let mu_max = mu.last().copied().unwrap_or(0.0);
    if !(mu_max.is_finite() && mu_max > 0.0) {
        return invalid("The model has no mass on its free degrees of freedom");
    }
    // The rigid motion of the whole structure, supports included, along each axis: `M r` on the
    // free degrees of freedom.
    let influence: Vec<Vec<f64>> = (0..3)
        .map(|d| {
            free.iter()
                .map(|&gi| (0..nn).map(|node| mass[gi * n + 6 * node + d]).sum())
                .collect()
        })
        .collect();
    let mut notes = system.notes;
    let mut modes = Vec::new();
    let mut cumulative = [0.0; 3];
    for (rank, idx) in (0..nf).rev().enumerate().take(count) {
        let mu_i = mu[idx];
        if mu_i <= 1e-13 * mu_max {
            break;
        }
        // φ = L⁻ᵀ y / √μ has unit modal mass.
        let mut phi: Vec<f64> = (0..nf).map(|k| y[k * nf + idx]).collect();
        backward(&l, nf, &mut phi);
        let norm = mu_i.sqrt();
        for p in &mut phi {
            *p /= norm;
        }
        let mut participation = [0.0; 3];
        for (d, slot) in participation.iter_mut().enumerate() {
            *slot = phi.iter().zip(&influence[d]).map(|(p, w)| p * w).sum();
        }
        let mut shape = vec![[0.0; 6]; nn];
        for (&g, p) in free.iter().zip(&phi) {
            shape[g / 6][g % 6] = *p;
        }
        normalise(&mut shape);
        let effective_mass = participation.map(|p| p * p);
        let mass_ratio = effective_mass.map(|m| m / total_mass);
        for (c, r) in cumulative.iter_mut().zip(mass_ratio) {
            *c += r;
        }
        let omega = 1.0 / norm;
        modes.push(SpaceMode {
            number: rank + 1,
            omega,
            frequency: omega / std::f64::consts::TAU,
            period: std::f64::consts::TAU / omega,
            shape,
            participation,
            effective_mass,
            mass_ratio,
        });
    }
    if modes.len() < count {
        notes.push(format!(
            "The model has {} modes with mass; {count} were asked for.",
            modes.len()
        ));
    }
    Ok(SpaceModal {
        modes,
        total_mass,
        cumulative,
        free_dofs: nf,
        notes,
    })
}
