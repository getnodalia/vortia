//! Transient incompressible flow with the PIMPLE algorithm, laminar or with a
//! turbulence model: `∂U/∂t + ∇·(φ U) − ∇·(ν_eff (∇U + ∇Uᵀ)) = −∇p`, `∇·U = 0`.
//!
//! The engine's counterpart of OpenFOAM's `pimpleFoam` and of the
//! `incompressibleFluid` module OpenFOAM 13 runs with `foamRun` (OpenFOAM,
//! GPL-3.0-or-later). A time step is `nOuterCorrectors` passes over the
//! momentum predictor and `nCorrectors` pressure corrections (`HbyA`, its
//! flux with the `ddtCorr` coupling term, the pressure equation, the corrected
//! flux and velocity); with one pass it is PISO. The turbulence model and the
//! temperature take their step in the last pass, which uses the `Final`
//! dictionaries of `fvSolution`. `residualControl` ends the passes early.
//!
//! In time it is first order with `ddtSchemes … Euler` and second order with
//! `backward`. The convecting flux of a pass is the one before it, so with
//! one pass it lags a step and the run is first order whatever the scheme:
//! second order needs two passes or more, or `extrapolate yes` in `PIMPLE`
//! (Vortia's own entry), which starts each step from the straight line through
//! the last two and gets there with one pass. Second order also needs
//! `ddtCoupling full` (Vortia's own too): OpenFOAM scales the `ddtCorr` term
//! down where flux and velocity disagree, which leaves the answer with an
//! error that shorter steps make larger. The default is OpenFOAM's.
//!
//! Where a step is long for the smallest cells (the viscosity carries momentum across them many
//! times in a step), `1 / A` is a small part of how the velocity answers the pressure, the
//! correction overshoots and the steps amplify it until the run blows up. `consistent yes` uses
//! `1 / (A − H1)` instead, as SIMPLEC does, and holds. OpenFOAM's keeps it under ten times
//! `1 / A`, which still blows up where the part is smaller; here the time derivative is its only
//! limit.
//!
//! It reads `U`, `p` (and `phi` when present), `nu` from
//! `constant/transportProperties` or OpenFOAM 13's `physicalProperties`, the
//! model's fields, and `T` when there is a `Pr` (see [`crate::heat`]). It
//! writes them back with `phi`, and with `backward` what a continued run needs
//! of the step before (`U_0`, `phi_0`, `uniform/time`).
//!
//! With `constant/dynamicMeshDict` a part of the mesh turns in time ([`crate::sliding`]). The flux a
//! step starts from is then made to conserve mass where the cells along the seam meet others
//! (OpenFOAM's `correctPhi`).

use vortia_core::Vec3;
use vortia_fields::VectorField;
use vortia_foamfile::{Dictionary, pattern};
use vortia_fv::correction;
use vortia_fv::ops;
use vortia_fv::ops::SnGrad;
use vortia_fv::vector::{dot_interpolate_with, solution_directions};
use vortia_fv::{Boundary, FvGeometry, LduMatrix, Performance, VectorBoundary, VectorMatrix};
use vortia_mesh::PolyMesh;

use crate::case::{Case, KINEMATIC_DIFFUSIVITY};
use crate::control::{Clock, LinearSolver, RunControl, solve_line};
use crate::error::{Result, SolverError};
use crate::explicit;
use crate::frames::Frames;
use crate::heat::Heat;
use crate::ico::{
    Algorithm, FlowFields, Past, Step, adjust_phi, constrained_boundary, courant_rate,
    extrapolated, flux_field, laminar, switch_or, write_flow,
};
use crate::laplacian::{Ddt, transport_property};
use crate::marching;
use crate::mean_flow::MeanFlow;
use crate::monitors::{Monitors, Snapshot, periodic_numbers};
use crate::rans::Turbulence;
use crate::runaway;
use crate::simple::{
    Relaxation, Schemes, Share, Simplec, Takes, Viscosity, check_models, momentum_equation,
};
use crate::sliding::{Place, Sliding};

/// The most passes one time step may take.
const MAX_OUTER: i64 = 1000;

/// When a field counts as converged within a time step.
#[derive(Debug, Clone, PartialEq)]
struct Tolerance {
    /// The field, or a regular expression for several.
    key: String,
    absolute: f64,
    /// Against the field's first residual of the step.
    relative: f64,
}

/// How the passes of a time step go: the entries of `PIMPLE` that `PISO`
/// does not have.
#[derive(Debug, Clone, PartialEq)]
struct Passes {
    n: usize,
    residuals: Vec<Tolerance>,
    model_in_last_only: bool,
    extrapolate: bool,
}

impl Passes {
    fn read(case: &Case, ddt: Ddt) -> Result<Self> {
        let d = case.solution.dict("PIMPLE").cloned().unwrap_or_default();
        let n = d.label("nOuterCorrectors").unwrap_or(1);
        if !(1..=MAX_OUTER).contains(&n) {
            return Err(SolverError::Setup(format!(
                "PIMPLE nOuterCorrectors {n} is not between 1 and {MAX_OUTER}"
            )));
        }
        let extrapolate = switch_or(&d, "extrapolate", false, "PIMPLE")?;
        if extrapolate && ddt != Ddt::Backward {
            return Err(SolverError::Setup(
                "PIMPLE extrapolate needs ddt(U) backward: with Euler the step is first order anyway"
                    .into(),
            ));
        }
        // OpenFOAM's two names for the same table.
        let table = d
            .dict("outerCorrectorResidualControl")
            .or_else(|| d.dict("residualControl"));
        Ok(Self {
            n: usize::try_from(n).unwrap_or(1),
            residuals: table.map(tolerances).transpose()?.unwrap_or_default(),
            model_in_last_only: switch_or(&d, "turbOnFinalIterOnly", true, "PIMPLE")?,
            extrapolate,
        })
    }

    /// Whether every field with a tolerance is under it: `first` holds each
    /// field's initial residual in the step's first pass, `now` in this one.
    fn converged(&self, first: &[(String, f64)], now: &[(String, f64)]) -> bool {
        let mut checked = false;
        for t in &self.residuals {
            for (name, r) in now.iter().filter(|(n, _)| pattern::matches(&t.key, n)) {
                checked = true;
                let start = first
                    .iter()
                    .find(|(n, _)| n == name)
                    .map_or(f64::INFINITY, |(_, r)| *r);
                if !(*r < t.absolute || *r < t.relative * start) {
                    return false;
                }
            }
        }
        checked
    }
}

/// `residualControl`: a number for each field, or `{ tolerance; relTol; }`.
fn tolerances(d: &Dictionary) -> Result<Vec<Tolerance>> {
    d.entries()
        .map(|(key, _)| {
            let (absolute, relative) = match d.dict(key) {
                Some(sub) => (
                    sub.scalar("tolerance").unwrap_or(0.0),
                    sub.scalar("relTol").unwrap_or(0.0),
                ),
                None => (d.scalar(key).unwrap_or(f64::NAN), 0.0),
            };
            if absolute.is_nan() || absolute < 0.0 || relative.is_nan() || relative < 0.0 {
                return Err(SolverError::Setup(format!(
                    "PIMPLE residualControl: '{key}' needs a tolerance of zero or more"
                )));
            }
            Ok(Tolerance {
                key: key.trim_matches('"').to_owned(),
                absolute,
                relative,
            })
        })
        .collect()
}

/// The initial residual each field started a pass with, `U` being the
/// largest of its components.
fn first_residuals(solves: &[(String, Performance)]) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = Vec::new();
    for (name, perf) in solves {
        let component = matches!(name.as_str(), "Ux" | "Uy" | "Uz");
        let name = if component { "U" } else { name.as_str() };
        match out.iter_mut().find(|(n, _)| n == name) {
            Some((_, r)) if component => *r = r.max(perf.initial_residual),
            Some(_) => {}
            None => out.push((name.to_owned(), perf.initial_residual)),
        }
    }
    out
}

/// What the pressure corrections of a pass read.
struct Setting<'a> {
    mesh: &'a PolyMesh,
    fv: &'a FvGeometry,
    u_bc: &'a VectorBoundary,
    p_bc: &'a Boundary,
    schemes: &'a Schemes,
    algorithm: &'a Algorithm,
    need_reference: bool,
    frames: Option<&'a Frames>,
    valid: [bool; 3],
    /// The pressure's solver, and the one of the last solve of a step.
    solver: (LinearSolver, vortia_fv::Controls),
    last_solver: (LinearSolver, vortia_fv::Controls),
    consistent: Option<Simplec>,
}

/// The flow a pass works on.
struct Flow {
    u: Vec<Vec3>,
    p: Vec<f64>,
    phi: Vec<f64>,
}

impl Setting<'_> {
    /// Changes `phi` the least it takes for no cell to gain or lose mass. `still` are the
    /// pressure's conditions for a change of it.
    fn conserve(&self, phi: &mut [f64], still: &Boundary) -> Result<Performance> {
        let (mesh, fv) = (self.mesh, self.fv);
        let sn_grad = self.schemes.pressure_sn_grad.without_correction();
        let one = vec![1.0; mesh.n_faces()];
        let mut m = LduMatrix::new(mesh);
        ops::laplacian(&mut m, mesh, fv, still, &one, sn_grad)?;
        let div = ops::surface_integrate(mesh, fv, phi);
        for ((s, &d), &v) in m.source.iter_mut().zip(&div).zip(fv.volumes()) {
            *s += v * d;
        }
        if self.need_reference {
            ops::set_reference(&mut m, self.algorithm.ref_cell, 0.0);
        }
        let (solver, controls) = &self.last_solver;
        let mut change = vec![0.0; mesh.n_cells()];
        let perf = solver.solve(&m, &mut change, controls)?;
        let flux = ops::laplacian_flux(mesh, fv, still, &one, sn_grad, &change);
        for (phi, f) in phi.iter_mut().zip(flux) {
            *phi -= f;
        }
        Ok(perf)
    }

    /// The `nCorrectors` pressure corrections of a pass. `relax` is the
    /// pressure's under-relaxation; the flux takes the whole pressure, so mass
    /// is conserved in every pass. `rate` is what `∂U/∂t` takes of the velocity.
    fn correct_pressure(
        &self,
        flow: &mut Flow,
        u_eqn: &VectorMatrix,
        (rate, ddt_corr): (f64, &[f64]),
        (last_pass, relax): (bool, Option<f64>),
        mut record: impl FnMut(&str, Performance),
    ) -> Result<()> {
        let (mesh, fv) = (self.mesh, self.fv);
        let sn_grad = self.schemes.pressure_sn_grad;
        let r_au: Vec<f64> = u_eqn.a(mesh, fv).iter().map(|&a| 1.0 / a).collect();
        let r_au_f = self
            .schemes
            .pressure_mean
            .apply(mesh, fv, &r_au, &extrapolated(mesh, &r_au));
        // What `A` has beside the neighbours' coefficients is the time derivative's, and no less.
        let share = self.consistent.map(|simplec| {
            let cells = r_au
                .iter()
                .zip(&u_eqn.h1(fv))
                .map(|(&r, &h1)| 1.0 / (1.0 / r - h1).max(rate) - r)
                .collect();
            Share::new((mesh, fv), simplec, cells)
        });
        let plus = |own: &[f64], more: Option<&Vec<f64>>| match more {
            Some(more) => own.iter().zip(more).map(|(a, b)| a + b).collect(),
            None => own.to_vec(),
        };
        let r_atu = plus(&r_au, share.as_ref().map(|s| &s.cells));
        let r_atu_f = plus(&r_au_f, share.as_ref().map(|s| &s.faces));
        for corr in 1..=self.algorithm.n_correctors {
            let h = u_eqn.h(mesh, fv, &flow.u, self.valid);
            let mut hbya: Vec<Vec3> = h.iter().zip(&r_au).map(|(&h, &r)| h * r).collect();
            let hbya_b = constrained_boundary(mesh, self.u_bc, &flow.u, &hbya);
            let mut phi_hbya = dot_interpolate_with(self.schemes.flux, mesh, fv, &hbya, &hbya_b);
            for ((f, &r), &c) in phi_hbya.iter_mut().zip(&r_au_f).zip(ddt_corr) {
                *f += r * c;
            }
            if let Some(frames) = self.frames {
                frames.make_relative(&mut phi_hbya);
            }
            if self.need_reference {
                adjust_phi(mesh, self.u_bc, &mut phi_hbya)?;
            }
            if let Some(share) = &share {
                share.add((mesh, fv), (self.p_bc, &flow.p), (&mut phi_hbya, &mut hbya));
            }
            let p_before = relax.map(|_| flow.p.clone());

            for non_orth in 0..=self.algorithm.n_non_orth {
                let mut m = LduMatrix::new(mesh);
                ops::laplacian(
                    &mut m,
                    mesh,
                    fv,
                    self.p_bc,
                    &r_atu_f,
                    sn_grad.without_correction(),
                )?;
                // The correction is explicit, from the pressure the matrix is
                // assembled with; its flux goes into the face flux as well.
                let corrected = (sn_grad == SnGrad::Corrected).then(|| {
                    explicit::laplacian_correction(
                        (mesh, fv),
                        self.p_bc,
                        &flow.p,
                        &r_atu_f,
                        self.schemes.pressure_limit,
                    )
                });
                if let Some(flux) = &corrected {
                    correction::subtract_divergence(&mut m.source, mesh, flux);
                }
                let div = ops::surface_integrate(mesh, fv, &phi_hbya);
                for ((s, &d), &v) in m.source.iter_mut().zip(&div).zip(fv.volumes()) {
                    *s += v * d;
                }
                if self.need_reference {
                    ops::set_reference(&mut m, self.algorithm.ref_cell, self.algorithm.ref_value);
                }
                let last = non_orth == self.algorithm.n_non_orth;
                let final_solve = last_pass && last && corr == self.algorithm.n_correctors;
                let (solver, controls) = if final_solve {
                    &self.last_solver
                } else {
                    &self.solver
                };
                let perf = solver.solve(&m, &mut flow.p, controls)?;
                record("p", perf);
                if last {
                    let mut flux = ops::laplacian_flux(
                        mesh,
                        fv,
                        self.p_bc,
                        &r_atu_f,
                        sn_grad.without_correction(),
                        &flow.p,
                    );
                    for (x, c) in flux.iter_mut().zip(corrected.iter().flatten()) {
                        *x += c;
                    }
                    for ((f, &a), &b) in flow.phi.iter_mut().zip(&phi_hbya).zip(&flux) {
                        *f = a - b;
                    }
                }
            }

            if let (Some(alpha), Some(before)) = (relax, &p_before) {
                for (p, &b) in flow.p.iter_mut().zip(before) {
                    *p = b + alpha * (*p - b);
                }
            }
            let grad_p = ops::grad(mesh, fv, self.p_bc, &flow.p);
            for (((uc, &hb), &r), &g) in flow.u.iter_mut().zip(&hbya).zip(&r_atu).zip(&grad_p) {
                *uc = hb - g * r;
            }
        }
        Ok(())
    }
}

/// Starts a step from the straight line through the last two, when there
/// are two.
fn extrapolate(flow: &mut Flow, past: &Past, dt: f64) {
    let (Some(u), Some(phi), Some(before)) = (past.u.older(), past.phi.older(), past.before())
    else {
        return;
    };
    let r = dt / before;
    for (x, &b) in flow.u.iter_mut().zip(u) {
        *x = marching::extrapolated_vec(*x, b, r);
    }
    for (x, &b) in flow.phi.iter_mut().zip(phi) {
        *x = marching::extrapolated(*x, b, r);
    }
}

/// Runs the case and returns what each time step did. `log` receives the
/// lines OpenFOAM would print.
pub fn run(case: &Case, mut log: impl FnMut(&str)) -> Result<Vec<Step>> {
    check_models(
        case,
        Takes {
            mean_flow: true,
            frames: true,
        },
    )?;
    let run = RunControl::read_adjustable(case)?;
    let start = case.dir.join(&run.start_name);
    let sliding = Sliding::read(case, &run)?;
    let mut place = match &sliding {
        Some(sliding) => {
            // What the mesh is refused for does not change as it turns.
            case.mesh_at_rest()?;
            sliding.at(run.start_time, &VectorField::read(start.join("U"))?)?
        }
        None => {
            let (mesh, fv) = case.turning_mesh()?;
            let frames = Frames::read(case, &mesh, &fv)?;
            Place { mesh, fv, frames }
        }
    };
    let Place { mesh, fv, frames } = &place;
    let nu = transport_property(case, "nu", KINEMATIC_DIFFUSIVITY)?;
    let schemes = Schemes::read_for(case, "p", false)?;
    let consistent = Simplec::read(case, "PIMPLE")?;
    let pimple = Algorithm::read(case, "PIMPLE", mesh.n_cells())?;
    let passes = Passes::read(case, schemes.ddt)?;
    let relaxation = Relaxation::read(case);
    // As OpenFOAM: the last pass takes the `Final` factor, or the plain one.
    let equation_factor = |name: &str, last: bool| {
        last.then(|| relaxation.equation(&format!("{name}Final")))
            .flatten()
            .or_else(|| relaxation.equation(name))
    };
    let field_factor = |name: &str, last: bool| {
        last.then(|| relaxation.field(&format!("{name}Final")))
            .flatten()
            .or_else(|| relaxation.field(name))
            .filter(|a| *a != 1.0)
    };
    let u_final = LinearSolver::read(case, "UFinal")?;
    let u_first = if passes.n > 1 {
        LinearSolver::read(case, "U")?
    } else {
        u_final
    };

    let FlowFields {
        mut u_field,
        mut p_field,
        mut u_bc,
        p_bc,
        u,
        p,
        mut phi,
        need_reference,
    } = FlowFields::read(&start, mesh, fv)?;
    if let Some(frames) = frames {
        frames.start(mesh, &start, &mut u_bc, &mut phi)?;
    }
    let model_factor = |name: &str| equation_factor(name, true);
    let mut turbulence =
        Turbulence::read(case, mesh, fv, &start, nu, (&u_bc, &u, &[]), model_factor)?;
    if let Some(t) = turbulence.as_mut() {
        t.make_transient(case, &start, mesh.n_cells())?;
    }
    let mut heat = Heat::read(case, mesh, &start, nu, model_factor)?;
    if let Some(h) = heat.as_mut() {
        h.make_transient(case, &start, mesh.n_cells())?;
    }
    let mut mean_flow = MeanFlow::read(case, &start, fv)?;
    let solver = LinearSolver::read(case, "p")?;
    let last_solver = LinearSolver::read(case, "pFinal")?;
    let still = p_bc.homogeneous();
    let names = ["Ux", "Uy", "Uz"];
    let mut flow = Flow { u, p, phi };

    let mut monitors = Monitors::read(case, (mesh, fv), &run.start_name, &mut log)?;
    let mut past = Past::read(schemes.ddt, &start, mesh)?;
    if let (Some(sliding), Some(dt)) = (&sliding, past.goes_on_from()) {
        let then = sliding.at(run.start_time - dt, &u_field)?;
        past.start_from(
            |phi| then.mesh.from_moved_faces(&mesh.to_file_faces(phi)),
            (
                (&then.mesh, &then.fv),
                (&u_bc, then.frames.as_ref()),
                schemes.flux,
            ),
        );
    }
    let mut steps = Vec::new();
    let mut clock = Clock::new(&run);
    loop {
        crate::cancel::check()?;
        let rate = courant_rate(&place.mesh, place.fv.volumes(), &flow.phi);
        let previous = clock.delta_t();
        let Some(tick) = clock.advance(rate)? else {
            break;
        };
        let name = tick.name;
        let delta_t = tick.delta_t;
        if run.adjust.is_some() {
            log(&format!("Courant Number max: {}\n", rate * previous));
            log(&format!("deltaT = {delta_t}\n"));
        }
        log(&format!("Time = {name}\n\n"));
        past.begin(&flow.u, &flow.phi, delta_t)?;
        if let Some(t) = turbulence.as_mut() {
            t.begin_step(delta_t, past.before())?;
        }
        if let Some(h) = heat.as_mut() {
            h.begin_step(delta_t, past.before())?;
        }
        if let Some(sliding) = &sliding {
            let next = sliding.at(tick.time, &u_field)?;
            let now = (
                (&place.mesh, &place.fv),
                (&u_bc, place.frames.as_ref()),
                schemes.flux,
            );
            past.moved(now, &next.mesh);
            flow.phi = (next.mesh).from_moved_faces(&place.mesh.to_file_faces(&flow.phi));
            place = next;
            if let Some(frames) = &place.frames {
                frames.turn_walls(&place.mesh, &mut u_bc)?;
            }
            if let Some(t) = turbulence.as_mut() {
                t.moved(&place.mesh, &place.fv)?;
            }
            monitors.moved(&place.mesh, &place.fv);
        }
        let Place { mesh, fv, frames } = &place;
        let frames = frames.as_ref();
        let setting = Setting {
            mesh,
            fv,
            u_bc: &u_bc,
            p_bc: &p_bc,
            schemes: &schemes,
            algorithm: &pimple,
            need_reference,
            frames,
            valid: solution_directions(mesh, fv),
            solver,
            last_solver,
            consistent,
        };
        let ddt = past.ddt(mesh, fv);
        let ddt_corr = past.ddt_corr(((mesh, fv), (&u_bc, frames), schemes.flux), pimple.coupling);
        if passes.extrapolate {
            extrapolate(&mut flow, &past, delta_t);
        }

        let mut solves: Vec<(String, Performance)> = Vec::new();
        let mut first = Vec::new();
        let mut converged = false;
        if sliding.is_some() {
            let perf = setting.conserve(&mut flow.phi, &still)?;
            log(&solve_line("pcorr", &perf));
        }
        for pass in 1..=passes.n {
            crate::cancel::check()?;
            // A converged step still takes one last pass, with the `Final`
            // solvers and the turbulence model.
            let last = pass == passes.n || converged;
            if passes.n > 1 {
                log(&format!("PIMPLE: iteration {pass}\n"));
            }
            let from = solves.len();
            let (nu_cells, nu_boundary, nu_faces) = match &turbulence {
                Some(t) => t.nu_eff(mesh, fv),
                None => (
                    vec![nu; mesh.n_cells()],
                    laminar(mesh, nu),
                    vec![nu; mesh.n_faces()],
                ),
            };
            let mut u_eqn = momentum_equation(
                (mesh, fv),
                (&u_bc, &flow.u, &flow.phi),
                &Viscosity {
                    cells: &nu_cells,
                    boundary: &nu_boundary,
                    faces: &nu_faces,
                },
                &schemes,
                None,
            )?;
            u_eqn.add(&ddt);
            if let Some(alpha) = equation_factor("U", last) {
                u_eqn.relax(mesh, &flow.u, alpha);
            }
            if let Some(force) = &mean_flow {
                force.push(&mut u_eqn, fv);
            }
            if let Some(frames) = frames {
                frames.push(&mut u_eqn, fv, &flow.u);
            }

            if pimple.momentum_predictor {
                let grad_p = ops::grad(mesh, fv, &p_bc, &flow.p);
                let extra: Vec<Vec3> = grad_p
                    .iter()
                    .zip(fv.volumes())
                    .map(|(&g, &v)| (g * -1.0) * v)
                    .collect();
                let (solver, controls) = if last { &u_final } else { &u_first };
                let perfs = u_eqn.solve_segregated(
                    mesh,
                    &mut flow.u,
                    Some(&extra),
                    setting.valid,
                    |m, x, _| solver.solve(m, x, controls),
                )?;
                for (cmpt, perf) in perfs {
                    let field = names.get(cmpt).copied().unwrap_or("U");
                    log(&solve_line(field, &perf));
                    solves.push((field.to_owned(), perf));
                }
            }

            setting.correct_pressure(
                &mut flow,
                &u_eqn,
                (past.rate(), &ddt_corr),
                (last, field_factor("p", last)),
                |field, perf| {
                    log(&solve_line(field, &perf));
                    solves.push((field.to_owned(), perf));
                },
            )?;

            if let Some(force) = mean_flow.as_mut() {
                let r_a: Vec<f64> = u_eqn.a(mesh, fv).iter().map(|&a| 1.0 / a).collect();
                force.correct(fv, &mut flow.u, &r_a, Some(past.rate()), &mut log);
            }

            runaway::check(&name, &flow.u)?;
            if let Some(t) = turbulence
                .as_mut()
                .filter(|_| last || !passes.model_in_last_only)
            {
                solves.extend(t.correct(mesh, fv, &flow.u, &u_bc, &flow.phi, &mut log)?);
            }
            if last {
                break;
            }
            let now = first_residuals(solves.get(from..).unwrap_or_default());
            if pass == 1 {
                first = now;
            } else {
                converged = passes.converged(&first, &now);
            }
        }
        if let Some(h) = heat.as_mut() {
            solves.extend(h.solve(mesh, fv, &flow.phi, turbulence.as_ref(), &mut log)?);
        }

        let written = tick.writes;
        if !monitors.is_empty() {
            let nu_boundary = match &turbulence {
                Some(t) => t.nu_eff(mesh, fv).1,
                None => laminar(mesh, nu),
            };
            let flow = Snapshot {
                mesh,
                fv,
                u: &flow.u,
                p: &flow.p,
                u_bc: &u_bc,
                p_bc: &p_bc,
                compressible: false,
                nu_boundary: &nu_boundary,
                t: heat.as_ref().map(Heat::everywhere),
                frames,
                numbers: &periodic_numbers(mean_flow.as_ref(), heat.as_ref()),
            };
            monitors.record(&flow, tick.time, delta_t)?;
            if written {
                monitors.write(&flow, &case.dir, &name, (&u_field, &p_field))?;
            }
        }
        if written {
            if let Some(frames) = frames {
                frames.store(mesh, &mut u_field, &u_bc.face_values(mesh, &flow.u));
            }
            write_flow(
                &case.dir,
                &name,
                (&mut u_field, &flow.u),
                (&mut p_field, &flow.p),
            )?;
            flux_field(mesh, &flow.phi).write(&case.dir, &name)?;
            if let Some(force) = &mean_flow {
                force.write(&case.dir, &name)?;
            }
            if let Some(t) = turbulence.as_mut() {
                t.write(mesh, &case.dir, &name)?;
            }
            if let Some(h) = &heat {
                h.write((mesh, fv), turbulence.as_ref(), &case.dir, &name)?;
            }
            past.write(&case.dir, &name, mesh, &u_field, (tick.time, steps.len()))?;
            if let Some(sliding) = &sliding {
                sliding.write(&place, case, &name)?;
            }
        }
        steps.push(Step {
            time: name,
            solves,
            written,
        });
    }
    monitors.flush()?;
    log("End\n");
    Ok(steps)
}
