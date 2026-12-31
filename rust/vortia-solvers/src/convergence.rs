//! The automatic stop of `vortiaCentralFoam`: native checks of a steady
//! localEuler run, from the fields and the fluxes, not from the linear
//! solvers' residuals.
//!
//! The engine's counterpart of the solver's `ConvergenceMonitor.H` and
//! `ConvergencePolicy.H` (in `examples/nozzle-video-2026/solver`). Every
//! `interval` iterations the run is sampled: the mass the open patches let
//! in and out, the mass each cell does not balance, how much the fields
//! changed since the last sample and how much of the step's change is left
//! in units of the cell's crossing time. A sample is good when all of them
//! are within their tolerances; the run stops after `stableSamples` good
//! samples in a row once it has run `minimumIterations`. Each sample is
//! reported as a `VORTIA_CONVERGENCE` line and in `vortia-convergence.json`,
//! which the app reads.
//!
//! What is asked of a wing is there long before the last cell is still. With
//! `forcesChange` and a `forceCoeffs` among the `functions`, a run also ends
//! when its drag, lift and moment coefficients have moved less than that
//! part of themselves in the last `forcesIterations` iterations, while the
//! mass balances; it is reported as `settled`, not as `converged`. Both
//! entries are Vortia's own.

use std::collections::VecDeque;
use std::path::Path;

use vortia_core::Vec3;
use vortia_foamfile::Dictionary;
use vortia_fv::{FvGeometry, ops};
use vortia_mesh::{PatchKind, PolyMesh};

use crate::case::Case;
use crate::error::{Result, SolverError};

/// The limits of `controlDict`'s `vortiaConvergence`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Limits {
    pub(crate) interval: i64,
    pub(crate) minimum_iterations: i64,
    pub(crate) stable_samples: i64,
    pub(crate) mass_tolerance: f64,
    pub(crate) field_tolerance: f64,
    pub(crate) absolute_mass_tolerance: f64,
    pub(crate) equation_tolerance: f64,
    pub(crate) forces: Option<Settling>,
}

/// When the forces are taken for steady: the part of themselves they may move, and in how many
/// iterations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Settling {
    change: f64,
    iterations: i64,
    /// Whether the forces are those of something that turns: its blades pull each other's way and
    /// what is left is the moment, so the drag may be nothing too.
    turning: bool,
    /// Whether they are those of a flow that swings: what must be steady is their mean, from one
    /// half of the iterations to the other.
    swinging: bool,
}

/// Whether a switch is on.
fn is_on(word: &str) -> bool {
    !matches!(word, "no" | "off" | "false" | "n" | "none" | "0")
}

/// Whether `x` is a number between `lo` and `hi`.
fn within(x: f64, lo: f64, hi: f64) -> bool {
    x.is_finite() && (lo..=hi).contains(&x)
}

impl Settling {
    /// The moment is what is asked of a rotor whose flow swings. What pushes it aside is noise about
    /// nothing there, and may move by so many times as much.
    const ASIDE: f64 = 10.0;
    const DEFAULT_ITERATIONS: i64 = 500;

    fn valid(&self) -> bool {
        within(self.change, 1e-8, 0.01) && (2..=100_000).contains(&self.iterations)
    }

    /// Whether coefficients of drag, lift and moment, the oldest first, are steady. The drag is
    /// measured by itself, unless something turns; the lift and the moment, which may be nothing, by
    /// the largest of them.
    fn steady(&self, seen: &VecDeque<[f64; 3]>) -> bool {
        let Some(&[drag, lift, moment]) = seen.back() else {
            return false;
        };
        if i64::try_from(seen.len()).unwrap_or(0) < self.iterations {
            return false;
        }
        let largest = drag.abs().max(lift.abs()).max(moment.abs());
        let half = seen.len() / 2;
        let moved = |of: fn(&[f64; 3]) -> f64| {
            if self.swinging {
                let mean = |half: &mut dyn Iterator<Item = &[f64; 3]>| {
                    let (n, sum) = half.fold((0.0, 0.0), |(n, sum), v| (n + 1.0, sum + of(v)));
                    sum / n
                };
                let (before, after) = (seen.iter().take(half), seen.iter().skip(half));
                return (mean(&mut { before }) - mean(&mut { after })).abs();
            }
            let range = |(l, h): (f64, f64), v: f64| (l.min(v), h.max(v));
            let (low, high) = seen.iter().map(of).fold((f64::MAX, f64::MIN), range);
            high - low
        };
        // Compared so that a number that is not one is not steady.
        let of_drag = if self.turning { largest } else { drag.abs() };
        let aside = if self.turning && self.swinging {
            Self::ASIDE * self.change
        } else {
            self.change
        };
        moved(|v| v[0]) <= aside * of_drag
            && moved(|v| v[1]) <= aside * largest
            && moved(|v| v[2]) <= self.change * largest
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            interval: 50,
            minimum_iterations: 500,
            stable_samples: 5,
            mass_tolerance: 1e-3,
            field_tolerance: 1e-3,
            absolute_mass_tolerance: 1e-9,
            equation_tolerance: 1e-5,
            forces: None,
        }
    }
}

impl Limits {
    fn valid(&self) -> bool {
        (1..=10_000).contains(&self.interval)
            && self.minimum_iterations >= self.interval
            && self.minimum_iterations <= 200_000
            && (2..=100).contains(&self.stable_samples)
            && within(self.mass_tolerance, 1e-8, 0.01)
            && within(self.field_tolerance, 1e-8, 0.01)
            && within(self.absolute_mass_tolerance, 1e-15, 1e-6)
            && within(self.equation_tolerance, 1e-8, 1e-3)
            && self.forces.is_none_or(|f| f.valid())
    }

    /// The limits and whether reaching them stops the run (`enabled`).
    pub(crate) fn read(control: &Dictionary) -> Result<(Self, bool)> {
        let Some(d) = control.dict("vortiaConvergence") else {
            return Ok((Self::default(), true));
        };
        let base = Self::default();
        let limits = Self {
            interval: d.label("interval").unwrap_or(base.interval),
            minimum_iterations: d
                .label("minimumIterations")
                .unwrap_or(base.minimum_iterations),
            stable_samples: d.label("stableSamples").unwrap_or(base.stable_samples),
            mass_tolerance: d.scalar("massTolerance").unwrap_or(base.mass_tolerance),
            field_tolerance: d.scalar("fieldTolerance").unwrap_or(base.field_tolerance),
            absolute_mass_tolerance: d
                .scalar("absoluteMassTolerance")
                .unwrap_or(base.absolute_mass_tolerance),
            equation_tolerance: d
                .scalar("equationTolerance")
                .unwrap_or(base.equation_tolerance),
            forces: d.scalar("forcesChange").map(|change| Settling {
                change,
                iterations: d
                    .label("forcesIterations")
                    .unwrap_or(Settling::DEFAULT_ITERATIONS),
                turning: false,
                swinging: false,
            }),
        };
        if !limits.valid() {
            return Err(SolverError::Setup(
                "invalid vortiaConvergence controls".into(),
            ));
        }
        let enabled = d.word("enabled").is_none_or(is_on);
        Ok((limits, enabled))
    }
}

/// The coefficients of the last iterations, and when they are steady.
#[derive(Clone)]
pub(crate) struct Watched {
    settling: Settling,
    seen: VecDeque<[f64; 3]>,
}

impl Watched {
    fn new(settling: Settling) -> Self {
        Self {
            settling,
            seen: VecDeque::new(),
        }
    }

    /// `SIMPLE { forcesControl { change 1e-4; iterations 500; } }`, an entry of Vortia's own that
    /// OpenFOAM ignores: a steady run may end when its first `forceCoeffs` has not moved by more
    /// than that part in so many iterations, though its residuals are still above their tolerance.
    /// With `swinging yes`, when its mean over one half of them is that of the other half.
    ///
    /// Where something turns, all its `forceCoeffs` must be steady: a tank takes far longer to feel
    /// the rotor than the rotor to feel the tank. There is one of these for each it has to follow.
    pub(crate) fn read(case: &Case, monitored: usize, turning: bool) -> Result<Vec<Self>> {
        let Some(d) = case
            .solution
            .dict("SIMPLE")
            .and_then(|s| s.dict("forcesControl"))
        else {
            return Ok(Vec::new());
        };
        let settling = Settling {
            change: d.scalar("change").unwrap_or(1.0e-4),
            iterations: d
                .label("iterations")
                .unwrap_or(Settling::DEFAULT_ITERATIONS),
            turning,
            swinging: d.word("swinging").is_some_and(is_on),
        };
        if !settling.valid() {
            return Err(SolverError::Setup(
                "forcesControl: 'change' must be between 1e-8 and 0.01, and 'iterations' between 2 and 100000".into(),
            ));
        }
        if monitored == 0 {
            return Err(SolverError::Setup(
                "forcesControl needs a forceCoeffs among the functions".into(),
            ));
        }
        let followed = if turning { monitored } else { 1 };
        Ok(vec![Self::new(settling); followed])
    }

    /// Keeps the coefficients of an iteration.
    pub(crate) fn take(&mut self, coefficients: [f64; 3]) {
        self.seen.push_back(coefficients);
        while i64::try_from(self.seen.len()).unwrap_or(i64::MAX) > self.settling.iterations {
            self.seen.pop_front();
        }
    }

    /// As [`take`](Self::take), unless they are the ones before: a record that is not written every
    /// iteration must not pass for one that stands still.
    pub(crate) fn take_new(&mut self, coefficients: [f64; 3]) {
        if self.seen.back() != Some(&coefficients) {
            self.take(coefficients);
        }
    }

    /// The residual above which the flow is not found yet, however still the forces are. That of a
    /// flow that swings never gets as low as that of one that stands still.
    pub(crate) fn lost(&self) -> f64 {
        crate::openings::LOST * if self.settling.swinging { 5.0 } else { 1.0 }
    }

    pub(crate) fn steady(&self) -> bool {
        self.settling.steady(&self.seen)
    }

    /// How the run ended, for its log.
    pub(crate) fn said(&self, step: u64) -> String {
        let what = if self.settling.swinging {
            "the means of "
        } else {
            ""
        };
        format!(
            "\nSIMPLE solution settled in {step} iterations: in the last {} {what}the drag, the lift and \
             the moment moved less than {} %\n\n",
            self.settling.iterations,
            self.settling.change * 100.0
        )
    }
}

/// What one sample measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Metrics {
    global_mass: f64,
    local_mass: f64,
    field_change: f64,
    equation_error: f64,
    physical: bool,
    open_boundary: bool,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            global_mass: 0.0,
            local_mass: 0.0,
            field_change: 0.0,
            equation_error: 0.0,
            physical: true,
            open_boundary: true,
        }
    }
}

/// The stability window: samples in a row that were good.
struct Policy {
    limits: Limits,
    stable: i64,
    /// The coefficients of the last iterations, when they may end the run.
    forces: Option<Watched>,
}

impl Policy {
    fn new(limits: Limits) -> Self {
        Self {
            stable: 0,
            forces: limits.forces.map(Watched::new),
            limits,
        }
    }

    /// Keeps the coefficients of an iteration.
    fn watch(&mut self, coefficients: [f64; 3]) {
        if let Some(f) = &mut self.forces {
            f.take(coefficients);
        }
    }

    /// Whether the forces are steady in a flow that keeps its mass.
    fn settled(&self, elapsed: i64, m: &Metrics) -> bool {
        let l = &self.limits;
        m.physical
            && m.open_boundary
            && m.global_mass <= l.mass_tolerance
            && m.local_mass <= l.mass_tolerance
            && elapsed >= l.minimum_iterations
            && self.forces.as_ref().is_some_and(Watched::steady)
    }

    fn sample(&mut self, elapsed: i64, m: &Metrics) -> bool {
        let l = &self.limits;
        let finite = [
            m.global_mass,
            m.local_mass,
            m.field_change,
            m.equation_error,
        ]
        .iter()
        .all(|x| x.is_finite());
        let good = l.valid()
            && m.physical
            && m.open_boundary
            && finite
            && m.global_mass >= 0.0
            && m.local_mass >= 0.0
            && m.field_change >= 0.0
            && m.global_mass <= l.mass_tolerance
            && m.local_mass <= l.mass_tolerance
            && m.field_change <= l.field_tolerance
            && m.equation_error >= 0.0
            && m.equation_error <= l.equation_tolerance;
        self.stable = if elapsed >= l.minimum_iterations && good {
            self.stable + 1
        } else {
            0
        };
        self.stable >= l.stable_samples
    }
}

/// A scalar field with its boundary values.
pub(crate) type Scalar<'a> = (&'a [f64], &'a [Option<f64>]);

/// The fields of a sample.
pub(crate) struct Fields<'a> {
    pub(crate) p: Scalar<'a>,
    pub(crate) t: Scalar<'a>,
    pub(crate) rho: Scalar<'a>,
    pub(crate) u: (&'a [Vec3], &'a [Option<Vec3>]),
    pub(crate) nu_tilda: Option<Scalar<'a>>,
}

/// What the step started from.
pub(crate) struct Origin<'a> {
    pub(crate) p: &'a [f64],
    pub(crate) t: &'a [f64],
    pub(crate) rho: &'a [f64],
    pub(crate) u: &'a [Vec3],
    /// The speed of sound of the start.
    pub(crate) sound: &'a [f64],
}

pub(crate) struct Monitor {
    policy: Policy,
    automatic: bool,
    old_p: Vec<f64>,
    old_t: Vec<f64>,
    old_rho: Vec<f64>,
    old_nu: Vec<f64>,
    old_u: Vec<Vec3>,
    elapsed: i64,
    checked: f64,
    incoming: f64,
    outgoing: f64,
    reached: bool,
    settled: bool,
    sampled: bool,
    metrics: Metrics,
    path: std::path::PathBuf,
}

/// A number as the report writes it: 1e300 where it is not finite.
fn finite(x: f64) -> f64 {
    if x.is_finite() { x } else { 1e300 }
}

impl Monitor {
    /// A monitor for a run that starts from `fields` at `time`; replaces
    /// the previous assessment at once with `warming`.
    pub(crate) fn new(
        case: &Path,
        (limits, automatic): (Limits, bool),
        fields: &Fields<'_>,
        time: f64,
        mut log: impl FnMut(&str),
    ) -> Self {
        let monitor = Self {
            policy: Policy::new(limits),
            automatic,
            old_p: fields.p.0.to_vec(),
            old_t: fields.t.0.to_vec(),
            old_rho: fields.rho.0.to_vec(),
            old_nu: fields.nu_tilda.map(|n| n.0.to_vec()).unwrap_or_default(),
            old_u: fields.u.0.to_vec(),
            elapsed: 0,
            checked: 0.0,
            incoming: 0.0,
            outgoing: 0.0,
            reached: false,
            settled: false,
            sampled: false,
            metrics: Metrics::default(),
            path: case.join("vortia-convergence.json"),
        };
        monitor.report("warming", time, &mut log);
        monitor
    }

    /// Whether the next iteration is one that samples the run, and so
    /// needs what it started from.
    pub(crate) fn due(&self) -> bool {
        (self.elapsed + 1) % self.policy.limits.interval == 0
    }

    /// Keeps the drag, lift and moment coefficients of an iteration, which may end the run.
    pub(crate) fn watch(&mut self, coefficients: Option<[f64; 3]>) {
        if let Some(c) = coefficients {
            self.policy.watch(c);
        }
    }

    /// Whether the run ends because its forces are steady, before every cell is.
    pub(crate) fn settled(&self) -> bool {
        self.settled && !self.reached
    }

    /// Counts the iteration that ended at `time` and, every `interval`
    /// iterations, samples the run. `Ok(true)` when it has converged or settled and
    /// stopping on it is on; an error when a field is not finite or a
    /// positive one is not positive.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check(
        &mut self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        phi: &[f64],
        fields: &Fields<'_>,
        start: Option<Origin<'_>>,
        r_delta_t: &[f64],
        time: f64,
        mut log: impl FnMut(&str),
    ) -> Result<bool> {
        self.elapsed += 1;
        if self.elapsed % self.policy.limits.interval != 0 {
            return Ok(false);
        }
        let Some(start) = start else {
            return Ok(false);
        };
        let mut m = Metrics::default();
        let (mut incoming, mut outgoing, mut patches) = (0.0, 0.0, 0usize);
        for patch in mesh.patches() {
            // Generated open boundaries are generic patches; walls, the
            // axis and the wedge sides are not.
            if patch.kind != PatchKind::Patch {
                continue;
            }
            patches += usize::from(patch.size > 0);
            for f in patch.faces() {
                let flux = phi.get(f).copied().unwrap_or(0.0);
                if !flux.is_finite() {
                    m.physical = false;
                }
                incoming += (-flux).max(0.0);
                outgoing += flux.max(0.0);
            }
        }
        self.incoming = incoming;
        self.outgoing = outgoing;
        m.open_boundary = patches > 0;
        let l = self.policy.limits;
        let scale = incoming
            .max(outgoing)
            .max(l.absolute_mass_tolerance / l.mass_tolerance);
        m.global_mass = (outgoing - incoming).abs() / scale;
        let volumes = fv.volumes();
        let mut local = 0.0;
        for (div, v) in ops::surface_integrate(mesh, fv, phi).iter().zip(volumes) {
            let flux = div.abs() * v;
            if !flux.is_finite() {
                m.physical = false;
            }
            local += flux;
        }
        m.local_mass = local / scale;

        let mut change = 0.0f64;
        let mut scalar = |now: Scalar<'_>, old: &mut Vec<f64>, floor: f64, positive: bool| {
            let mut c = 0.0f64;
            for (&x, &o) in now.0.iter().zip(old.iter()) {
                if !x.is_finite() || (positive && x <= 0.0) {
                    m.physical = false;
                }
                c = c.max((x - o).abs() / floor.max(x.abs().max(o.abs())));
            }
            for x in now.1.iter().flatten() {
                if !x.is_finite() || (positive && *x <= 0.0) {
                    m.physical = false;
                }
            }
            old.clear();
            old.extend_from_slice(now.0);
            c
        };
        change = change.max(scalar(fields.p, &mut self.old_p, 1.0, true));
        change = change.max(scalar(fields.t, &mut self.old_t, 1.0, true));
        change = change.max(scalar(fields.rho, &mut self.old_rho, 1e-9, true));
        if let Some(nu) = fields.nu_tilda
            && !self.old_nu.is_empty()
        {
            change = change.max(scalar(nu, &mut self.old_nu, 1e-8, false));
        }
        for (v, o) in fields.u.0.iter().zip(&self.old_u) {
            if ![v.x, v.y, v.z].iter().all(|x| x.is_finite()) {
                m.physical = false;
            }
            let (vm, om) = (v.norm(), o.norm());
            change = change.max((*v - *o).norm() / 1.0f64.max(vm.max(om)));
        }
        for v in fields.u.1.iter().flatten() {
            if ![v.x, v.y, v.z].iter().all(|x| x.is_finite()) {
                m.physical = false;
            }
        }
        m.field_change = change;

        // The step's change over the accepted local step, in units of the
        // time an acoustic wave takes to cross the cell, so that a tiny step
        // alone cannot look like a steady state.
        let mut error = 0.0f64;
        for (i, (&v, &r)) in volumes.iter().zip(r_delta_t).enumerate() {
            let get = |s: &[f64]| s.get(i).copied().unwrap_or(f64::NAN);
            let (u, u0) = (
                fields.u.0.get(i).copied().unwrap_or_default(),
                start.u.get(i).copied().unwrap_or_default(),
            );
            let speed = 1.0f64.max(get(start.sound) + u.norm());
            let rate = r * (v.cbrt() / speed);
            let du = (u - u0).norm() / speed;
            let rel = |now: f64, then: f64, floor: f64| (now - then).abs() / floor.max(now.abs());
            let dp = rel(get(fields.p.0), get(start.p), 1.0);
            let dt = rel(get(fields.t.0), get(start.t), 1.0);
            let drho = rel(get(fields.rho.0), get(start.rho), 1e-9);
            let e = rate * du.max(dp).max(dt.max(drho));
            if !e.is_finite() || rate <= 0.0 {
                m.physical = false;
            }
            error = error.max(e);
        }
        m.equation_error = error;
        self.old_u.clear();
        self.old_u.extend_from_slice(fields.u.0);
        self.checked = time;
        self.reached = self.policy.sample(self.elapsed, &m);
        self.settled = self.policy.settled(self.elapsed, &m);
        self.sampled = true;
        self.metrics = m;
        let status = if !m.physical {
            "invalid"
        } else if self.reached {
            "converged"
        } else if self.settled {
            "settled"
        } else if self.elapsed < l.minimum_iterations {
            "warming"
        } else if self.policy.stable > 0 {
            "stabilizing"
        } else {
            "checking"
        };
        self.report(status, time, &mut log);
        if !m.physical {
            return Err(SolverError::Setup(
                "automatic checks detected invalid numerical fields".into(),
            ));
        }
        Ok(self.automatic && (self.reached || self.settled))
    }

    /// The final report: `converged` only when the run ended on a sample
    /// that was, and `settled` when its forces were steady there.
    pub(crate) fn finish(&self, time: f64, log: impl FnMut(&str)) {
        let sampled = self.elapsed % self.policy.limits.interval == 0;
        let status = if self.reached && sampled {
            "converged"
        } else if self.settled && sampled {
            "settled"
        } else if self.metrics.physical {
            "limit"
        } else {
            "invalid"
        };
        self.report(status, time, log);
    }

    fn report(&self, status: &str, time: f64, mut log: impl FnMut(&str)) {
        let (l, m) = (&self.policy.limits, &self.metrics);
        let json = format!(
            "{{\"schema\":1,\"status\":\"{status}\",\"iteration\":{},\"checkedIteration\":{},\
             \"sampled\":{},\"automatic\":{},\"globalMass\":{},\"localMass\":{},\
             \"massIncoming\":{},\"massOutgoing\":{},\"equationError\":{},\
             \"equationTolerance\":{},\"fieldChange\":{},\"stableSamples\":{},\
             \"requiredSamples\":{},\"massTolerance\":{},\"fieldTolerance\":{},\"interval\":{}}}",
            finite(time),
            finite(self.checked),
            self.sampled,
            self.automatic,
            finite(m.global_mass),
            finite(m.local_mass),
            finite(self.incoming),
            finite(self.outgoing),
            finite(m.equation_error),
            l.equation_tolerance,
            finite(m.field_change),
            self.policy.stable,
            l.stable_samples,
            l.mass_tolerance,
            l.field_tolerance,
            l.interval,
        );
        log(&format!("VORTIA_CONVERGENCE {json}\n"));
        // A report nobody can write is not a reason to stop the run.
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, format!("{json}\n")).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Metrics {
        Metrics::default()
    }

    fn policy() -> Policy {
        Policy::new(Limits {
            interval: 10,
            minimum_iterations: 20,
            stable_samples: 3,
            ..Limits::default()
        })
    }

    #[test]
    fn the_run_stops_after_enough_good_samples_in_a_row_once_it_has_run_long_enough() {
        let mut p = policy();
        // Too early: good samples do not count.
        assert!(!p.sample(10, &good()));
        assert_eq!(p.stable, 0);
        assert!(!p.sample(20, &good()));
        assert!(!p.sample(30, &good()));
        assert!(p.sample(40, &good()));
    }

    #[test]
    fn a_bad_sample_starts_the_window_again() {
        let mut p = policy();
        p.sample(20, &good());
        p.sample(30, &good());
        let bad = Metrics {
            equation_error: 1.0,
            ..good()
        };
        assert!(!p.sample(40, &bad));
        assert_eq!(p.stable, 0);
        for m in [
            Metrics {
                global_mass: 0.5,
                ..good()
            },
            Metrics {
                local_mass: 0.5,
                ..good()
            },
            Metrics {
                field_change: 0.5,
                ..good()
            },
            Metrics {
                physical: false,
                ..good()
            },
            Metrics {
                open_boundary: false,
                ..good()
            },
            Metrics {
                field_change: f64::NAN,
                ..good()
            },
        ] {
            assert!(!p.sample(50, &m));
            assert_eq!(p.stable, 0, "{m:?}");
        }
    }

    #[test]
    fn steady_forces_end_a_run_that_keeps_its_mass() {
        let settling = |change, iterations| {
            Policy::new(Limits {
                minimum_iterations: 50,
                forces: Some(Settling {
                    change,
                    iterations,
                    turning: false,
                    swinging: false,
                }),
                ..Limits::default()
            })
        };
        let mut p = settling(1.0e-3, 50);
        for i in 0..200 {
            let left = 0.9_f64.powi(i);
            p.watch([0.017 * (1.0 + left), 0.8 * (1.0 - left), -0.09]);
            let steady = p.settled(i64::from(i) + 1, &good());
            // The drag moves by a thousandth of itself from iteration 66 on.
            assert_eq!(steady, i >= 66 + 49, "at {i}");
        }
        let leaking = Metrics {
            local_mass: 0.5,
            ..good()
        };
        assert!(!p.settled(200, &leaking));
        assert!(!p.settled(49, &good()), "too early");
        p.watch([f64::NAN, 0.8, -0.09]);
        assert!(!p.settled(201, &good()));

        // A lift of nothing is measured by the drag, and without being asked nothing is steady.
        let mut p = settling(1.0e-3, 2);
        p.watch([0.01, 1.0e-9, 0.0]);
        p.watch([0.01, -1.0e-9, 0.0]);
        assert!(p.settled(100, &good()));
        let mut p = policy();
        p.watch([0.01, 0.8, 0.0]);
        assert!(!p.settled(100, &good()));
    }

    #[test]
    fn limits_outside_their_range_are_refused() {
        let parse = |text: &str| {
            let src = format!("vortiaConvergence {{ {text} }}");
            Dictionary::parse(
                &mut vortia_foamfile::Tokenizer::new(src.as_bytes()),
                false,
                0,
            )
            .unwrap()
        };
        assert_eq!(Limits::read(&parse("")).unwrap().0, Limits::default());
        let (l, on) =
            Limits::read(&parse("interval 10; minimumIterations 100; enabled no;")).unwrap();
        assert_eq!((l.interval, l.minimum_iterations, on), (10, 100, false));
        for bad in [
            "interval 0;",
            "interval 100000;",
            "minimumIterations 10;",
            "stableSamples 1;",
            "massTolerance 1;",
            "equationTolerance 0;",
            "fieldTolerance 1e-12;",
            "forcesChange 0;",
            "forcesChange 0.001; forcesIterations 1;",
        ] {
            assert!(Limits::read(&parse(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn forces_recorded_now_and_then_do_not_pass_for_steady_ones() {
        let mut w = Watched::new(Settling {
            change: 1.0e-3,
            iterations: 3,
            turning: false,
            swinging: false,
        });
        // Its drag still falls, and is recorded once every ten iterations.
        for i in 0..100 {
            w.take_new([0.01 * (1.0 - 0.02 * f64::from(i / 10)), 0.5, 0.0]);
            assert!(!w.steady());
        }
        for i in 0..3 {
            w.take_new([0.008, 0.5 + 1.0e-6 * f64::from(i), 0.0]);
        }
        assert!(w.steady());
        assert!(w.said(40).contains("settled in 40 iterations"));
    }

    #[test]
    fn what_swings_is_steady_when_its_mean_is() {
        let steady = |turning, swinging, moment: &dyn Fn(f64) -> [f64; 3]| {
            let mut w = Watched::new(Settling {
                change: 0.01,
                iterations: 100,
                turning,
                swinging,
            });
            (0..100).for_each(|i| w.take_new(moment(f64::from(i))));
            w.steady()
        };
        let swing = |i: f64| 0.05 * (0.4 * std::f64::consts::PI * i).sin();
        let rotor = |i: f64| [1.0e-3 * swing(i), 0.0, -0.04 * (1.0 + swing(i))];
        assert!(steady(true, true, &rotor));
        assert!(!steady(true, false, &rotor), "it moves by a tenth");
        // A drag of nothing is measured by itself where nothing turns.
        assert!(!steady(false, false, &|i| [1.0e-6 * i, 0.0, -0.04]));
        assert!(steady(true, false, &|i| [1.0e-6 * i, 0.0, -0.04]));
        // One that still falls.
        let falls = |i: f64| [0.0, 0.0, -0.04 * (1.0 + swing(i) - 0.001 * i)];
        assert!(!steady(true, true, &falls));
        // What pushes the rotor aside may move by more, but not by anything.
        let aside = |by: f64| move |i: f64| [0.04 * by * i / 100.0, 0.0, -0.04];
        assert!(steady(true, true, &aside(0.1)));
        assert!(!steady(true, false, &aside(0.1)));
        assert!(!steady(true, true, &aside(0.5)));
    }

    #[test]
    fn a_flow_that_swings_is_found_with_higher_residuals() {
        let lost = |swinging| {
            Watched::new(Settling {
                change: 0.01,
                iterations: 100,
                turning: true,
                swinging,
            })
            .lost()
        };
        assert_eq!(lost(false), crate::openings::LOST);
        assert!(lost(true) > lost(false) && lost(true) < 0.1);
    }
}
