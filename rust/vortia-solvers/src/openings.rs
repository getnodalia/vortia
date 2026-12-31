// SPDX-License-Identifier: MIT OR Apache-2.0
//! When a steady run may end though its residuals stay up.
//!
//! On a real part a flow often goes on moving a little in a few cells, behind a sharp edge or where
//! two pipes meet: the residuals stop falling above their tolerance, and nothing that is asked of
//! the run changes any more. This watches what is asked of it at its inlets and outlets: how the
//! flow is shared among them, the mean pressure of each and the mean temperature of what crosses
//! it. The run may end when none of them has moved more than `change` in the last `iterations`, and
//! the residuals have not halved in them either: one that still converges is left to it.
//!
//! `SIMPLE { openingsControl { change 0.001; iterations 100; } }`. The entry is Vortia's own, and
//! OpenFOAM ignores it. A pressure is measured by the largest difference of total pressure between
//! two openings, and a temperature by the largest difference between theirs.

use std::collections::VecDeque;

use vortia_core::Vec3;
use vortia_fv::FvGeometry;
use vortia_mesh::PolyMesh;

use crate::case::Case;
use crate::error::{Result, SolverError};

/// Above it a residual says that the run has not found its flow yet, however still it looks.
pub(crate) const LOST: f64 = 1.0e-2;

/// The most iterations it can be asked to look back on.
const LONGEST: f64 = 1.0e5;

pub(crate) struct Openings {
    change: f64,
    window: usize,
    /// What was seen in the last two windows, the oldest first: the values, and the residual that
    /// is furthest from its tolerance, over it.
    seen: VecDeque<(Vec<f64>, f64)>,
}

/// The fields of an iteration on the boundary faces, and the flow through every face.
pub(crate) struct Crossing<'a> {
    pub(crate) phi: &'a [f64],
    pub(crate) u: &'a [Option<Vec3>],
    pub(crate) p: &'a [Option<f64>],
    pub(crate) t: Option<&'a [Option<f64>]>,
}

impl Openings {
    /// `None` when the case does not ask for it.
    pub(crate) fn read(case: &Case) -> Result<Option<Self>> {
        let Some(d) = case
            .solution
            .dict("SIMPLE")
            .and_then(|s| s.dict("openingsControl"))
        else {
            return Ok(None);
        };
        let change = d.scalar("change").unwrap_or(1.0e-3);
        let window = d.scalar("iterations").unwrap_or(100.0);
        if !(change > 0.0 && change < 1.0) {
            return Err(SolverError::Setup(
                "openingsControl: 'change' must be between 0 and 1".to_owned(),
            ));
        }
        if !(2.0..=LONGEST).contains(&window) {
            return Err(SolverError::Setup(
                "openingsControl: 'iterations' must be between 2 and 100000".to_owned(),
            ));
        }
        Ok(Some(Self {
            change,
            window: window as usize,
            seen: VecDeque::new(),
        }))
    }

    /// Takes in an iteration: what crosses the openings, and the worst of its residuals as it is
    /// and over its tolerance. True when the run may end.
    pub(crate) fn still(&mut self, values: Vec<f64>, (worst, over): (f64, f64)) -> bool {
        self.seen.push_back((values, over));
        while self.seen.len() > 2 * self.window {
            self.seen.pop_front();
        }
        if self.seen.len() < 2 * self.window || worst > LOST {
            return false;
        }
        let lowest = |from: usize| {
            let window = self.seen.iter().skip(from).take(self.window);
            window.map(|(_, r)| *r).fold(f64::INFINITY, f64::min)
        };
        if lowest(self.window) < 0.5 * lowest(0) {
            return false;
        }
        let last = || self.seen.iter().skip(self.window).map(|(v, _)| v);
        let count = last().map(Vec::len).min().unwrap_or(0);
        count > 0
            && (0..count).all(|i| {
                let (low, high) = last()
                    .filter_map(|v| v.get(i))
                    .fold((f64::MAX, f64::MIN), |(l, h), &v| (l.min(v), h.max(v)));
                high - low <= self.change
            })
    }

    /// How the run ended, for its log.
    pub(crate) fn said(&self, step: u64) -> String {
        format!(
            "\nSIMPLE solution settled in {step} iterations: the residuals no longer fall, and in \
             the last {} nothing at an inlet or an outlet moved more than {} %\n\n",
            self.window,
            self.change * 100.0
        )
    }
}

/// What is watched, over the scale of each: for every patch the flow crosses, its share of the
/// flow, its mean pressure and the mean temperature of what crosses it. Empty with fewer than two.
pub(crate) fn values(mesh: &PolyMesh, fv: &FvGeometry, now: &Crossing) -> Vec<f64> {
    struct Mean {
        flow: f64,
        pressure: f64,
        total: f64,
        temperature: f64,
    }
    let n_internal = mesh.n_internal_faces();
    let mut means = Vec::new();
    for patch in mesh.patches() {
        let (mut flow, mut crossing, mut area) = (0.0, 0.0, 0.0);
        let (mut pressure, mut head, mut heat) = (0.0, 0.0, 0.0);
        for f in patch.faces() {
            let k = f.saturating_sub(n_internal);
            let (Some(&phi), Some(a)) = (now.phi.get(f), fv.geo.face_areas.get(f)) else {
                continue;
            };
            let (Some(Some(p)), Some(Some(u))) = (now.p.get(k), now.u.get(k)) else {
                continue;
            };
            let t = now.t.and_then(|t| t.get(k).copied().flatten());
            let a = a.norm();
            flow += phi;
            crossing += phi.abs();
            area += a;
            pressure += a * p;
            head += phi.abs() * 0.5 * u.dot(*u);
            heat += phi.abs() * t.unwrap_or(0.0);
        }
        if crossing > 0.0 && area > 0.0 {
            means.push(Mean {
                flow,
                pressure: pressure / area,
                total: pressure / area + head / crossing,
                temperature: heat / crossing,
            });
        }
    }
    if means.len() < 2 {
        return Vec::new();
    }
    let range = |of: fn(&Mean) -> f64| {
        let (low, high) = means
            .iter()
            .map(of)
            .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
        high - low
    };
    let through = means.iter().map(|m| m.flow.max(0.0)).sum::<f64>();
    let over = |v: f64, scale: f64| if scale > 0.0 { v / scale } else { 0.0 };
    let (pressures, temperatures) = (range(|m| m.total), range(|m| m.temperature));
    let hottest = means
        .iter()
        .map(|m| m.temperature.abs())
        .fold(0.0, f64::max);
    // One temperature everywhere is only rounding away from itself.
    let temperatures = if temperatures > 1.0e-6 * hottest {
        temperatures
    } else {
        0.0
    };
    means
        .iter()
        .flat_map(|m| {
            [
                over(m.flow, through),
                over(m.pressure, pressures),
                over(m.temperature, temperatures),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch() -> Openings {
        Openings {
            change: 0.01,
            window: 10,
            seen: VecDeque::new(),
        }
    }

    /// Whether the run ends within 60 iterations, and when.
    fn ends(value: impl Fn(f64) -> f64, residual: impl Fn(f64) -> f64) -> Option<usize> {
        let mut w = watch();
        (1..=60).find(|&i| {
            let r = residual(i as f64);
            w.still(vec![1.0, value(i as f64)], (r, r / 1.0e-6))
        })
    }

    #[test]
    fn a_run_ends_when_nothing_moves_at_its_openings_and_its_residuals_have_stopped() {
        let stuck = |_| 1.0e-3;
        assert_eq!(ends(|i| 0.5 + 0.004 * i.sin(), stuck), Some(20));
        // What is asked of it still moves, by a swing or by a drift.
        assert_eq!(ends(|i| 0.5 + 0.02 * i.sin(), stuck), None);
        assert_eq!(ends(|i| 0.002 * i, stuck), None);
        // It has not found its flow.
        assert_eq!(ends(|_| 0.5, |_| 0.1), None);
        // It still converges, and then it does not.
        assert_eq!(ends(|_| 0.5, |i| 1.0e-3 * (-0.2 * i).exp()), None);
        let later = ends(|_| 0.5, |i| 1.0e-3 * (-0.2 * i.min(20.0)).exp());
        assert!(later.is_some_and(|i| i > 25), "{later:?}");
        // With no openings there is nothing to go by.
        let mut w = watch();
        assert!((0..60).all(|_| !w.still(Vec::new(), (1.0e-3, 1.0e3))));
    }
}
