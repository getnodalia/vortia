//! What every solver reads from `controlDict` and `fvSolution` the same way:
//! the time loop, when to write, and which linear solver to use.
//!
//! The rules follow OpenFOAM's `Time` and `lduMatrix::solver` (OpenFOAM,
//! GPL-3.0-or-later), measured against OpenFOAM v1912 where they are subtle.

use vortia_fv::{
    Controls, LduMatrix, Performance, automatic_blocks, pbicgstab_dilu, pcg_dic, pcg_multigrid,
    smooth_sym_gauss_seidel_blocks,
};

use crate::case::{Case, DEFAULT_TIME_PRECISION, MAX_TIME_PRECISION, time_name, time_name_with};
use crate::error::{Result, SolverError};

/// The most time steps one run may take, so a typo in `deltaT` cannot hang.
pub const MAX_STEPS: u64 = 10_000_000;

/// The time loop of a run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunControl {
    pub start_time: f64,
    /// The start directory as it is named on disk.
    pub start_name: String,
    pub delta_t: f64,
    pub n_steps: u64,
    /// Significant digits in the names of the times written.
    pub precision: u32,
    pub end_time: f64,
    /// `adjustTimeStep yes` in a solver that follows it: the step keeps to the
    /// Courant number, and `n_steps` is zero because only a [`Clock`] finds it.
    pub adjust: Option<Adjust>,
    write: WriteControl,
}

/// `adjustTimeStep yes`, with the limits `controlDict` gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adjust {
    /// The Courant number the step keeps the flow at.
    pub max_co: f64,
    /// The longest step.
    pub max_delta_t: f64,
}

impl RunControl {
    /// The times of a solver that takes `n_steps` steps of `deltaT`. It does not
    /// read `adjustTimeStep`, as OpenFOAM's solvers without a Courant number to
    /// follow, or with a time step in each cell, do not.
    pub fn read(case: &Case) -> Result<Self> {
        Self::read_with(case, false)
    }

    /// The times of a solver that runs a [`Clock`], which `adjustTimeStep yes`
    /// sets from the Courant number.
    pub fn read_adjustable(case: &Case) -> Result<Self> {
        Self::read_with(case, true)
    }

    fn read_with(case: &Case, adjustable: bool) -> Result<Self> {
        let times = vortia_fields::times(&case.dir)?;
        let delta_t = case.scalar("deltaT")?;
        if !(delta_t > 0.0 && delta_t.is_finite()) {
            return Err(SolverError::Setup("deltaT must be positive".into()));
        }
        let on_disk = |t: Option<&vortia_fields::Time>| {
            t.map_or_else(|| (0.0, time_name(0.0)), |t| (t.value, t.name.clone()))
        };
        let (start_time, start_name) = match case.control.word("startFrom") {
            Some("latestTime") => on_disk(times.last()),
            Some("firstTime") => on_disk(times.first()),
            Some(other) if other != "startTime" => {
                return Err(SolverError::Setup(format!(
                    "startFrom '{other}' is not one of firstTime, startTime, latestTime"
                )));
            }
            _ => {
                let start = case.control.scalar("startTime").unwrap_or(0.0);
                // `0.123456789` is not the six-digit name the engine would
                // give that time, so the directory is found by value: an
                // exact one first, then the nearest close enough, and never
                // one as far as half a step, which a write would replace.
                let near = |t: &&vortia_fields::Time| {
                    let gap = (t.value - start).abs();
                    gap <= 1e-12 * start.abs().max(1.0) && gap < 0.5 * delta_t
                };
                // The nearest, so an exact match wins.
                let name = times
                    .iter()
                    .filter(near)
                    .min_by(|a, b| (a.value - start).abs().total_cmp(&(b.value - start).abs()))
                    .map_or_else(|| time_name(start), |t| t.name.clone());
                (start, name)
            }
        };
        let end_time = case.scalar("endTime")?;
        let adjust =
            if adjustable && crate::ico::switch(&case.control, "adjustTimeStep") == Some(true) {
                let max_co = case.control.scalar("maxCo").unwrap_or(1.0);
                let max_delta_t = case.control.scalar("maxDeltaT").unwrap_or(f64::MAX);
                if !(max_co > 0.0 && max_co.is_finite()) {
                    return Err(SolverError::Setup("maxCo must be positive".into()));
                }
                if max_delta_t.is_nan() || max_delta_t <= 0.0 {
                    return Err(SolverError::Setup("maxDeltaT must be positive".into()));
                }
                Some(Adjust {
                    max_co,
                    max_delta_t,
                })
            } else {
                None
            };
        let steps = ((end_time - start_time) / delta_t).round();
        if !(0.0..=MAX_STEPS as f64).contains(&steps) {
            return Err(SolverError::Setup(format!("{steps} time steps")));
        }
        let mut n_steps = steps as u64;
        if adjust.is_some() {
            // The steps follow the flow; the count is the clock's to find.
            n_steps = 0;
        }
        let requested = case
            .control
            .label("timePrecision")
            .and_then(|p| u32::try_from(p).ok())
            .unwrap_or(DEFAULT_TIME_PRECISION);
        let precision = if adjust.is_some() {
            requested.clamp(1, MAX_TIME_PRECISION)
        } else {
            distinct_precision(requested, start_time, delta_t, n_steps)?
        };
        Ok(Self {
            start_time,
            start_name,
            delta_t,
            n_steps,
            precision,
            end_time,
            adjust,
            write: WriteControl::read(case, delta_t, adjust.is_some())?,
        })
    }

    /// The directory name of the time at the end of `step`.
    pub fn name(&self, step: u64) -> String {
        time_name_with(self.time(step), self.precision)
    }

    /// The time at the end of `step` (counted from 1).
    pub fn time(&self, step: u64) -> f64 {
        self.start_time + step as f64 * self.delta_t
    }

    /// Whether `step` writes. OpenFOAM writes only when one is due, so the
    /// last step of a run is not written unless it falls on one.
    pub fn writes(&self, step: u64) -> bool {
        self.write
            .due(step, step as f64 * self.delta_t, self.delta_t)
    }
}

/// One step of the time loop.
#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    /// The time the step reaches.
    pub time: f64,
    /// The directory name of the time the step reaches.
    pub name: String,
    pub delta_t: f64,
    pub writes: bool,
}

/// Where a run is in time. With a fixed step it is the old step count; with
/// `adjustTimeStep yes` each step is set from the Courant number of the flux
/// the step starts with, as OpenFOAM's `setInitialDeltaT.H` and `setDeltaT.H`
/// do: the first step keeps the Courant number at `maxCo`, and then the step
/// grows by at most 10 % of the room left, at most 20 % at a time, never past
/// `maxDeltaT`. `adjustableRunTime` shortens the step that would pass a write
/// time so that it lands on it (the number of steps to the write time is
/// rounded up, so no step grows to get there), and the last step lands on
/// `endTime`.
#[derive(Debug)]
pub struct Clock<'a> {
    run: &'a RunControl,
    step: u64,
    time: f64,
    delta_t: f64,
}

impl<'a> Clock<'a> {
    pub fn new(run: &'a RunControl) -> Self {
        Self {
            run,
            step: 0,
            time: run.start_time,
            delta_t: run.delta_t,
        }
    }

    /// The step the next tick will have if it is not adjusted: what a Courant
    /// number is multiplied by.
    pub fn delta_t(&self) -> f64 {
        self.delta_t
    }

    /// The next step, or `None` when the run is over. `rate` is half the
    /// largest ratio of a cell's summed absolute flux to its volume, so that
    /// the Courant number is `rate * delta_t`.
    pub fn advance(&mut self, rate: f64) -> Result<Option<Tick>> {
        let Some(adjust) = self.run.adjust else {
            self.step += 1;
            if self.step > self.run.n_steps {
                return Ok(None);
            }
            return Ok(Some(Tick {
                time: self.run.time(self.step),
                name: self.run.name(self.step),
                delta_t: self.run.delta_t,
                writes: self.run.writes(self.step),
            }));
        };
        let remaining = self.run.end_time - self.time;
        if remaining <= 1e-9 * self.run.delta_t.min(self.delta_t) {
            return Ok(None);
        }
        if self.step >= MAX_STEPS {
            return Err(SolverError::Setup(format!(
                "more than {MAX_STEPS} time steps: the Courant number keeps the step too short"
            )));
        }
        const SMALL: f64 = 1e-15;
        let co = rate * self.delta_t;
        let mut dt = if self.step == 0 {
            if co > SMALL {
                (adjust.max_co / rate).min(self.delta_t.min(adjust.max_delta_t))
            } else {
                self.delta_t.min(adjust.max_delta_t)
            }
        } else {
            let room = adjust.max_co / (co + SMALL);
            let factor = room.min(1.0 + 0.1 * room).min(1.2);
            (factor * self.delta_t).min(adjust.max_delta_t)
        };
        if !(dt > 0.0 && dt.is_finite()) {
            return Err(SolverError::Setup(format!(
                "the time step became {dt}: the flux is not finite"
            )));
        }
        if let WriteControl::Time(interval) = self.run.write {
            let elapsed = self.time - self.run.start_time;
            let next = ((elapsed + 1e-9 * interval) / interval).floor() + 1.0;
            let to_next = next * interval - elapsed;
            let n = (to_next / dt - 1e-6).ceil().max(1.0);
            if n < 1e15 {
                dt = to_next / n;
            }
        }
        if dt >= remaining * (1.0 - 1e-9) || remaining - dt < 1e-6 * dt {
            dt = remaining;
        }
        self.step += 1;
        self.time += dt;
        self.delta_t = dt;
        if let WriteControl::Time(interval) = self.run.write {
            let k = ((self.time - self.run.start_time) / interval).round();
            if k > 0.0 && ((self.time - self.run.start_time) - k * interval).abs() < 1e-9 * interval
            {
                self.time = self.run.start_time + k * interval;
            }
        }
        let elapsed = self.time - self.run.start_time;
        let writes = self.run.write.due(self.step, elapsed, dt);
        Ok(Some(Tick {
            time: self.time,
            name: time_name_with(self.time, self.run.precision),
            delta_t: dt,
            writes,
        }))
    }
}

/// The fewest digits, from `requested` up, that give every time of the run
/// a name of its own, so no write lands on another time's directory (or on
/// the start). OpenFOAM raises `timePrecision` the same way when names
/// collide.
fn distinct_precision(requested: u32, start: f64, dt: f64, n_steps: u64) -> Result<u32> {
    let end = start + n_steps as f64 * dt;
    if !end.is_finite() {
        return Err(SolverError::Setup(format!(
            "the run ends at {end}, past what a double holds"
        )));
    }
    let largest = start.abs().max(end.abs());
    if largest == 0.0 || n_steps == 0 {
        return Ok(requested.clamp(1, MAX_TIME_PRECISION));
    }
    // More digits cannot tell apart times the arithmetic itself makes
    // equal. Each time is off by at most two roundings of a value no larger
    // than twice `largest`, so a step above eight of its ulps keeps every
    // pair apart, not only the first and the last.
    if dt <= 8.0 * largest * f64::EPSILON {
        return Err(SolverError::Setup(format!(
            "deltaT {dt} is below what a double resolves near {largest}"
        )));
    }
    let exp = largest.log10().floor() as i32;
    // Names a rounding step of no more than `dt` apart stay distinct.
    (requested.clamp(1, MAX_TIME_PRECISION)..=MAX_TIME_PRECISION)
        .find(|&p| 10f64.powi(exp + 1 - p as i32) <= dt * (1.0 + 1e-9))
        .ok_or_else(|| {
            SolverError::Setup(format!(
                "deltaT {dt} is too small to name the times near {largest} apart"
            ))
        })
}

/// The linear solvers the engine has, by their `fvSolution` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearSolver {
    PcgDic,
    /// `GAMG` with a symmetric smoother.
    PcgMultigrid,
    PbicgstabDilu,
    /// `smoothSolver` with `symGaussSeidel`: `nSweeps` per check, on `nBlocks`
    /// blocks of cells (Vortia's own entry, absent from OpenFOAM's
    /// dictionaries; one block is OpenFOAM's smoother). Without the entry the
    /// engine cuts a large system by itself.
    SymGaussSeidel(usize, Option<usize>),
}

impl LinearSolver {
    /// The solver and controls `fvSolution` gives `field`.
    pub fn read(case: &Case, field: &str) -> Result<(Self, Controls)> {
        let (solver, precon, controls) = case.solver_controls(field)?;
        let s = match (solver.as_str(), precon.as_str()) {
            ("PCG", "DIC") => Self::PcgDic,
            ("PBiCGStab", "DILU") => Self::PbicgstabDilu,
            // GAMG is a speed choice: it converges to the same solution of the same system. The
            // engine's own multigrid stands in for a symmetric matrix, which is what a symmetric
            // smoother means, and its Krylov solver for the rest. The solve log names the one
            // that ran.
            ("GAMG", "DIC" | "DICGaussSeidel" | "GaussSeidel" | "symGaussSeidel") => {
                Self::PcgMultigrid
            }
            ("GAMG", "DILU" | "DILUGaussSeidel") => Self::PbicgstabDilu,
            ("smoothSolver", "symGaussSeidel") => {
                let sweeps = case
                    .solver_dict(field)?
                    .label("nSweeps")
                    .and_then(|v| usize::try_from(v).ok())
                    .unwrap_or(1)
                    .clamp(1, 1000);
                let blocks = case
                    .solver_dict(field)?
                    .label("nBlocks")
                    .map(|v| usize::try_from(v).unwrap_or(1))
                    .map(|n| n.clamp(1, vortia_fv::block::MAX_BLOCKS));
                Self::SymGaussSeidel(sweeps, blocks)
            }
            _ => {
                return Err(SolverError::Setup(format!(
                    "solver {solver} with {precon} for '{field}' is not supported yet; \
                     use PCG with DIC, PBiCGStab with DILU or smoothSolver with symGaussSeidel"
                )));
            }
        };
        Ok((s, controls))
    }

    pub fn solve(self, m: &LduMatrix, x: &mut [f64], c: &Controls) -> Result<Performance> {
        Ok(match self {
            Self::PcgDic => pcg_dic(m, x, c)?,
            // The smoother says the matrix is symmetric; the matrix has the last word.
            Self::PcgMultigrid if m.is_symmetric() => pcg_multigrid(m, x, c)?,
            Self::PcgMultigrid => pbicgstab_dilu(m, x, c)?,
            Self::PbicgstabDilu => pbicgstab_dilu(m, x, c)?,
            Self::SymGaussSeidel(sweeps, blocks) => {
                let blocks = blocks.unwrap_or_else(|| automatic_blocks(m.n_cells()));
                smooth_sym_gauss_seidel_blocks(m, x, c, sweeps, blocks)?
            }
        })
    }
}

/// The line OpenFOAM logs for a solve.
pub fn solve_line(field: &str, perf: &Performance) -> String {
    format!(
        "{}:  Solving for {field}, Initial residual = {:e}, Final residual = {:e}, No Iterations {}\n",
        perf.solver, perf.initial_residual, perf.final_residual, perf.iterations
    )
}

/// When to write, as `controlDict` asks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum WriteControl {
    /// Every `n` steps.
    Steps(u64),
    /// Every `interval` of simulated time, counted from the start.
    Time(f64),
}

impl WriteControl {
    fn read(case: &Case, delta_t: f64, adjusting: bool) -> Result<Self> {
        let interval = case.control.scalar("writeInterval");
        let positive = |v: f64| v.is_finite() && v > 0.0;
        match case.control.word("writeControl").unwrap_or("timeStep") {
            "timeStep" => Ok(Self::Steps(
                interval.unwrap_or(1.0).round().clamp(1.0, MAX_STEPS as f64) as u64,
            )),
            control @ ("runTime" | "adjustableRunTime") => {
                let interval = interval.filter(|&v| positive(v)).ok_or_else(|| {
                    SolverError::Setup("writeInterval must be a positive time".into())
                })?;
                // `adjustableRunTime` shortens steps to land on write times;
                // with a fixed step the engine does not, so it accepts only
                // intervals the steps already land on.
                let steps = interval / delta_t;
                if control == "adjustableRunTime"
                    && !adjusting
                    && (steps - steps.round()).abs() > 1e-9 * steps
                {
                    return Err(SolverError::Setup(
                        "adjustableRunTime with a writeInterval that is not a whole number \
                         of deltaT is not supported yet"
                            .into(),
                    ));
                }
                Ok(Self::Time(interval))
            }
            other => Err(SolverError::Setup(format!(
                "writeControl '{other}' is not supported yet"
            ))),
        }
    }

    /// Whether `step`, at `elapsed` time since the start, writes. A time
    /// interval writes on the first step that reaches each multiple of it,
    /// OpenFOAM's `writeTimeIndex` rule, so it never drifts.
    fn due(self, step: u64, elapsed: f64, delta_t: f64) -> bool {
        match self {
            Self::Steps(n) => step.is_multiple_of(n),
            Self::Time(interval) => {
                let index = |t: f64| ((t + 0.5 * delta_t) / interval).floor();
                index(elapsed) > index(elapsed - delta_t)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WriteControl, distinct_precision};
    use crate::case::time_name_with;

    #[test]
    fn time_names_gain_digits_rather_than_collide() {
        // The tutorial's times keep OpenFOAM's six digits.
        assert_eq!(distinct_precision(6, 0.0, 0.005, 100).unwrap(), 6);
        // A restart at 50000 by 0.01 would name its first step "50000" again.
        let p = distinct_precision(6, 50000.0, 0.01, 100).unwrap();
        let names: Vec<_> = (0..=100)
            .map(|k| time_name_with(50000.0 + k as f64 * 0.01, p))
            .collect();
        let mut unique = names.clone();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "{names:?}");
        assert!(distinct_precision(6, 1e10, 1e-9, 10).is_err());
        // Seventeen digits would name these apart, but 1 + 1e-16 is 1.
        assert!(distinct_precision(6, 1.0, 1e-16, 10).is_err());
        // The first and last steps differ here, but steps 1 and 2 land on
        // the same double.
        assert!(distinct_precision(6, 1.0, 1.3e-16, 3).is_err());
        // Every input is finite, the end is not.
        assert!(distinct_precision(6, 1e308, 1e308, 1).is_err());
    }

    #[test]
    fn run_time_writes_follow_the_interval_not_a_rounded_step_count() {
        let w = WriteControl::Time(0.25);
        let written: Vec<u64> = (1..=10)
            .filter(|&s| w.due(s, s as f64 * 0.1, 0.1))
            .collect();
        // What OpenFOAM v1912's laplacianFoam writes for this controlDict:
        // 0.2, 0.5, 0.7 and 1, the step nearest each multiple of 0.25.
        assert_eq!(written, [2, 5, 7, 10]);
    }
}
