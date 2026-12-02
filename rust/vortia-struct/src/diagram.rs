// SPDX-License-Identifier: GPL-3.0-or-later
//! Internal forces and deflection along a member, from its end forces and its loads.
//!
//! Each force is found from the equilibrium of the part of the member to the left of the cut,
//! so the shear and moment are exact for the loads the model allows (piecewise linear loads,
//! point forces and moments). The deflection is the double integral of the curvature `M/EI`
//! on a fine grid, started from the displacement and rotation of the start end and corrected
//! so that it meets the displacement of the end.

use crate::element::Vec6;
use crate::model::LoadKind;

/// How many equal intervals a member is cut into (before the stations at point loads).
pub const SEGMENTS: usize = 400;

/// The diagrams of one member, at stations from the start (`x`, in metres). A point load or a
/// point moment appears as two stations at the same `x`, one on each side of the jump.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagram {
    /// Positions along the member (m).
    pub x: Vec<f64>,
    /// Axial force (N), positive in tension.
    pub n: Vec<f64>,
    /// Shear force (N), positive when the left face goes up.
    pub v: Vec<f64>,
    /// Bending moment (N·m), positive when it sags.
    pub m: Vec<f64>,
    /// Deflection along the local y (m).
    pub defl: Vec<f64>,
    /// Axial displacement along the local x (m).
    pub axial: Vec<f64>,
}

/// A value and where it occurs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Peak {
    /// The value.
    pub value: f64,
    /// Its position from the start of the member (m).
    pub at: f64,
}

/// The largest and smallest values of each quantity of a member.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extremes {
    /// Greatest axial force (tension).
    pub n_max: Peak,
    /// Smallest axial force (compression).
    pub n_min: Peak,
    /// Greatest shear.
    pub v_max: Peak,
    /// Smallest shear.
    pub v_min: Peak,
    /// Greatest moment (sagging).
    pub m_max: Peak,
    /// Smallest moment (hogging).
    pub m_min: Peak,
    /// The deflection of greatest size, with its sign.
    pub defl: Peak,
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi)
}

/// `(∫q ds, ∫q (s - x) ds)` of a linearly varying load from `from` to `to`, up to `x`.
fn distributed(w1: f64, w2: f64, from: f64, to: f64, x: f64) -> (f64, f64) {
    let d = to - from;
    let t = clamp(x - from, 0.0, d);
    let k = (w2 - w1) / d;
    let force = w1 * t + k * t * t / 2.0;
    let first = from * force + w1 * t * t / 2.0 + k * t * t * t / 3.0;
    (force, first - x * force)
}

/// Axial force, shear and moment at `x`; `after` says which side of a jump to give.
fn internal(f: Vec6, loads: &[LoadKind], x: f64, after: bool) -> (f64, f64, f64) {
    let reached = |a: f64| a < x || (after && a <= x);
    let mut n = -f[0];
    let mut v = f[1];
    let mut m = -f[2] + x * f[1];
    for load in loads {
        match *load {
            LoadKind::Distributed { w1, w2, from, to } => {
                let (force, moment) = distributed(w1, w2, from, to, x);
                v += force;
                m -= moment;
            }
            LoadKind::Point { p, a } if reached(a) => {
                v += p;
                m -= p * (a - x);
            }
            LoadKind::Moment { m: mo, a } if reached(a) => m -= mo,
            LoadKind::AxialUniform { q } => n -= q * x,
            LoadKind::AxialPoint { p, a } if reached(a) => n -= p,
            _ => {}
        }
    }
    (n, v, m)
}

/// Builds the diagrams of a member of length `l`.
///
/// `f` are the forces the ends exert on the member, `u` its local end displacements (with the
/// released rotations already recovered), `ei` and `ea` its bending and axial stiffness.
pub fn member_diagram(l: f64, ei: f64, ea: f64, f: Vec6, u: Vec6, loads: &[LoadKind]) -> Diagram {
    // Stations: even steps, and both sides of every jump.
    let mut jumps: Vec<f64> = loads
        .iter()
        .filter_map(|load| match *load {
            LoadKind::Point { a, .. }
            | LoadKind::Moment { a, .. }
            | LoadKind::AxialPoint { a, .. } => Some(a),
            _ => None,
        })
        .collect();
    jumps.sort_by(|a, b| a.total_cmp(b));
    jumps.dedup();
    let mut stations: Vec<(f64, bool)> = Vec::with_capacity(SEGMENTS + 1 + 2 * jumps.len());
    for i in 0..=SEGMENTS {
        let x = l * i as f64 / SEGMENTS as f64;
        if !jumps.contains(&x) {
            stations.push((x, true));
        }
    }
    for &a in &jumps {
        stations.push((a, false));
        stations.push((a, true));
    }
    stations.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));

    let count = stations.len();
    let mut d = Diagram {
        x: Vec::with_capacity(count),
        n: Vec::with_capacity(count),
        v: Vec::with_capacity(count),
        m: Vec::with_capacity(count),
        defl: Vec::with_capacity(count),
        axial: Vec::with_capacity(count),
    };
    for &(x, after) in &stations {
        let (n, v, m) = internal(f, loads, x, after);
        d.x.push(x);
        d.n.push(n);
        d.v.push(v);
        d.m.push(m);
    }
    // Integrate the curvature twice (trapezoids) and the axial strain once.
    let mut slope = u[2];
    let mut defl = u[1];
    let mut axial = u[0];
    let mut prev: Option<(f64, f64, f64)> = None;
    for k in 0..count {
        let x = d.x.get(k).copied().unwrap_or(0.0);
        let kappa = d.m.get(k).copied().unwrap_or(0.0) / ei;
        let strain = d.n.get(k).copied().unwrap_or(0.0) / ea;
        if let Some((px, pk, ps)) = prev {
            let dx = x - px;
            let new_slope = slope + 0.5 * (pk + kappa) * dx;
            defl += 0.5 * (slope + new_slope) * dx;
            slope = new_slope;
            axial += 0.5 * (ps + strain) * dx;
        }
        d.defl.push(defl);
        d.axial.push(axial);
        prev = Some((x, kappa, strain));
    }
    // Make the curve meet the end displacements exactly.
    let miss_v = u[4] - d.defl.last().copied().unwrap_or(u[4]);
    let miss_u = u[3] - d.axial.last().copied().unwrap_or(u[3]);
    for k in 0..count {
        let s = d.x.get(k).copied().unwrap_or(0.0) / l;
        if let Some(v) = d.defl.get_mut(k) {
            *v += miss_v * s;
        }
        if let Some(a) = d.axial.get_mut(k) {
            *a += miss_u * s;
        }
    }
    d
}

impl Diagram {
    fn peak(&self, series: &[f64], greatest: bool) -> Peak {
        let mut best = Peak {
            value: series.first().copied().unwrap_or(0.0),
            at: self.x.first().copied().unwrap_or(0.0),
        };
        for (k, &value) in series.iter().enumerate() {
            let better = if greatest {
                value > best.value
            } else {
                value < best.value
            };
            if better {
                best = Peak {
                    value,
                    at: self.x.get(k).copied().unwrap_or(0.0),
                };
            }
        }
        best
    }

    /// The largest and smallest values of each quantity.
    pub fn extremes(&self) -> Extremes {
        let hi = self.peak(&self.defl, true);
        let lo = self.peak(&self.defl, false);
        Extremes {
            n_max: self.peak(&self.n, true),
            n_min: self.peak(&self.n, false),
            v_max: self.peak(&self.v, true),
            v_min: self.peak(&self.v, false),
            m_max: self.peak(&self.m, true),
            m_min: self.peak(&self.m, false),
            defl: if hi.value.abs() >= lo.value.abs() {
                hi
            } else {
                lo
            },
        }
    }
}
