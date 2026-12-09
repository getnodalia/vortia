// SPDX-License-Identifier: GPL-3.0-or-later
//! Stability of plane frames: the linear buckling load factors and the second-order (P-Δ)
//! analysis.
//!
//! Both start from the axial forces `N` of the first-order solution (tension positive). They give
//! every member the geometric stiffness `K_G(N)` of its Hermite shape functions (see
//! [`geometric_stiffness`]), so a compressed member loses transverse stiffness and a tensioned one
//! gains it.
//!
//! **Buckling.** The loads are the reference load; the structure buckles when `K + λ K_G = 0` for
//! the multiplier `λ`, that is `K φ = λ (−K_G) φ`. That is the same generalised problem as the
//! vibration one, with `−K_G` where the mass was, so it goes through the same solver
//! (`μ = 1/λ`); the lowest positive `λ` is the critical load factor and `φ` the buckled shape.
//! Negative multipliers (the reference load reversed) are not reported.
//!
//! **Second order.** The loads are applied as they are and the equilibrium is found on the
//! deformed shape by iterating `(K + K_G(N_k)) u = F` with the axial forces of the previous step
//! until the displacements stop changing. A load at or above the buckling load has no equilibrium
//! of this kind and is reported as such.
//!
//! The hinges are condensed out of the geometric stiffness with the map of the elastic one. A
//! truss bar has no bending stiffness, so it cannot buckle by itself: its Euler load is given in
//! [`Buckling::members`] for the check, and a column that must buckle in the analysis is drawn as
//! a frame member (subdivided: a Hermite member is exact for the cubic, so a member divided in
//! four already gives the Euler load of a column to about one part in a hundred thousand).
#![allow(clippy::indexing_slicing)]

use crate::modal::{
    Generalised, MAX_FREE_DOFS, MAX_MODES, assemble_with, backward, generalised, normalise_shape,
};
use crate::model::{Kind, Model};
use crate::solver::{DIRECTIONS, Solution, solve, solve_with};
use crate::{Error, Result};

/// A member in a buckling analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct BucklingMember {
    /// The axial force of the reference load (N, tension positive).
    pub axial: f64,
    /// The Euler load `π² E I / L²` of the member as a pinned-ended column (N), for frame members.
    pub euler: Option<f64>,
}

/// One buckling mode.
#[derive(Debug, Clone, PartialEq)]
pub struct BucklingMode {
    /// Its number, from 1 (the lowest load factor).
    pub number: usize,
    /// The load factor: the reference load times this buckles the structure.
    pub factor: f64,
    /// The buckled shape at every node (horizontal, vertical, rotation), scaled so that the
    /// largest translation is 1.
    pub shape: Vec<[f64; 3]>,
}

/// The result of a buckling analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct Buckling {
    /// The modes, from the lowest load factor up.
    pub modes: Vec<BucklingMode>,
    /// Every member's reference axial force and Euler load.
    pub members: Vec<BucklingMember>,
    /// Free degrees of freedom the problem had.
    pub free_dofs: usize,
    /// Things the engineer should know.
    pub notes: Vec<String>,
}

fn euler_load(model: &Model, idx: usize) -> Option<f64> {
    let m = model.members.get(idx)?;
    let l = model.member_length(idx)?;
    (m.kind == Kind::Frame).then(|| {
        let e = model.materials[m.material].e;
        let i = model.sections[m.section].i;
        std::f64::consts::PI.powi(2) * e * i / (l * l)
    })
}

/// The axial force of each member: the mean of its axial diagram (tension positive).
fn axial_forces(solution: &Solution) -> Vec<f64> {
    solution
        .members
        .iter()
        .map(|m| {
            let n = &m.diagram.n;
            if n.is_empty() {
                0.0
            } else {
                n.iter().sum::<f64>() / n.len() as f64
            }
        })
        .collect()
}

/// The lowest `count` buckling load factors of the model for its loads (at most [`MAX_MODES`]).
pub fn buckling(model: &Model, count: usize) -> Result<Buckling> {
    model.validate()?;
    if count == 0 || count > MAX_MODES {
        return Err(Error::Invalid(format!(
            "Ask for between 1 and {MAX_MODES} modes, got {count}"
        )));
    }
    let first = solve(model)?;
    let axial = axial_forces(&first);
    let nn = model.nodes.len();
    let n = 3 * nn;
    let asm = assemble_with(model, Some(&axial))?;
    let free: Vec<usize> = (0..n).filter(|&g| !asm.fixed[g]).collect();
    let nf = free.len();
    if nf == 0 {
        return Err(Error::Mechanism(
            "Nothing can move: every degree of freedom is held".into(),
        ));
    }
    if nf > MAX_FREE_DOFS {
        return Err(Error::Invalid(format!(
            "The model has {nf} free degrees of freedom; the buckling analysis takes at most {MAX_FREE_DOFS}"
        )));
    }
    let mut kf = vec![0.0; nf * nf];
    let mut gf = vec![0.0; nf * nf];
    let mut diag = vec![0.0; nf];
    for (i, &gi) in free.iter().enumerate() {
        for (j, &gj) in free.iter().enumerate() {
            kf[i * nf + j] = asm.k[gi * n + gj];
            gf[i * nf + j] = -asm.kg[gi * n + gj];
        }
        diag[i] = kf[i * nf + i];
    }
    let Generalised { mu, y, l } = generalised(kf, &gf, nf, &diag, |j| {
        let g = free[j];
        Error::Mechanism(format!(
            "The structure is not stable: nothing stops the {} of node {}. \
             Check that the supports hold it and that its members are connected",
            DIRECTIONS[g % 3],
            model.nodes[g / 3].name
        ))
    })?;
    let mu_max = mu.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let members: Vec<BucklingMember> = axial
        .iter()
        .enumerate()
        .map(|(i, &a)| BucklingMember {
            axial: a,
            euler: euler_load(model, i),
        })
        .collect();
    let mut notes = asm.notes;
    let mut modes = Vec::new();
    for (rank, idx) in (0..nf).rev().enumerate() {
        if rank >= count {
            break;
        }
        let mu_i = mu[idx];
        if mu_i.is_nan() || mu_i <= 1e-12 * mu_max {
            break;
        }
        let mut phi: Vec<f64> = (0..nf).map(|k| y[k * nf + idx]).collect();
        backward(&l, nf, &mut phi);
        let mut shape = vec![[0.0; 3]; nn];
        for (&g, p) in free.iter().zip(&phi) {
            shape[g / 3][g % 3] = *p;
        }
        normalise_shape(&mut shape);
        let factor = 1.0 / mu_i;
        modes.push(BucklingMode {
            number: rank + 1,
            factor,
            shape,
        });
    }
    if modes.is_empty() {
        notes.push(
            "No member is in compression under these loads, so nothing buckles: \
             reverse the loads or load the structure in compression."
                .into(),
        );
    } else if modes.len() < count {
        notes.push(format!(
            "The structure has {} buckling modes under these loads; {count} were asked for.",
            modes.len()
        ));
    }
    if members.iter().any(|m| m.euler.is_none() && m.axial < 0.0) {
        notes.push(
            "A truss bar in compression does not buckle by itself in this model: \
             compare its force with its Euler load, or draw it as a frame member."
                .into(),
        );
    }
    Ok(Buckling {
        modes,
        members,
        free_dofs: nf,
        notes,
    })
}

/// The second-order (P-Δ) solution of a model.
#[derive(Debug, Clone)]
pub struct SecondOrder {
    /// The solution on the deformed shape.
    pub solution: Solution,
    /// The first-order solution of the same loads.
    pub first: Solution,
    /// The axial force of each member at the end of the iteration (N, tension positive).
    pub axial: Vec<f64>,
    /// Iterations it took.
    pub iterations: usize,
    /// The largest displacement over the first-order one.
    pub amplification: f64,
}

/// The most iterations of the second-order analysis.
const MAX_ITERATIONS: usize = 60;
/// The relative change of the displacements below which the iteration has converged.
const TOLERANCE: f64 = 1e-10;

/// Solves the model with the loads on the deformed shape (P-Δ and P-δ with the member's own
/// geometric stiffness), by iteration on the axial forces.
pub fn second_order(model: &Model) -> Result<SecondOrder> {
    let first = solve(model)?;
    let mut axial = axial_forces(&first);
    let reference = first.max_displacement().1;
    let mut previous = reference;
    let mut solution = first.clone();
    let mut iterations = 0;
    let mut converged = false;
    while iterations < MAX_ITERATIONS {
        iterations += 1;
        solution = solve_with(model, Some(&axial)).map_err(|e| match e {
            Error::Mechanism(_) => Error::Mechanism(
                "The loads reach the buckling load of the structure: there is no equilibrium \
                 on the deformed shape. Reduce the compression or stiffen the structure \
                 (the Buckling tab gives the load factor)"
                    .into(),
            ),
            other => other,
        })?;
        axial = axial_forces(&solution);
        let now = solution.max_displacement().1;
        if (now - previous).abs() <= TOLERANCE * now.abs().max(f64::MIN_POSITIVE) {
            converged = true;
            break;
        }
        previous = now;
    }
    if !converged {
        return Err(Error::Mechanism(
            "The second-order iteration does not converge: the compression is too close to the \
             buckling load. Reduce it or stiffen the structure"
                .into(),
        ));
    }
    let amplification = if reference > 0.0 {
        solution.max_displacement().1 / reference
    } else {
        1.0
    };
    Ok(SecondOrder {
        solution,
        first,
        axial,
        iterations,
        amplification,
    })
}
