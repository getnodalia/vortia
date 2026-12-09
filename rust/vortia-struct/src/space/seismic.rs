// SPDX-License-Identifier: GPL-3.0-or-later
//! Response-spectrum (seismic) analysis of a space frame.
//!
//! The method is that of the plane analysis ([`crate::spectral`]): each natural mode `i` reaches
//! its peak when the structure is loaded statically with `Fᵢ = M φᵢ Γᵢ Sa(Tᵢ)`, where
//! `Γᵢ = φᵢᵀ M r / φᵢᵀ M φᵢ` and `r` is the rigid motion of the ground along one of the three
//! global axes. The static solver gives every quantity of the mode with its sign; the modal peaks
//! are combined by SRSS or CQC. The horizontal spectrum acts along X and Z, the vertical one
//! along Y (the global Y axis is up).

use super::modal::assemble_mass;
use super::{SpaceModel, SpaceNodeLoad, SpaceSolution, assemble, solve_space, space_modal};
use crate::spectral::{Combination, Direction, G, MAX_DAMPING, Spectrum, combine};
use crate::{Error, Result};

/// The axis of the ground motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpaceDirection {
    /// Along the global X axis (horizontal).
    #[default]
    X,
    /// Along the global Y axis (vertical).
    Y,
    /// Along the global Z axis (horizontal).
    Z,
}

impl SpaceDirection {
    fn index(self) -> usize {
        match self {
            SpaceDirection::X => 0,
            SpaceDirection::Y => 1,
            SpaceDirection::Z => 2,
        }
    }

    /// Which spectrum shape drives this axis.
    fn spectrum(self) -> Direction {
        match self {
            SpaceDirection::Y => Direction::Vertical,
            _ => Direction::Horizontal,
        }
    }
}

/// What one mode does under the spectrum.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceModeResponse {
    /// Its number, from 1.
    pub number: usize,
    /// Period (s).
    pub period: f64,
    /// Frequency (Hz).
    pub frequency: f64,
    /// The spectral acceleration at its period (m/s²).
    pub acceleration: f64,
    /// The spectral displacement `Sa / ω²` (m).
    pub displacement: f64,
    /// Effective modal mass in the direction of the motion (kg).
    pub effective_mass: f64,
    /// The effective modal mass over the total mass.
    pub mass_ratio: f64,
    /// The base shear of the mode, `m_eff · Sa` (N).
    pub base_shear: f64,
    /// The displacements of the structure at the peak of the mode, with sign.
    pub shape: Vec<[f64; 6]>,
}

/// The combined peak internal forces along one member.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceEnvelope {
    /// Positions along the member (m).
    pub x: Vec<f64>,
    /// The combined axial force (N), zero or more.
    pub n: Vec<f64>,
    /// The combined shear along local y (N).
    pub vy: Vec<f64>,
    /// The combined shear along local z (N).
    pub vz: Vec<f64>,
    /// The combined torque (N·m).
    pub t: Vec<f64>,
    /// The combined bending moment about local y (N·m).
    pub my: Vec<f64>,
    /// The combined bending moment about local z (N·m).
    pub mz: Vec<f64>,
    /// The largest values: n, vy, vz, t, my and mz.
    pub largest: [f64; 6],
}

/// The result of a response-spectrum analysis of a space frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceSeismic {
    /// The modes taken, with what each one does.
    pub modes: Vec<SpaceModeResponse>,
    /// The combined peak displacement of every node (m, m, m, rad, rad, rad), all zero or more.
    pub displacements: Vec<[f64; 6]>,
    /// The combined peak reaction at the supports: node, and Fx, Fy, Fz, Mx, My, Mz.
    pub reactions: Vec<(usize, [f64; 6])>,
    /// The combined base shear in the direction of the motion (N).
    pub base_shear: f64,
    /// The weight of the structure, its mass times `g` (N).
    pub weight: f64,
    /// The combined peak internal forces of every member.
    pub members: Vec<SpaceEnvelope>,
    /// The node that moves most, and by how much (m).
    pub largest_displacement: (usize, f64),
    /// The share of the mass in the direction of the motion that the modes carry.
    pub mass_captured: f64,
    /// The mass of the structure (kg).
    pub total_mass: f64,
    /// Things the engineer should know.
    pub notes: Vec<String>,
}

/// One mode's quantities, flat: the displacements, the reactions, the diagrams of each member
/// and the base shear, in the order [`space_seismic`] puts them back.
fn flatten(solution: &SpaceSolution, axis: usize) -> Vec<f64> {
    let mut out = Vec::new();
    for d in &solution.displacements {
        out.extend_from_slice(d);
    }
    let mut shear = 0.0;
    for r in &solution.reactions {
        out.extend_from_slice(&r.f);
        shear += r.f[axis];
    }
    for m in &solution.members {
        for diagram in [&m.n, &m.vy, &m.vz, &m.t, &m.my, &m.mz] {
            out.extend_from_slice(diagram);
        }
    }
    out.push(shear);
    out
}

/// The peak response of a space frame to a ground motion along one axis.
///
/// The loads of the model are ignored: this is the structure's answer to the ground alone. The
/// lowest `modes` natural modes are used (at most [`crate::modal::MAX_MODES`]).
pub fn space_seismic(
    model: &SpaceModel,
    spectrum: &Spectrum,
    direction: SpaceDirection,
    combination: Combination,
    modes: usize,
) -> Result<SpaceSeismic> {
    spectrum.check()?;
    if let Combination::Cqc { damping } = combination
        && !(damping.is_finite() && (0.0..=MAX_DAMPING).contains(&damping))
    {
        return Err(Error::Invalid(format!(
            "The damping ratio of the combination must be between 0 and {MAX_DAMPING}"
        )));
    }
    let found = space_modal(model, modes)?;
    let (_, prepared) = assemble(model)?;
    let (mass, _) = assemble_mass(model, &prepared)?;
    let nn = model.nodes.len();
    let n = 6 * nn;
    let axis = direction.index();
    let mut base = model.clone();
    base.member_loads.clear();
    let mut responses = Vec::new();
    let mut flats: Vec<Vec<f64>> = Vec::new();
    let mut omegas = Vec::new();
    let mut template: Option<SpaceSolution> = None;
    let mut captured = 0.0;
    for mode in &found.modes {
        let phi: Vec<f64> = mode.shape.iter().flatten().copied().collect();
        let m_phi: Vec<f64> = (0..n)
            .map(|i| (0..n).map(|j| mass[i * n + j] * phi[j]).sum())
            .collect();
        let modal_mass: f64 = phi.iter().zip(&m_phi).map(|(p, m)| p * m).sum();
        if !(modal_mass.is_finite() && modal_mass > 0.0) {
            continue;
        }
        // φᵀ M r, with r one along the axis of the motion at every node.
        let influence: f64 = (0..nn).map(|node| m_phi[6 * node + axis]).sum();
        let gamma = influence / modal_mass;
        let sa = spectrum.acceleration(mode.period, direction.spectrum());
        base.node_loads = (0..nn)
            .map(|node| {
                let mut f = [0.0; 6];
                for (d, slot) in f.iter_mut().enumerate() {
                    *slot = m_phi[6 * node + d] * gamma * sa;
                }
                SpaceNodeLoad { node, f }
            })
            .filter(|l| l.f.iter().any(|v| *v != 0.0))
            .collect();
        let solution = solve_space(&base)?;
        flats.push(flatten(&solution, axis));
        let effective_mass = mode.effective_mass[axis];
        responses.push(SpaceModeResponse {
            number: mode.number,
            period: mode.period,
            frequency: mode.frequency,
            acceleration: sa,
            displacement: sa / (mode.omega * mode.omega),
            effective_mass,
            mass_ratio: mode.mass_ratio[axis],
            base_shear: effective_mass * sa,
            shape: solution.displacements.clone(),
        });
        if template.is_none() {
            template = Some(solution);
        }
        captured += mode.mass_ratio[axis];
        omegas.push(mode.omega);
    }
    let Some(template) = template else {
        return Err(Error::Invalid("The model has no mode with mass".into()));
    };
    let combined = combine(&flats, &omegas, combination);
    // Put the flat result back into the shapes the page reads.
    let mut at = 0;
    let mut take = |count: usize| {
        let part = &combined[at..at + count];
        at += count;
        part
    };
    let displacements: Vec<[f64; 6]> = (0..nn).map(|_| six(take(6))).collect();
    let reactions: Vec<(usize, [f64; 6])> = template
        .reactions
        .iter()
        .map(|r| (r.node, six(take(6))))
        .collect();
    let top = |v: &[f64]| v.iter().copied().fold(0.0_f64, f64::max);
    let members: Vec<SpaceEnvelope> = template
        .members
        .iter()
        .map(|m| {
            let len = m.x.len();
            let mut next = || take(len).to_vec();
            let (n, vy, vz, t, my, mz) = (next(), next(), next(), next(), next(), next());
            SpaceEnvelope {
                x: m.x.clone(),
                largest: [top(&n), top(&vy), top(&vz), top(&t), top(&my), top(&mz)],
                n,
                vy,
                vz,
                t,
                my,
                mz,
            }
        })
        .collect();
    let base_shear = take(1).first().copied().unwrap_or(0.0);
    let mut largest = (0, 0.0);
    for (i, d) in displacements.iter().enumerate() {
        let s = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if s > largest.1 {
            largest = (i, s);
        }
    }
    let mut notes = found.notes;
    if captured < 0.9 {
        notes.push(format!(
            "The modes used carry {:.0} % of the mass in this direction: the standard asks for 90 %, use more modes.",
            100.0 * captured
        ));
    }
    if model.materials.iter().any(|m| m.density > 0.0) {
        notes.push(
            "The mass of the members acts at their nodes: between nodes the diagrams follow the end forces."
                .into(),
        );
    }
    if let Combination::Srss = combination
        && responses
            .windows(2)
            .any(|w| w[1].period > 0.0 && w[0].period / w[1].period < 1.1)
    {
        notes.push(
            "Two modes have periods within 10 % of each other: the complete quadratic combination is the right one."
                .into(),
        );
    }
    Ok(SpaceSeismic {
        modes: responses,
        displacements,
        reactions,
        base_shear,
        weight: found.total_mass * G,
        members,
        largest_displacement: largest,
        mass_captured: captured,
        total_mass: found.total_mass,
        notes,
    })
}

fn six(c: &[f64]) -> [f64; 6] {
    let mut out = [0.0; 6];
    for (slot, v) in out.iter_mut().zip(c) {
        *slot = *v;
    }
    out
}
