// SPDX-License-Identifier: GPL-3.0-or-later
//! Dynamic response of a structure in time, by mode superposition.
//!
//! The loads of the model are taken as a pattern: the static solution is the shape the structure
//! takes when they act slowly. A time function `g(t)` scales the pattern (a suddenly applied
//! load, a ramp, a harmonic force, a pulse) and the structure answers with its natural modes,
//! each one a single-degree-of-freedom oscillator with the damping ratio asked for.
//!
//! With the modes `φᵢ` of `K φ = ω² M φ`, the static displacement `u` has the modal coordinates
//! `aᵢ = φᵢᵀ M u / φᵢᵀ M φᵢ` (because `φᵢᵀ K u = ωᵢ² φᵢᵀ M u`), and each mode obeys
//! `q̈ + 2 ξ ω q̇ + ω² q = ω² aᵢ g(t)`, so that a load held for ever settles at `q = aᵢ` and the
//! sum of the modes is the static solution. The oscillators are integrated exactly for a load
//! that varies linearly inside each step (the recurrence of Chopra, *Dynamics of Structures*,
//! §5.2), so the step is chosen for the shape of the load and not for stability.
//!
//! Only the modes the model has mass for take part, the lowest [`Excitation::modes`] of them:
//! the part of the load on the rest follows it without inertia and is missing from the answer,
//! which is reported through the cumulative mass and a note when it matters.
#![allow(clippy::indexing_slicing)]

use std::f64::consts::{PI, TAU};

use crate::modal::{assemble, modal};
use crate::model::Model;
use crate::solver::Solution;
use crate::{Error, Result};

/// The most time steps a response has.
pub const MAX_STEPS: usize = 4000;
/// The most numbers (steps times nodes times three) a response keeps.
pub const MAX_VALUES: usize = 4_000_000;
/// The largest damping ratio accepted (1 is critical).
pub const MAX_DAMPING: f64 = 0.99;

/// How the pattern of loads changes in time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pulse {
    /// Applied at once at `t = 0` and kept.
    Step,
    /// Grows linearly to the full load in `rise` seconds and is kept.
    Ramp {
        /// The rise time (s).
        rise: f64,
    },
    /// `sin(2π f t)`: a force that alternates.
    Harmonic {
        /// The frequency (Hz).
        frequency: f64,
    },
    /// Half a sine wave of `duration` seconds, then nothing.
    HalfSine {
        /// How long it lasts (s).
        duration: f64,
    },
    /// The full load for `duration` seconds, then nothing.
    Rectangular {
        /// How long it lasts (s).
        duration: f64,
    },
    /// No load at all: the structure is let go from its statically deformed shape.
    Release,
}

impl Pulse {
    /// The factor on the pattern at time `t` (s).
    pub fn factor(self, t: f64) -> f64 {
        match self {
            Pulse::Step => 1.0,
            Pulse::Ramp { rise } => {
                if rise > 0.0 {
                    (t / rise).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }
            Pulse::Harmonic { frequency } => (TAU * frequency * t).sin(),
            Pulse::HalfSine { duration } => {
                if t < duration {
                    (PI * t / duration).sin()
                } else {
                    0.0
                }
            }
            Pulse::Rectangular { duration } => {
                if t < duration {
                    1.0
                } else {
                    0.0
                }
            }
            Pulse::Release => 0.0,
        }
    }

    /// Whether the numbers of the pulse are usable, and what is wrong when they are not.
    fn check(self) -> Result<()> {
        let (v, what) = match self {
            Pulse::Ramp { rise } => (rise, "The rise time of the load must be a positive number"),
            Pulse::Harmonic { frequency } => (
                frequency,
                "The frequency of the load must be a positive number",
            ),
            Pulse::HalfSine { duration } | Pulse::Rectangular { duration } => (
                duration,
                "The duration of the pulse must be a positive number",
            ),
            Pulse::Step | Pulse::Release => return Ok(()),
        };
        if v.is_finite() && v > 0.0 {
            Ok(())
        } else {
            Err(Error::Invalid(what.into()))
        }
    }
}

/// What to apply and for how long.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Excitation {
    /// How the loads of the model change in time.
    pub pulse: Pulse,
    /// The damping ratio of every mode (0 for none, 1 is critical); 0 to [`MAX_DAMPING`].
    pub damping: f64,
    /// How long to follow the structure (s).
    pub duration: f64,
    /// How many steps (2 to [`MAX_STEPS`]).
    pub steps: usize,
    /// How many of the lowest modes to use (1 to [`crate::modal::MAX_MODES`]).
    pub modes: usize,
}

/// A response in time.
#[derive(Debug, Clone, PartialEq)]
pub struct Dynamic {
    /// The times of the steps (s), from 0.
    pub times: Vec<f64>,
    /// The factor on the pattern of loads at each time.
    pub load: Vec<f64>,
    /// The displacements at each time: for every node, horizontal (m), vertical (m), rotation (rad).
    pub displacements: Vec<Vec<[f64; 3]>>,
    /// The static displacements under the whole pattern.
    pub statics: Vec<[f64; 3]>,
    /// For every node, the largest translation it reaches at any time (m).
    pub peaks: Vec<f64>,
    /// The node that moves the most, the time it does (s) and how much (m).
    pub peak: (usize, f64, f64),
    /// The peak over the static displacement of that node, when it moves statically.
    pub amplification: Option<f64>,
    /// Frequency of every mode used (Hz).
    pub frequencies: Vec<f64>,
    /// The mass of the modes used over the whole mass, horizontal and vertical.
    pub mass_captured: [f64; 2],
    /// Things the engineer should know.
    pub notes: Vec<String>,
}

/// The coefficients that carry an oscillator over one step.
struct Step {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    a1: f64,
    b1: f64,
    c1: f64,
    d1: f64,
}

impl Step {
    /// For `q̈ + 2ξω q̇ + ω² q = p(t)` with `p` linear inside a step of `dt` seconds.
    fn new(omega: f64, xi: f64, dt: f64) -> Self {
        let k = omega * omega;
        let s = (1.0 - xi * xi).sqrt();
        let wd = omega * s;
        let e = (-xi * omega * dt).exp();
        let (sin, cos) = (wd * dt).sin_cos();
        let r = xi / s;
        let a = e * (r * sin + cos);
        let b = e * sin / wd;
        let c = (2.0 * xi / (omega * dt)
            + e * (((1.0 - 2.0 * xi * xi) / (wd * dt) - r) * sin
                - (1.0 + 2.0 * xi / (omega * dt)) * cos))
            / k;
        let d = (1.0 - 2.0 * xi / (omega * dt)
            + e * ((2.0 * xi * xi - 1.0) / (wd * dt) * sin + 2.0 * xi / (omega * dt) * cos))
            / k;
        let a1 = -e * omega / s * sin;
        let b1 = e * (cos - r * sin);
        let c1 = (-1.0 / dt + e * ((omega / s + xi / (dt * s)) * sin + cos / dt)) / k;
        let d1 = (1.0 - e * (r * sin + cos)) / (k * dt);
        Step {
            a,
            b,
            c,
            d,
            a1,
            b1,
            c1,
            d1,
        }
    }
}

/// The displacement of one oscillator `q̈ + 2ξω q̇ + ω² q = p(t)` at the times `0, dt, 2 dt…`,
/// from `q0` and `v0` at `t = 0`, for a load `p` given at those times and linear in between.
///
/// `omega` and `dt` must be positive and `damping` below 1.
pub fn oscillator(omega: f64, damping: f64, dt: f64, load: &[f64], q0: f64, v0: f64) -> Vec<f64> {
    let step = Step::new(omega, damping, dt);
    let mut out = Vec::with_capacity(load.len());
    let (mut q, mut v) = (q0, v0);
    for (i, &p) in load.iter().enumerate() {
        out.push(q);
        let Some(&next) = load.get(i + 1) else {
            break;
        };
        let nq = step.a * q + step.b * v + step.c * p + step.d * next;
        let nv = step.a1 * q + step.b1 * v + step.c1 * p + step.d1 * next;
        q = nq;
        v = nv;
    }
    out
}

/// The response of the model to the pattern of its loads, changing in time as asked.
///
/// `solution` is the static solution of the same model.
pub fn respond(model: &Model, solution: &Solution, excitation: &Excitation) -> Result<Dynamic> {
    let Excitation {
        pulse,
        damping,
        duration,
        steps,
        modes,
    } = *excitation;
    pulse.check()?;
    if !(damping.is_finite() && (0.0..=MAX_DAMPING).contains(&damping)) {
        return Err(Error::Invalid(format!(
            "The damping ratio must be between 0 and {MAX_DAMPING}"
        )));
    }
    if !(duration.is_finite() && duration > 0.0) {
        return Err(Error::Invalid(
            "The time to follow must be a positive number of seconds".into(),
        ));
    }
    if !(2..=MAX_STEPS).contains(&steps) {
        return Err(Error::Invalid(format!(
            "Use between 2 and {MAX_STEPS} time steps, got {steps}"
        )));
    }
    let nn = model.nodes.len();
    if solution.displacements.len() != nn {
        return Err(Error::Invalid(
            "The solution does not belong to this model".into(),
        ));
    }
    if steps.saturating_mul(nn).saturating_mul(3) > MAX_VALUES {
        return Err(Error::Invalid(format!(
            "{steps} steps of {nn} nodes are too many to keep: use fewer steps"
        )));
    }
    let found = modal(model, modes)?;
    let asm = assemble(model)?;
    let n = 3 * nn;
    let u: Vec<f64> = solution.displacements.iter().flatten().copied().collect();
    // M u, once.
    let mu: Vec<f64> = (0..n)
        .map(|i| (0..n).map(|j| asm.m[i * n + j] * u[j]).sum())
        .collect();
    let dt = duration / (steps - 1) as f64;
    let times: Vec<f64> = (0..steps).map(|i| i as f64 * dt).collect();
    let factor: Vec<f64> = times.iter().map(|&t| pulse.factor(t)).collect();
    let mut displacements = vec![vec![[0.0; 3]; nn]; steps];
    let mut frequencies = Vec::new();
    let mut captured = [0.0; 2];
    for mode in &found.modes {
        let phi: Vec<f64> = mode.shape.iter().flatten().copied().collect();
        let m_phi: Vec<f64> = (0..n)
            .map(|i| (0..n).map(|j| asm.m[i * n + j] * phi[j]).sum())
            .collect();
        let modal_mass: f64 = phi.iter().zip(&m_phi).map(|(p, m)| p * m).sum();
        if !(modal_mass.is_finite() && modal_mass > 0.0) {
            continue;
        }
        let a = phi.iter().zip(&mu).map(|(p, m)| p * m).sum::<f64>() / modal_mass;
        let omega = mode.omega;
        let load: Vec<f64> = factor.iter().map(|g| omega * omega * a * g).collect();
        let start = if pulse == Pulse::Release { a } else { 0.0 };
        let q = oscillator(omega, damping, dt, &load, start, 0.0);
        for (row, q) in displacements.iter_mut().zip(&q) {
            for (slot, p) in row.iter_mut().flatten().zip(&phi) {
                *slot += q * p;
            }
        }
        frequencies.push(mode.frequency);
        captured[0] += mode.mass_ratio[0];
        captured[1] += mode.mass_ratio[1];
    }
    if frequencies.is_empty() {
        return Err(Error::Invalid("The model has no mode with mass".into()));
    }
    let mut peaks = vec![0.0_f64; nn];
    let mut peak = (0, 0.0, 0.0_f64);
    for (row, &t) in displacements.iter().zip(&times) {
        for (i, d) in row.iter().enumerate() {
            let size = d[0].hypot(d[1]);
            if size > peaks[i] {
                peaks[i] = size;
            }
            if size > peak.2 {
                peak = (i, t, size);
            }
        }
    }
    let at_peak = solution
        .displacements
        .get(peak.0)
        .map_or(0.0, |d| d[0].hypot(d[1]));
    let biggest_static = solution.max_displacement().1;
    let amplification =
        (biggest_static > 0.0 && at_peak > 1e-9 * biggest_static).then_some(peak.2 / at_peak);
    let mut notes = found.notes;
    let lowest = found.modes.first().map_or(0.0, |m| m.period);
    if lowest > 0.0 && duration < lowest {
        notes.push(format!(
            "The time followed ({duration:.3} s) is shorter than the longest period ({lowest:.3} s)."
        ));
    }
    // The recurrence is exact for a load that is linear inside a step, so a step only has to be
    // short enough to draw the load itself.
    let quickest = match pulse {
        Pulse::Harmonic { frequency } => Some(1.0 / frequency),
        Pulse::HalfSine { duration } | Pulse::Rectangular { duration } => Some(duration),
        Pulse::Ramp { rise } => Some(rise),
        Pulse::Step | Pulse::Release => None,
    };
    if quickest.is_some_and(|scale| dt > scale / 8.0) {
        notes.push(format!(
            "The step ({dt:.4} s) is long for how fast the load changes: it is followed coarsely."
        ));
    }
    if found.total_mass > 0.0 && captured[0].max(captured[1]) < 0.8 {
        notes.push("The modes used carry less than 80 % of the mass: ask for more modes.".into());
    }
    Ok(Dynamic {
        times,
        load: factor,
        displacements,
        statics: solution.displacements.clone(),
        peaks,
        peak,
        amplification,
        frequencies,
        mass_captured: captured,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::solve;
    use crate::text::parse;

    fn load_of(pulse: Pulse, dt: f64, n: usize) -> Vec<f64> {
        (0..n).map(|i| pulse.factor(i as f64 * dt)).collect()
    }

    #[test]
    fn an_undamped_step_is_one_minus_cosine() {
        let omega = 7.0;
        for (dt, n) in [(0.01, 300), (0.2, 40)] {
            let load = load_of(Pulse::Step, dt, n);
            let p: Vec<f64> = load.iter().map(|g| omega * omega * g).collect();
            let q = oscillator(omega, 0.0, dt, &p, 0.0, 0.0);
            for (i, v) in q.iter().enumerate() {
                let want = 1.0 - (omega * i as f64 * dt).cos();
                assert!((v - want).abs() < 1e-9, "dt={dt} i={i}: {v} vs {want}");
            }
        }
    }

    #[test]
    fn a_damped_step_settles_at_the_static_value_as_the_closed_form_says() {
        let (omega, xi, dt) = (5.0, 0.1, 0.05);
        let p = vec![omega * omega; 400];
        let q = oscillator(omega, xi, dt, &p, 0.0, 0.0);
        let s = (1.0 - xi * xi).sqrt();
        let wd = omega * s;
        for (i, v) in q.iter().enumerate() {
            let t = i as f64 * dt;
            let want = 1.0 - (-xi * omega * t).exp() * ((wd * t).cos() + xi / s * (wd * t).sin());
            assert!((v - want).abs() < 1e-9, "t={t}: {v} vs {want}");
        }
        assert!((q[399] - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_force_at_resonance_grows_as_the_closed_form_says() {
        // q'' + w² q = w² sin(w t): q = (sin wt − wt cos wt) / 2, from rest.
        let omega = 6.0;
        let dt = 0.002;
        let pulse = Pulse::Harmonic {
            frequency: omega / TAU,
        };
        let load: Vec<f64> = load_of(pulse, dt, 3000)
            .iter()
            .map(|g| omega * omega * g)
            .collect();
        let q = oscillator(omega, 0.0, dt, &load, 0.0, 0.0);
        for i in [500, 1500, 2999] {
            let t = i as f64 * dt;
            let want = 0.5 * ((omega * t).sin() - omega * t * (omega * t).cos());
            assert!((q[i] - want).abs() < 2e-3 * (1.0 + want.abs()), "t={t}");
        }
    }

    #[test]
    fn a_released_oscillator_swings_as_a_cosine_with_nothing_lost_when_undamped() {
        let (omega, dt) = (4.0, 0.01);
        let q = oscillator(omega, 0.0, dt, &vec![0.0; 500], 1.0, 0.0);
        for (i, v) in q.iter().enumerate() {
            assert!((v - (omega * i as f64 * dt).cos()).abs() < 1e-9);
        }
    }

    const TIP_MASS: &str = "material Light e=210 rho=0\nsection S rect b=50 h=100\n\
        node A 0 0\nnode B 2 0\nmember AB A B\nsupport A fixed\nmass B m=100\n\
        load node B fx=0 fy=-1 mz=0\n";

    fn tip(pulse: Pulse, damping: f64, duration: f64, steps: usize) -> (Dynamic, Solution) {
        let model = parse(TIP_MASS).unwrap();
        let solution = solve(&model).unwrap();
        let d = respond(
            &model,
            &solution,
            &Excitation {
                pulse,
                damping,
                duration,
                steps,
                modes: 3,
            },
        )
        .unwrap();
        (d, solution)
    }

    #[test]
    fn a_suddenly_applied_load_doubles_the_static_deflection_of_a_tip_mass() {
        let (d, s) = tip(Pulse::Step, 0.0, 2.0, 2001);
        let statics = s.displacements[1][1].abs();
        let factor = d.amplification.unwrap();
        assert!((factor - 2.0).abs() < 1e-3, "factor {factor}");
        assert!((d.peak.2 - 2.0 * statics).abs() < 1e-3 * statics);
        assert_eq!(d.peak.0, 1);
    }

    #[test]
    fn damping_lowers_the_overshoot_as_the_closed_form_says() {
        let xi = 0.2;
        let (d, _) = tip(Pulse::Step, xi, 2.0, 4000);
        let want = 1.0 + (-PI * xi / (1.0 - xi * xi).sqrt()).exp();
        let got = d.amplification.unwrap();
        assert!((got - want).abs() < 1e-3, "{got} vs {want}");
    }

    #[test]
    fn a_slow_ramp_follows_the_static_load() {
        // A rise far longer than the period lets the structure follow: no amplification.
        let (d, _) = tip(Pulse::Ramp { rise: 50.0 }, 0.0, 60.0, 3001);
        let got = d.amplification.unwrap();
        assert!((got - 1.0).abs() < 0.02, "{got}");
    }

    #[test]
    fn the_last_state_of_a_damped_step_is_the_static_state() {
        let (d, s) = tip(Pulse::Step, 0.5, 20.0, 2001);
        let last = d.displacements.last().unwrap();
        for (a, b) in last.iter().zip(&s.displacements) {
            assert!(
                (a[1] - b[1]).abs() < 1e-6 * b[1].abs().max(1e-12) + 1e-12,
                "{a:?} {b:?}"
            );
        }
    }

    #[test]
    fn a_released_structure_keeps_swinging_with_its_static_amplitude() {
        let (d, s) = tip(Pulse::Release, 0.0, 2.0, 2001);
        assert!((d.displacements[0][1][1] - s.displacements[1][1]).abs() < 1e-12);
        assert!((d.amplification.unwrap() - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_wrong_number_is_refused_with_what_is_wrong() {
        let model = parse(TIP_MASS).unwrap();
        let solution = solve(&model).unwrap();
        let base = Excitation {
            pulse: Pulse::Step,
            damping: 0.0,
            duration: 1.0,
            steps: 100,
            modes: 2,
        };
        for bad in [
            Excitation {
                damping: 1.0,
                ..base
            },
            Excitation {
                damping: f64::NAN,
                ..base
            },
            Excitation {
                duration: 0.0,
                ..base
            },
            Excitation { steps: 1, ..base },
            Excitation {
                steps: MAX_STEPS + 1,
                ..base
            },
            Excitation { modes: 0, ..base },
            Excitation {
                pulse: Pulse::Harmonic { frequency: -1.0 },
                ..base
            },
            Excitation {
                pulse: Pulse::Ramp {
                    rise: f64::INFINITY,
                },
                ..base
            },
        ] {
            assert!(respond(&model, &solution, &bad).is_err(), "{bad:?}");
        }
    }
}
