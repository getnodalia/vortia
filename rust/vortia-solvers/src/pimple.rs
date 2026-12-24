//! Transient incompressible flow with the PIMPLE algorithm, laminar or with
//! the k-ε model: `∂U/∂t + ∇·(φ U) − ∇·(ν_eff (∇U + ∇Uᵀ)) = −∇p`, `∇·U = 0`.
//!
//! The engine's counterpart of OpenFOAM's `pimpleFoam` and of the
//! `incompressibleFluid` module OpenFOAM 13 runs with `foamRun` (OpenFOAM,
//! GPL-3.0-or-later), for one outer corrector, where PIMPLE is PISO: the
//! momentum predictor with the Euler time derivative, then `nCorrectors`
//! pressure corrections (`HbyA`, its flux with the `ddtCorr` coupling term,
//! the pressure equation, the corrected flux and velocity) and then the
//! turbulence model's time step. The momentum and turbulence equations and
//! the last pressure solve use the `Final` dictionaries of `fvSolution`, as
//! the only outer iteration of a step is its final one.
//!
//! It reads `U`, `p` (and `phi` when present), `nu` from
//! `constant/transportProperties` or OpenFOAM 13's `physicalProperties`, and
//! with a model the fields of `momentumTransport`. It writes them back with
//! `phi`.

use vortia_core::Vec3;
use vortia_fv::correction;
use vortia_fv::ops;
use vortia_fv::vector::{dot_interpolate, solution_directions};
use vortia_fv::{LduMatrix, VectorMatrix};

use crate::case::{Case, KINEMATIC_DIFFUSIVITY};
use crate::control::{Clock, LinearSolver, RunControl, solve_line};
use crate::error::{Result, SolverError};
use crate::explicit;
use crate::heat::Heat;
use crate::ico::{
    Algorithm, FlowFields, Step, adjust_phi, constrained_boundary, courant_rate, ddt_corr,
    extrapolated, flux_field, write_flow,
};
use crate::laplacian::{Ddt, transport_property};
use crate::rans::Turbulence;
use crate::simple::{Relaxation, Schemes, Viscosity, check_models, momentum_equation};
use vortia_fv::ops::SnGrad;

/// Runs the case and returns what each time step did. `log` receives the
/// lines OpenFOAM would print.
pub fn run(case: &Case, mut log: impl FnMut(&str)) -> Result<Vec<Step>> {
    let (mesh, fv) = case.mesh()?;
    check_models(case)?;
    let nu = transport_property(case, "nu", KINEMATIC_DIFFUSIVITY)?;
    let schemes = Schemes::read_for(case, "p", Ddt::Euler)?;
    let pimple = Algorithm::read(case, "PIMPLE", mesh.n_cells())?;
    let outer = case
        .solution
        .dict("PIMPLE")
        .and_then(|d| d.label("nOuterCorrectors"))
        .unwrap_or(1);
    if outer != 1 {
        return Err(SolverError::Setup(format!(
            "PIMPLE nOuterCorrectors {outer} is not supported yet; use 1 (PISO)"
        )));
    }
    let relaxation = Relaxation::read(case);
    let final_relax = |name: &str| {
        relaxation
            .equation(&format!("{name}Final"))
            .or_else(|| relaxation.equation(name))
    };
    let (u_solver, u_controls) = LinearSolver::read(case, "UFinal")?;
    let (p_solver, p_controls) = LinearSolver::read(case, "p")?;
    let (p_final_solver, p_final_controls) = LinearSolver::read(case, "pFinal")?;
    let run = RunControl::read(case)?;

    let start = case.dir.join(&run.start_name);
    let FlowFields {
        mut u_field,
        mut p_field,
        u_bc,
        p_bc,
        mut u,
        mut p,
        mut phi,
        need_reference,
    } = FlowFields::read(&start, &mesh, &fv)?;
    let mut turbulence =
        Turbulence::read(case, &mesh, &fv, &start, nu, (&u_bc, &u, &[]), final_relax)?;
    if let Some(t) = turbulence.as_mut() {
        t.make_transient(case)?;
    }
    if Heat::read(case, &mesh, &start, nu, final_relax)?.is_some() {
        return Err(SolverError::Setup(
            "a transient run does not solve the temperature yet; remove T or Pr".into(),
        ));
    }
    let valid = solution_directions(&mesh, &fv);
    let names = ["Ux", "Uy", "Uz"];
    let alpha_u = final_relax("U");

    let mut steps = Vec::new();
    let mut clock = Clock::new(&run);
    let volumes = fv.volumes().to_vec();
    loop {
        crate::cancel::check()?;
        let rate = courant_rate(&mesh, &volumes, &phi);
        let previous = clock.delta_t();
        let Some(tick) = clock.advance(rate)? else {
            break;
        };
        let name = tick.name;
        let delta_t = tick.delta_t;
        if run.adjust.is_some() {
            log(&format!(
                "Courant Number max: {}\ndeltaT = {delta_t}\n",
                rate * previous
            ));
        }
        log(&format!("Time = {name}\n\n"));
        let u_old = u.clone();
        let phi_old = phi.clone();
        let mut solves = Vec::new();

        let (nu_cells, nu_boundary, nu_faces) = match &turbulence {
            Some(t) => t.nu_eff(&mesh, &fv),
            None => (
                vec![nu; mesh.n_cells()],
                vec![Some(nu); mesh.n_faces().saturating_sub(mesh.n_internal_faces())],
                vec![nu; mesh.n_faces()],
            ),
        };
        let mut u_eqn = momentum_equation(
            (&mesh, &fv),
            (&u_bc, &u, &phi),
            &Viscosity {
                cells: &nu_cells,
                boundary: &nu_boundary,
                faces: &nu_faces,
            },
            &schemes,
            None,
        )?;
        u_eqn.add(&VectorMatrix::ddt_euler(&mesh, &fv, &u_old, delta_t)?);
        if let Some(alpha) = alpha_u {
            u_eqn.relax(&mesh, &u, alpha);
        }

        if pimple.momentum_predictor {
            let grad_p = ops::grad(&mesh, &fv, &p_bc, &p);
            let extra: Vec<Vec3> = grad_p
                .iter()
                .zip(fv.volumes())
                .map(|(&g, &v)| (g * -1.0) * v)
                .collect();
            let perfs = u_eqn.solve_segregated(&mesh, &mut u, Some(&extra), valid, |m, x, _| {
                u_solver.solve(m, x, &u_controls)
            })?;
            for (cmpt, perf) in perfs {
                let field = names.get(cmpt).copied().unwrap_or("U");
                log(&solve_line(field, &perf));
                solves.push((field.to_owned(), perf));
            }
        }

        let ddt_corr = ddt_corr(&mesh, &fv, &u_bc, &u_old, &phi_old, delta_t);
        for corr in 1..=pimple.n_correctors {
            let r_au: Vec<f64> = u_eqn.a(&mesh, &fv).iter().map(|&a| 1.0 / a).collect();
            let h = u_eqn.h(&mesh, &fv, &u, valid);
            let hbya: Vec<Vec3> = h.iter().zip(&r_au).map(|(&h, &r)| h * r).collect();
            let hbya_b = constrained_boundary(&mesh, &u_bc, &u, &hbya);
            let r_au_f = ops::interpolate_linear(&mesh, &fv, &r_au, &extrapolated(&mesh, &r_au));
            let mut phi_hbya = dot_interpolate(&mesh, &fv, &hbya, &hbya_b);
            for ((f, &r), &c) in phi_hbya.iter_mut().zip(&r_au_f).zip(&ddt_corr) {
                *f += r * c;
            }
            if need_reference {
                adjust_phi(&mesh, &u_bc, &mut phi_hbya)?;
            }

            for non_orth in 0..=pimple.n_non_orth {
                let mut m = LduMatrix::new(&mesh);
                ops::laplacian(
                    &mut m,
                    &mesh,
                    &fv,
                    &p_bc,
                    &r_au_f,
                    schemes.pressure_sn_grad.without_correction(),
                )?;
                // The correction is explicit, from the pressure the matrix is
                // assembled with; its flux goes into the face flux as well.
                let corrected = (schemes.pressure_sn_grad == SnGrad::Corrected).then(|| {
                    explicit::pressure_laplacian_correction((&mesh, &fv), &p_bc, &p, &r_au_f)
                });
                if let Some(flux) = &corrected {
                    correction::subtract_divergence(&mut m.source, &mesh, flux);
                }
                let div = ops::surface_integrate(&mesh, &fv, &phi_hbya);
                for ((s, &d), &v) in m.source.iter_mut().zip(&div).zip(fv.volumes()) {
                    *s += v * d;
                }
                if need_reference {
                    ops::set_reference(&mut m, pimple.ref_cell, pimple.ref_value);
                }
                let last = non_orth == pimple.n_non_orth;
                let perf = if corr == pimple.n_correctors && last {
                    p_final_solver.solve(&m, &mut p, &p_final_controls)?
                } else {
                    p_solver.solve(&m, &mut p, &p_controls)?
                };
                log(&solve_line("p", &perf));
                solves.push(("p".to_owned(), perf));
                if last {
                    let mut flux = ops::laplacian_flux(
                        &mesh,
                        &fv,
                        &p_bc,
                        &r_au_f,
                        schemes.pressure_sn_grad.without_correction(),
                        &p,
                    );
                    for (x, c) in flux.iter_mut().zip(corrected.iter().flatten()) {
                        *x += c;
                    }
                    for ((f, &a), &b) in phi.iter_mut().zip(&phi_hbya).zip(&flux) {
                        *f = a - b;
                    }
                }
            }

            let grad_p = ops::grad(&mesh, &fv, &p_bc, &p);
            for (((uc, &hb), &r), &g) in u.iter_mut().zip(&hbya).zip(&r_au).zip(&grad_p) {
                *uc = hb - g * r;
            }
        }

        if let Some(t) = turbulence.as_mut() {
            t.set_delta_t(delta_t);
            solves.extend(t.correct(&mesh, &fv, &u, &u_bc, &phi, &mut log)?);
        }

        let written = tick.writes;
        if written {
            write_flow(&case.dir, &name, (&mut u_field, &u), (&mut p_field, &p))?;
            flux_field(&mesh, &phi).write(&case.dir, &name)?;
            if let Some(t) = &turbulence {
                t.write(&mesh, &case.dir, &name)?;
            }
        }
        steps.push(Step {
            time: name,
            solves,
            written,
        });
    }
    log("End\n");
    Ok(steps)
}
