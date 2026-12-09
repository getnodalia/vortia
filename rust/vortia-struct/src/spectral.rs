// SPDX-License-Identifier: GPL-3.0-or-later
//! Response-spectrum (seismic) analysis of a plane structure.
//!
//! A ground motion is described by a [`Spectrum`]: the largest acceleration `Sa(T)` that a
//! single-degree-of-freedom oscillator of period `T` reaches. Each natural mode of the structure
//! behaves as such an oscillator, so for a base motion along one axis the mode `i` (shape `φᵢ`,
//! circular frequency `ωᵢ`) reaches its peak when the structure is loaded statically with the
//! equivalent forces
//!
//! ```text
//! Fᵢ = M φᵢ Γᵢ Sa(Tᵢ),     Γᵢ = φᵢᵀ M r / φᵢᵀ M φᵢ
//! ```
//!
//! where `r` is the rigid-body motion of the base in that direction. The forces are applied to
//! the model and solved with the static solver, so every quantity (displacements, reactions, end
//! forces and the diagrams along the members) comes with its sign for that mode; the peak of the
//! whole structure is then the *combination* of the modal peaks: the square root of the sum of
//! squares (SRSS) when the modes are well separated, or the complete quadratic combination (CQC)
//! of Der Kiureghian when they are close, which keeps the correlation between them.
//!
//! The base shear of mode `i` is the effective modal mass times `Sa(Tᵢ)`, which the tests check
//! against the support reactions. The elastic and design spectra of Eurocode 8 (EN 1998-1,
//! §3.2.2.2 and §3.2.2.5) are built in, and a spectrum can also be given as a table.
//!
//! The mass of a member acts at its nodes (consistent mass), so between nodes the diagrams follow
//! the end forces and do not include the inertia along the member: that is said in a note when it
//! matters.
#![allow(clippy::indexing_slicing)]

use crate::modal::{assemble, modal};
use crate::model::{Model, NodeLoad};
use crate::solver::solve;
use crate::{Error, Result};

/// The acceleration of gravity (m/s²).
pub const G: f64 = 9.806_65;
/// The most points a table spectrum has.
pub const MAX_TABLE: usize = 200;
/// The largest ground acceleration accepted (m/s²).
pub const MAX_ACCELERATION: f64 = 50.0;
/// The largest behaviour factor accepted.
pub const MAX_BEHAVIOUR: f64 = 8.0;
/// The largest damping ratio the spectrum accepts (1 is critical).
pub const MAX_DAMPING: f64 = 0.5;

/// The direction of the base motion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    /// Along the global x axis.
    #[default]
    Horizontal,
    /// Along the global y axis.
    Vertical,
}

impl Direction {
    fn index(self) -> usize {
        match self {
            Direction::Horizontal => 0,
            Direction::Vertical => 1,
        }
    }
}

/// The ground type of Eurocode 8, from rock (A) to soft soil (E).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// Rock or rock-like.
    A,
    /// Very dense sand or gravel, or very stiff clay.
    B,
    /// Dense or medium-dense sand or gravel, or stiff clay.
    C,
    /// Loose to medium cohesionless soil, or soft to firm cohesive soil.
    D,
    /// A surface alluvium layer over stiffer material.
    E,
}

impl Ground {
    /// The ground types in order.
    pub const ALL: [Ground; 5] = [Ground::A, Ground::B, Ground::C, Ground::D, Ground::E];
}

/// The two shapes of horizontal spectrum of Eurocode 8: type 1 for earthquakes of surface-wave
/// magnitude above 5.5, type 2 for smaller and nearer ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Type 1.
    One,
    /// Type 2.
    Two,
}

/// The spectrum of ground motion.
#[derive(Debug, Clone, PartialEq)]
pub enum Spectrum {
    /// The spectrum of Eurocode 8.
    Eurocode {
        /// The design ground acceleration on rock, `ag = γI · agR` (m/s²).
        acceleration: f64,
        /// The ground type, which sets the soil factor and the corner periods.
        ground: Ground,
        /// Type 1 or type 2.
        kind: Kind,
        /// The viscous damping ratio of the structure, 0.05 being the reference (1 is critical).
        damping: f64,
        /// The behaviour factor `q`: 1 gives the elastic spectrum `Se`, more gives the design
        /// spectrum `Sd` that reduces it for the ductility of the structure.
        behaviour: f64,
    },
    /// Points `(period s, acceleration m/s²)` joined by straight lines; before the first and
    /// after the last the value is the one at the end.
    Table(Vec<[f64; 2]>),
}

impl Spectrum {
    /// The Eurocode 8 type 1 spectrum for rock, 5 % damping, no reduction: a first choice.
    pub fn seeded() -> Self {
        Spectrum::Eurocode {
            acceleration: 0.25 * G,
            ground: Ground::B,
            kind: Kind::One,
            damping: 0.05,
            behaviour: 1.0,
        }
    }

    /// The damping ratio the spectrum was drawn for, 5 % when it does not say.
    pub fn damping(&self) -> f64 {
        match self {
            Spectrum::Eurocode { damping, .. } => *damping,
            Spectrum::Table(_) => 0.05,
        }
    }

    /// Whether the numbers are usable, and what is wrong when they are not.
    pub fn check(&self) -> Result<()> {
        match self {
            Spectrum::Eurocode {
                acceleration,
                damping,
                behaviour,
                ..
            } => {
                if !(acceleration.is_finite()
                    && *acceleration > 0.0
                    && *acceleration <= MAX_ACCELERATION)
                {
                    return Err(Error::Invalid(format!(
                        "The ground acceleration must be between 0 and {MAX_ACCELERATION} m/s²"
                    )));
                }
                if !(damping.is_finite() && (0.0..=MAX_DAMPING).contains(damping)) {
                    return Err(Error::Invalid(format!(
                        "The damping ratio of the spectrum must be between 0 and {MAX_DAMPING}"
                    )));
                }
                if !(behaviour.is_finite() && (1.0..=MAX_BEHAVIOUR).contains(behaviour)) {
                    return Err(Error::Invalid(format!(
                        "The behaviour factor must be between 1 and {MAX_BEHAVIOUR}"
                    )));
                }
                Ok(())
            }
            Spectrum::Table(points) => {
                if points.is_empty() || points.len() > MAX_TABLE {
                    return Err(Error::Invalid(format!(
                        "A spectrum table needs between 1 and {MAX_TABLE} points"
                    )));
                }
                let mut before = f64::NEG_INFINITY;
                for &[t, a] in points {
                    if !(t.is_finite() && a.is_finite() && t >= 0.0 && a >= 0.0) {
                        return Err(Error::Invalid(
                            "The periods and accelerations of a spectrum must be numbers of zero or more"
                                .into(),
                        ));
                    }
                    if t <= before {
                        return Err(Error::Invalid(
                            "The periods of a spectrum table must increase".into(),
                        ));
                    }
                    before = t;
                }
                Ok(())
            }
        }
    }

    /// The spectral acceleration (m/s²) of an oscillator of period `period` (s).
    pub fn acceleration(&self, period: f64, direction: Direction) -> f64 {
        let t = if period.is_finite() {
            period.max(0.0)
        } else {
            0.0
        };
        match self {
            Spectrum::Eurocode {
                acceleration,
                ground,
                kind,
                damping,
                behaviour,
            } => eurocode(
                *acceleration,
                *ground,
                *kind,
                *damping,
                *behaviour,
                direction,
                t,
            ),
            Spectrum::Table(points) => {
                let (Some(first), Some(last)) = (points.first(), points.last()) else {
                    return 0.0;
                };
                if t <= first[0] {
                    return first[1];
                }
                if t >= last[0] {
                    return last[1];
                }
                points
                    .windows(2)
                    .find(|w| t <= w[1][0])
                    .map_or(last[1], |w| {
                        let f = (t - w[0][0]) / (w[1][0] - w[0][0]);
                        w[0][1] + f * (w[1][1] - w[0][1])
                    })
            }
        }
    }

    /// The curve at `count` periods from 0 to `longest`, for drawing.
    pub fn curve(&self, longest: f64, count: usize, direction: Direction) -> Vec<[f64; 2]> {
        let count = count.clamp(2, 2000);
        (0..count)
            .map(|i| {
                let t = longest * i as f64 / (count - 1) as f64;
                [t, self.acceleration(t, direction)]
            })
            .collect()
    }
}

/// The corner periods and the soil factor `(S, TB, TC, TD)` of EN 1998-1, tables 3.2 and 3.3.
fn corners(ground: Ground, kind: Kind) -> (f64, f64, f64, f64) {
    match (kind, ground) {
        (Kind::One, Ground::A) => (1.0, 0.15, 0.4, 2.0),
        (Kind::One, Ground::B) => (1.2, 0.15, 0.5, 2.0),
        (Kind::One, Ground::C) => (1.15, 0.20, 0.6, 2.0),
        (Kind::One, Ground::D) => (1.35, 0.20, 0.8, 2.0),
        (Kind::One, Ground::E) => (1.4, 0.15, 0.5, 2.0),
        (Kind::Two, Ground::A) => (1.0, 0.05, 0.25, 1.2),
        (Kind::Two, Ground::B) => (1.35, 0.05, 0.25, 1.2),
        (Kind::Two, Ground::C) => (1.5, 0.10, 0.25, 1.2),
        (Kind::Two, Ground::D) => (1.8, 0.10, 0.30, 1.2),
        (Kind::Two, Ground::E) => (1.6, 0.05, 0.25, 1.2),
    }
}

/// The correction for damping other than 5 %: `η = √(10 / (5 + ξ))` with `ξ` in percent, at least 0.55.
pub fn damping_correction(damping: f64) -> f64 {
    (10.0 / (5.0 + 100.0 * damping)).sqrt().max(0.55)
}

fn eurocode(
    ag: f64,
    ground: Ground,
    kind: Kind,
    damping: f64,
    q: f64,
    direction: Direction,
    t: f64,
) -> f64 {
    let (s, tb, tc, td) = corners(ground, kind);
    let eta = damping_correction(damping);
    match direction {
        Direction::Horizontal => {
            if q <= 1.0 {
                // Se(T), equations 3.2 to 3.5.
                let plateau = ag * s * eta * 2.5;
                if t <= tb {
                    ag * s * (1.0 + t / tb * (eta * 2.5 - 1.0))
                } else if t <= tc {
                    plateau
                } else if t <= td {
                    plateau * tc / t
                } else {
                    plateau * tc * td / (t * t)
                }
            } else {
                // Sd(T), equations 3.13 to 3.16, with the lower bound β = 0.2.
                let floor = 0.2 * ag;
                let plateau = ag * s * 2.5 / q;
                if t <= tb {
                    ag * s * (2.0 / 3.0 + t / tb * (2.5 / q - 2.0 / 3.0))
                } else if t <= tc {
                    plateau
                } else if t <= td {
                    (plateau * tc / t).max(floor)
                } else {
                    (plateau * tc * td / (t * t)).max(floor)
                }
            }
        }
        Direction::Vertical => {
            // Equations 3.8 to 3.11 with the parameters of table 3.4 (S = 1), and for the design
            // spectrum the same shape divided by q (the vertical behaviour factor is at most 1.5
            // in the standard; it is left to the caller).
            let (ratio, vb, vc, vd) = match kind {
                Kind::One => (0.9, 0.05, 0.15, 1.0),
                Kind::Two => (0.45, 0.05, 0.15, 1.0),
            };
            let avg = ratio * ag;
            let q = q.max(1.0);
            let value = if t <= vb {
                avg * (1.0 + t / vb * (eta * 3.0 - 1.0))
            } else if t <= vc {
                avg * eta * 3.0
            } else if t <= vd {
                avg * eta * 3.0 * vc / t
            } else {
                avg * eta * 3.0 * vc * vd / (t * t)
            };
            value / q
        }
    }
}

/// How the peaks of the modes are put together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Combination {
    /// The square root of the sum of squares: for modes whose frequencies are well apart.
    Srss,
    /// The complete quadratic combination, which counts the correlation of close modes.
    Cqc {
        /// The damping ratio of every mode (1 is critical).
        damping: f64,
    },
}

/// The correlation coefficient of two modes of circular frequencies `wi` and `wj` and damping
/// `damping` (Der Kiureghian): 1 for equal frequencies, falling off as they move apart.
pub fn correlation(wi: f64, wj: f64, damping: f64) -> f64 {
    if !(wi > 0.0 && wj > 0.0) {
        return 0.0;
    }
    let r = wj / wi;
    let z = damping;
    let num = 8.0 * z * z * (1.0 + r) * r.powf(1.5);
    let den = (1.0 - r * r).powi(2) + 4.0 * z * z * r * (1.0 + r).powi(2);
    if den <= 0.0 {
        1.0
    } else {
        (num / den).clamp(0.0, 1.0)
    }
}

/// What one mode does under the spectrum.
#[derive(Debug, Clone, PartialEq)]
pub struct ModeResponse {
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
    /// The effective modal mass in the direction of the motion (kg).
    pub effective_mass: f64,
    /// The effective modal mass over the total mass.
    pub mass_ratio: f64,
    /// The base shear of the mode: the effective mass times the acceleration (N).
    pub base_shear: f64,
    /// The displacements of the structure at the peak of the mode (m, m, rad), with sign.
    pub shape: Vec<[f64; 3]>,
}

/// The combined peak internal forces along one member.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberEnvelope {
    /// Positions along the member (m).
    pub x: Vec<f64>,
    /// The combined axial force (N), always zero or more.
    pub n: Vec<f64>,
    /// The combined shear (N).
    pub v: Vec<f64>,
    /// The combined bending moment (N·m).
    pub m: Vec<f64>,
    /// The largest values: axial force, shear and moment.
    pub largest: [f64; 3],
}

/// The result of a response-spectrum analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct Seismic {
    /// The modes taken, with what each one does.
    pub modes: Vec<ModeResponse>,
    /// The combined peak displacement of every node (m, m, rad), all zero or more.
    pub displacements: Vec<[f64; 3]>,
    /// The combined peak reaction at the supports: node, and Fx, Fy, Mz.
    pub reactions: Vec<(usize, [f64; 3])>,
    /// The combined base shear in the direction of the motion (N).
    pub base_shear: f64,
    /// The weight of the structure, its mass times `g` (N).
    pub weight: f64,
    /// The combined peak internal forces of every member.
    pub members: Vec<MemberEnvelope>,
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
/// and the base shear, in the order [`analyse`] puts them back.
fn flatten(solution: &crate::solver::Solution, direction: Direction) -> Vec<f64> {
    let mut out = Vec::new();
    for d in &solution.displacements {
        out.extend_from_slice(d);
    }
    let mut shear = 0.0;
    for r in &solution.reactions {
        out.extend_from_slice(&r.f);
        shear += r.f[direction.index()];
    }
    for m in &solution.members {
        out.extend_from_slice(&m.diagram.n);
        out.extend_from_slice(&m.diagram.v);
        out.extend_from_slice(&m.diagram.m);
    }
    out.push(shear);
    out
}

/// The peak response of the model to a ground motion along one axis.
///
/// The loads of the model are ignored: this is the structure's answer to the ground alone. The
/// lowest `modes` natural modes are used (at most [`crate::modal::MAX_MODES`]).
pub fn analyse(
    model: &Model,
    spectrum: &Spectrum,
    direction: Direction,
    combination: Combination,
    modes: usize,
) -> Result<Seismic> {
    check_inputs(spectrum, combination)?;
    let found = modal(model, modes)?;
    let asm = assemble(model)?;
    let nn = model.nodes.len();
    let n = 3 * nn;
    let axis = direction.index();
    let mut base = model.clone();
    base.member_loads.clear();
    let mut responses = Vec::new();
    let mut flats: Vec<Vec<f64>> = Vec::new();
    let mut omegas = Vec::new();
    let mut template = None;
    let mut captured = 0.0;
    for mode in &found.modes {
        let phi: Vec<f64> = mode.shape.iter().flatten().copied().collect();
        let m_phi: Vec<f64> = (0..n)
            .map(|i| (0..n).map(|j| asm.m[i * n + j] * phi[j]).sum())
            .collect();
        let modal_mass: f64 = phi.iter().zip(&m_phi).map(|(p, m)| p * m).sum();
        if !(modal_mass.is_finite() && modal_mass > 0.0) {
            continue;
        }
        // φᵀ M r, with r one along the axis of the motion at every node.
        let influence: f64 = (0..nn).map(|node| m_phi[3 * node + axis]).sum();
        let gamma = influence / modal_mass;
        let sa = spectrum.acceleration(mode.period, direction);
        base.node_loads = (0..nn)
            .map(|node| NodeLoad {
                node,
                f: [
                    m_phi[3 * node] * gamma * sa,
                    m_phi[3 * node + 1] * gamma * sa,
                    m_phi[3 * node + 2] * gamma * sa,
                ],
            })
            .filter(|l| l.f.iter().any(|v| *v != 0.0))
            .collect();
        let solution = solve(&base)?;
        let flat = flatten(&solution, direction);
        if template.is_none() {
            template = Some(solution.clone());
        }
        let effective_mass = mode.effective_mass[axis];
        responses.push(ModeResponse {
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
        captured += mode.mass_ratio[axis];
        omegas.push(mode.omega);
        flats.push(flat);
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
    let displacements: Vec<[f64; 3]> = (0..nn)
        .map(|_| {
            let c = take(3);
            [c[0], c[1], c[2]]
        })
        .collect();
    let reactions: Vec<(usize, [f64; 3])> = template
        .reactions
        .iter()
        .map(|r| {
            let c = take(3);
            (r.node, [c[0], c[1], c[2]])
        })
        .collect();
    let mut members = Vec::new();
    for m in &template.members {
        let len = m.diagram.x.len();
        let nf = take(len).to_vec();
        let vf = take(len).to_vec();
        let mf = take(len).to_vec();
        let top = |v: &[f64]| v.iter().copied().fold(0.0_f64, f64::max);
        members.push(MemberEnvelope {
            x: m.diagram.x.clone(),
            largest: [top(&nf), top(&vf), top(&mf)],
            n: nf,
            v: vf,
            m: mf,
        });
    }
    let base_shear = take(1).first().copied().unwrap_or(0.0);
    let mut largest = (0, 0.0);
    for (i, d) in displacements.iter().enumerate() {
        let s = d[0].hypot(d[1]);
        if s > largest.1 {
            largest = (i, s);
        }
    }
    let periods: Vec<f64> = responses.iter().map(|r| r.period).collect();
    let has_mass_in_members = model.materials.iter().any(|m| m.density > 0.0);
    let notes = closing_notes(
        found.notes,
        captured,
        has_mass_in_members,
        &periods,
        combination,
    );
    Ok(Seismic {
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

/// Whether the spectrum and the combination rule are usable.
pub(crate) fn check_inputs(spectrum: &Spectrum, combination: Combination) -> Result<()> {
    spectrum.check()?;
    if let Combination::Cqc { damping } = combination
        && !(damping.is_finite() && (0.0..=MAX_DAMPING).contains(&damping))
    {
        return Err(Error::Invalid(format!(
            "The damping ratio of the combination must be between 0 and {MAX_DAMPING}"
        )));
    }
    Ok(())
}

/// The notes every seismic result ends with: how much of the mass the modes carry, where the
/// member mass acts, and whether close periods call for the CQC rule.
pub(crate) fn closing_notes(
    mut notes: Vec<String>,
    captured: f64,
    has_member_mass: bool,
    periods: &[f64],
    combination: Combination,
) -> Vec<String> {
    if captured < 0.9 {
        notes.push(format!(
            "The modes used carry {:.0} % of the mass in this direction: the standard asks for 90 %, use more modes.",
            100.0 * captured
        ));
    }
    if has_member_mass {
        notes.push(
            "The mass of the members acts at their nodes: between nodes the diagrams follow the end forces."
                .into(),
        );
    }
    if let Combination::Srss = combination
        && periods.windows(2).any(|w| w[1] > 0.0 && w[0] / w[1] < 1.1)
    {
        notes.push(
            "Two modes have periods within 10 % of each other: the complete quadratic combination is the right one."
                .into(),
        );
    }
    notes
}

/// The modal peaks put together, element by element.
pub(crate) fn combine(values: &[Vec<f64>], omegas: &[f64], combination: Combination) -> Vec<f64> {
    let len = values.first().map_or(0, Vec::len);
    let k = values.len();
    let rho = |i: usize, j: usize| match combination {
        Combination::Srss => f64::from(u8::from(i == j)),
        Combination::Cqc { damping } => {
            if i == j {
                1.0
            } else {
                correlation(omegas[i], omegas[j], damping)
            }
        }
    };
    let weights: Vec<f64> = (0..k * k).map(|ij| rho(ij / k, ij % k)).collect();
    (0..len)
        .map(|e| {
            let mut sum = 0.0;
            for i in 0..k {
                for j in 0..k {
                    let w = weights[i * k + j];
                    if w != 0.0 {
                        sum += w * values[i][e] * values[j][e];
                    }
                }
            }
            sum.max(0.0).sqrt()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::parse;

    fn ec(ground: Ground, kind: Kind, damping: f64, q: f64) -> Spectrum {
        Spectrum::Eurocode {
            acceleration: 2.0,
            ground,
            kind,
            damping,
            behaviour: q,
        }
    }

    #[test]
    fn the_elastic_spectrum_follows_the_four_branches_of_the_standard() {
        // Type 1, ground B: S = 1.2, TB = 0.15, TC = 0.5, TD = 2.0.
        let s = ec(Ground::B, Kind::One, 0.05, 1.0);
        let h = Direction::Horizontal;
        let (ag, soil) = (2.0, 1.2);
        assert!((s.acceleration(0.0, h) - ag * soil).abs() < 1e-12);
        assert!((s.acceleration(0.15, h) - ag * soil * 2.5).abs() < 1e-12);
        assert!((s.acceleration(0.075, h) - ag * soil * 1.75).abs() < 1e-12);
        assert!((s.acceleration(0.5, h) - ag * soil * 2.5).abs() < 1e-12);
        assert!((s.acceleration(1.0, h) - ag * soil * 2.5 * 0.5).abs() < 1e-12);
        assert!((s.acceleration(2.0, h) - ag * soil * 2.5 * 0.25).abs() < 1e-12);
        assert!((s.acceleration(4.0, h) - ag * soil * 2.5 * 0.5 * 2.0 / 16.0).abs() < 1e-12);
    }

    #[test]
    fn damping_scales_the_plateau_by_the_correction_of_the_standard() {
        assert!((damping_correction(0.05) - 1.0).abs() < 1e-12);
        let eta = (10.0_f64 / 15.0).sqrt();
        assert!((damping_correction(0.10) - eta).abs() < 1e-12);
        assert!((damping_correction(0.5) - 0.55).abs() < 1e-12);
        let s = ec(Ground::A, Kind::One, 0.10, 1.0);
        assert!((s.acceleration(0.3, Direction::Horizontal) - 2.0 * eta * 2.5).abs() < 1e-12);
    }

    #[test]
    fn the_design_spectrum_divides_the_plateau_by_q_and_keeps_its_floor() {
        let s = ec(Ground::C, Kind::One, 0.05, 4.0);
        let h = Direction::Horizontal;
        let soil = 1.15;
        assert!((s.acceleration(0.0, h) - 2.0 * soil * 2.0 / 3.0).abs() < 1e-12);
        assert!((s.acceleration(0.3, h) - 2.0 * soil * 2.5 / 4.0).abs() < 1e-12);
        // Far down the long-period branch the floor 0.2 ag holds.
        assert!((s.acceleration(10.0, h) - 0.2 * 2.0).abs() < 1e-12);
        // And it is continuous at TB.
        let at = s.acceleration(0.2, h);
        assert!((s.acceleration(0.2 + 1e-9, h) - at).abs() < 1e-6);
    }

    #[test]
    fn the_vertical_spectrum_starts_at_its_share_of_the_horizontal_acceleration() {
        let s = ec(Ground::B, Kind::One, 0.05, 1.0);
        let v = Direction::Vertical;
        assert!((s.acceleration(0.0, v) - 0.9 * 2.0).abs() < 1e-12);
        assert!((s.acceleration(0.1, v) - 0.9 * 2.0 * 3.0).abs() < 1e-12);
        assert!((s.acceleration(0.5, v) - 0.9 * 2.0 * 3.0 * 0.15 / 0.5).abs() < 1e-12);
    }

    #[test]
    fn a_table_is_read_by_straight_lines_and_held_at_its_ends() {
        let s = Spectrum::Table(vec![[0.1, 2.0], [0.5, 6.0], [1.5, 3.0]]);
        let h = Direction::Horizontal;
        assert!(s.check().is_ok());
        assert_eq!(s.acceleration(0.0, h), 2.0);
        assert!((s.acceleration(0.3, h) - 4.0).abs() < 1e-12);
        assert!((s.acceleration(1.0, h) - 4.5).abs() < 1e-12);
        assert_eq!(s.acceleration(9.0, h), 3.0);
    }

    #[test]
    fn bad_spectra_are_refused_with_a_reason() {
        for s in [
            Spectrum::Table(vec![]),
            Spectrum::Table(vec![[0.5, 1.0], [0.5, 2.0]]),
            Spectrum::Table(vec![[0.1, f64::NAN]]),
            Spectrum::Table(vec![[-1.0, 1.0]]),
            ec(Ground::A, Kind::One, 0.05, 0.5),
            ec(Ground::A, Kind::One, 2.0, 1.0),
            Spectrum::Eurocode {
                acceleration: f64::INFINITY,
                ground: Ground::A,
                kind: Kind::One,
                damping: 0.05,
                behaviour: 1.0,
            },
        ] {
            assert!(s.check().is_err(), "{s:?}");
        }
    }

    #[test]
    fn the_correlation_is_one_for_equal_frequencies_and_falls_off_symmetrically() {
        assert!((correlation(10.0, 10.0, 0.05) - 1.0).abs() < 1e-12);
        let near = correlation(10.0, 10.5, 0.05);
        let far = correlation(10.0, 30.0, 0.05);
        assert!(near > 0.5 && near < 1.0, "{near}");
        assert!(far < 0.02, "{far}");
        assert!((correlation(10.0, 12.0, 0.05) - correlation(12.0, 10.0, 0.05)).abs() < 1e-12);
    }

    /// A weightless cantilever of 2 m with a mass of 100 kg at its tip.
    const TIP: &str = "material Light e=210 rho=0\nsection S rect b=50 h=100\n\
        node A 0 0\nnode B 2 0\nmember AB A B\nsupport A fixed\nmass B m=100\n";

    #[test]
    fn a_mass_on_a_cantilever_moves_by_the_spectral_displacement_and_shears_by_m_times_sa() {
        let model = parse(TIP).unwrap();
        let a = 3.0;
        let flat = Spectrum::Table(vec![[0.0, a], [10.0, a]]);
        let out = analyse(&model, &flat, Direction::Vertical, Combination::Srss, 4).unwrap();
        // k = 3EI/L³ with I = b h³/12 = 4.1667e-6 m⁴.
        let k = 3.0 * 210e9 * (0.05 * 0.1_f64.powi(3) / 12.0) / 8.0;
        let tip = out.displacements[1][1];
        assert!(
            (tip - a * 100.0 / k).abs() < 1e-9 * (a * 100.0 / k),
            "{tip}"
        );
        assert!(
            (out.base_shear - 100.0 * a).abs() < 1e-6,
            "{}",
            out.base_shear
        );
        // The moment at the foot is the shear times the arm.
        let foot = out.members[0].m.first().copied().unwrap();
        assert!((foot - 100.0 * a * 2.0).abs() < 1e-6 * 600.0, "{foot}");
        assert!((out.mass_captured - 1.0).abs() < 1e-6);
    }

    /// Two floors of a frame, with a mass on each beam.
    const FRAME: &str = "material Steel e=210 rho=0\nsection C rect b=200 h=300\n\
        section B rect b=200 h=400\n\
        node A 0 0\nnode B 6 0\nnode C 0 3\nnode D 6 3\nnode E 0 6\nnode F 6 6\n\
        member c1 A C\nmember c2 B D\nmember c3 C E\nmember c4 D F\nmember b1 C D\nmember b2 E F\n\
        support A fixed\nsupport B fixed\nmass C m=8000\nmass D m=8000\nmass E m=5000\nmass F m=5000\n";

    #[test]
    fn the_reactions_carry_the_effective_mass_times_the_acceleration_of_every_mode() {
        let model = parse(FRAME).unwrap();
        let spectrum = ec(Ground::B, Kind::One, 0.05, 1.0);
        let out = analyse(
            &model,
            &spectrum,
            Direction::Horizontal,
            Combination::Srss,
            6,
        )
        .unwrap();
        assert!(out.modes.len() >= 3);
        // The SRSS of the reactions is the SRSS of the modal base shears m_eff Sa, which is a
        // statement about the support reactions and the modal masses made independently.
        let want = out
            .modes
            .iter()
            .map(|m| m.base_shear * m.base_shear)
            .sum::<f64>()
            .sqrt();
        assert!(
            (out.base_shear - want).abs() < 1e-6 * want,
            "{} vs {want}",
            out.base_shear
        );
    }

    #[test]
    fn the_combination_lies_between_the_largest_mode_and_the_sum_of_them() {
        let model = parse(FRAME).unwrap();
        let spectrum = ec(Ground::C, Kind::One, 0.05, 1.0);
        let srss = analyse(
            &model,
            &spectrum,
            Direction::Horizontal,
            Combination::Srss,
            6,
        )
        .unwrap();
        let cqc = analyse(
            &model,
            &spectrum,
            Direction::Horizontal,
            Combination::Cqc { damping: 0.05 },
            6,
        )
        .unwrap();
        let biggest = srss.modes.iter().map(|m| m.base_shear).fold(0.0, f64::max);
        let sum: f64 = srss.modes.iter().map(|m| m.base_shear).sum();
        assert!(srss.base_shear >= biggest - 1e-6 && srss.base_shear <= sum + 1e-6);
        // Well-separated modes: the two combinations agree closely.
        assert!((cqc.base_shear - srss.base_shear).abs() < 0.05 * srss.base_shear);
        assert!(srss.mass_captured > 0.9, "{}", srss.mass_captured);
    }

    #[test]
    fn equal_modes_add_up_with_cqc_and_in_quadrature_with_srss() {
        let omegas = [10.0, 10.0];
        let values = vec![vec![3.0], vec![4.0]];
        let srss = combine(&values, &omegas, Combination::Srss);
        let cqc = combine(&values, &omegas, Combination::Cqc { damping: 0.05 });
        assert!((srss[0] - 5.0).abs() < 1e-12);
        assert!((cqc[0] - 7.0).abs() < 1e-12);
        // Opposite signs cancel in CQC.
        let opposite = combine(
            &[vec![3.0], vec![-3.0]],
            &omegas,
            Combination::Cqc { damping: 0.05 },
        );
        assert!(opposite[0] < 1e-6);
    }

    #[test]
    fn a_model_without_mass_or_a_bad_setting_comes_back_as_an_error() {
        let model = parse(&TIP.replace("mass B m=100\n", "")).unwrap();
        let s = Spectrum::seeded();
        assert!(analyse(&model, &s, Direction::Horizontal, Combination::Srss, 3).is_err());
        let model = parse(TIP).unwrap();
        assert!(
            analyse(
                &model,
                &s,
                Direction::Horizontal,
                Combination::Cqc { damping: f64::NAN },
                3
            )
            .is_err()
        );
        assert!(analyse(&model, &s, Direction::Horizontal, Combination::Srss, 0).is_err());
        assert!(
            analyse(
                &model,
                &Spectrum::Table(vec![]),
                Direction::Horizontal,
                Combination::Srss,
                3
            )
            .is_err()
        );
    }
}
