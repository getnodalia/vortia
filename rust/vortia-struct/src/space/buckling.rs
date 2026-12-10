// SPDX-License-Identifier: GPL-3.0-or-later
//! Linear buckling of space frames: the load factors at which the structure loses stability under
//! its loads, and the buckled shapes.
//!
//! The axial force `N` of every member comes from the first-order solution (tension positive).
//! Each member gets the geometric stiffness of a 12-degree-of-freedom beam: the Hermite pattern
//! `N/30L · (36, 3L, 4L², −L²)` for bending in both planes, the string stiffness for the axial
//! load carried through a twist (`N Ip / A L`, the term that makes a compressed bar buckle by
//! twisting), and its hinges condensed out with the same static map as the stiffness. The
//! structure buckles when `K + λ K_G` is singular, `K φ = λ (−K_G) φ`, which goes through the same
//! solver as the vibration problem (`μ = 1/λ`). Negative multipliers (the loads reversed) are not
//! reported.
//!
//! A truss bar has no bending stiffness, so it cannot buckle by itself: its Euler load is not
//! given, and a column that must buckle in the analysis is drawn as a frame member (a member
//! divided in four already gives the Euler load to about one part in a hundred thousand). The
//! effect of torsion on the geometric stiffness of a member that is not doubly symmetric, and
//! lateral-torsional buckling of open sections (warping), are not modelled.

use super::modal::{condense_mass, normalise};
use super::{Mat12, SpaceModel, assemble, solve_space, to_global_matrix};
use crate::modal::{Generalised, MAX_MODES, backward, generalised};
use crate::model::Kind;
use crate::{Error, Result, invalid};

/// The most free degrees of freedom a space buckling analysis accepts (the eigenproblem is dense).
pub const MAX_SPACE_BUCKLING_DOFS: usize = 900;

/// A member in a space buckling analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceBucklingMember {
    /// The axial force of the reference load (N, tension positive).
    pub axial: f64,
    /// The Euler load `π² E I / L²` of the member as a pinned-ended column about its local z axis
    /// (the strong one by convention) and about its local y axis (N); `None` for a truss bar.
    pub euler: Option<[f64; 2]>,
}

/// One buckling mode of a space frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceBucklingMode {
    /// Its number, from 1 (the lowest load factor).
    pub number: usize,
    /// The load factor: the reference load times this buckles the structure.
    pub factor: f64,
    /// The buckled shape at every node (ux, uy, uz, rx, ry, rz), scaled so that the largest
    /// translation is 1.
    pub shape: Vec<[f64; 6]>,
}

/// The result of a buckling analysis of a space frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceBuckling {
    /// The modes, from the lowest load factor up.
    pub modes: Vec<SpaceBucklingMode>,
    /// Every member's reference axial force and Euler loads.
    pub members: Vec<SpaceBucklingMember>,
    /// Free degrees of freedom the problem had.
    pub free_dofs: usize,
    /// Things the engineer should know.
    pub notes: Vec<String>,
}

/// The geometric stiffness of a member in local axes for the axial force `n` (tension positive),
/// length `l` and polar radius of gyration squared `r2 = (Iy + Iz) / A`.
fn local_geometric(n: f64, r2: f64, l: f64, kind: Kind) -> Mat12 {
    let mut out = [[0.0; 12]; 12];
    if kind == Kind::Truss {
        let c = n / l;
        for (a, b) in [(1, 7), (2, 8)] {
            out[a][a] = c;
            out[b][b] = c;
            out[a][b] = -c;
            out[b][a] = -c;
        }
        return out;
    }
    let t = n * r2 / l;
    out[3][3] = t;
    out[9][9] = t;
    out[3][9] = -t;
    out[9][3] = -t;
    let c = n / (30.0 * l);
    let plane = |s: f64| {
        [
            [36.0, 3.0 * l * s, -36.0, 3.0 * l * s],
            [3.0 * l * s, 4.0 * l * l, -3.0 * l * s, -l * l],
            [-36.0, -3.0 * l * s, 36.0, -3.0 * l * s],
            [3.0 * l * s, -l * l, -3.0 * l * s, 4.0 * l * l],
        ]
    };
    // The x–y plane (uy, rz) and, with the rotation running against the slope, the x–z plane
    // (uz, ry).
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

/// The lowest `count` buckling load factors of a space frame for its loads (at most [`MAX_MODES`]).
pub fn space_buckling(model: &SpaceModel, count: usize) -> Result<SpaceBuckling> {
    if count == 0 || count > MAX_MODES {
        return invalid(format!(
            "Ask for between 1 and {MAX_MODES} modes, got {count}"
        ));
    }
    let first = solve_space(model)?;
    let (system, prepared) = assemble(model)?;
    let n = system.n;
    let nn = model.nodes.len();

    let mut geometric = vec![0.0; n * n];
    let mut members = Vec::with_capacity(model.members.len());
    for ((m, p), result) in model.members.iter().zip(&prepared).zip(&first.members) {
        let axial = if result.n.is_empty() {
            0.0
        } else {
            result.n.iter().sum::<f64>() / result.n.len() as f64
        };
        let mat = &model.materials[m.material];
        let sec = &model.sections[m.section];
        let iy = if sec.iy > 0.0 { sec.iy } else { sec.i };
        let euler = (m.kind != Kind::Truss).then(|| {
            let pi2 = std::f64::consts::PI.powi(2);
            [
                pi2 * mat.e * sec.i / (p.length * p.length),
                pi2 * mat.e * iy / (p.length * p.length),
            ]
        });
        members.push(SpaceBucklingMember { axial, euler });
        let local = local_geometric(axial, (sec.i + iy) / sec.a, p.length, m.kind);
        let global = to_global_matrix(&p.axes, &condense_mass(&local, p)?);
        let dofs: Vec<usize> = (0..12)
            .map(|d| if d < 6 { m.start } else { m.end } * 6 + d % 6)
            .collect();
        for (a, &ga) in dofs.iter().enumerate() {
            for (b, &gb) in dofs.iter().enumerate() {
                geometric[ga * n + gb] += global[a][b];
            }
        }
    }

    let free: Vec<usize> = (0..n).filter(|&g| !system.held[g]).collect();
    let nf = free.len();
    if nf == 0 {
        return Err(Error::Mechanism(
            "Nothing can move: every degree of freedom is held".into(),
        ));
    }
    if nf > MAX_SPACE_BUCKLING_DOFS {
        return invalid(format!(
            "The model has {nf} free degrees of freedom; the buckling analysis takes at most {MAX_SPACE_BUCKLING_DOFS}"
        ));
    }
    let mut kf = vec![0.0; nf * nf];
    let mut gf = vec![0.0; nf * nf];
    let mut diag = vec![0.0; nf];
    for (i, &gi) in free.iter().enumerate() {
        for (j, &gj) in free.iter().enumerate() {
            kf[i * nf + j] = system.k[gi * n + gj];
            gf[i * nf + j] = -geometric[gi * n + gj];
        }
        diag[i] = kf[i * nf + i];
    }
    let Generalised { mu, y, l } = generalised(kf, &gf, nf, &diag, |j| {
        let g = free[j];
        Error::Mechanism(format!(
            "The structure is not stable: nothing stops the {} of node {}. \
             Check that the supports hold it and that its members are connected",
            super::DOF_NAMES[g % 6],
            model.nodes[g / 6].name
        ))
    })?;
    let mu_max = mu.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let mut notes = system.notes;
    let mut modes = Vec::new();
    for (rank, idx) in (0..nf).rev().enumerate().take(count) {
        let mu_i = mu[idx];
        if mu_i.is_nan() || mu_i <= 1e-12 * mu_max {
            break;
        }
        let mut phi: Vec<f64> = (0..nf).map(|k| y[k * nf + idx]).collect();
        backward(&l, nf, &mut phi);
        let mut shape = vec![[0.0; 6]; nn];
        for (&g, p) in free.iter().zip(&phi) {
            shape[g / 6][g % 6] = *p;
        }
        normalise(&mut shape);
        modes.push(SpaceBucklingMode {
            number: rank + 1,
            factor: 1.0 / mu_i,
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
    if model
        .members
        .iter()
        .zip(&members)
        .any(|(m, r)| m.kind == Kind::Truss && r.axial < 0.0)
    {
        notes.push(
            "A truss bar in compression does not buckle by itself in this model: \
             compare its force with its Euler load, or draw it as a frame member."
                .into(),
        );
    }
    Ok(SpaceBuckling {
        modes,
        members,
        free_dofs: nf,
        notes,
    })
}
