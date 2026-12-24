//! Steady incompressible potential flow: irrotational, inviscid, `∇²Φ = 0`, `U = ∇Φ`.
//!
//! The engine's counterpart of OpenFOAM's `potentialFoam` (OpenFOAM, GPL-3.0-or-later), with
//! the conditions read from the same `U` and `p`: a patch where `p` is fixed holds `Φ = 0`
//! (the outlet), a patch where `U` is fixed has the normal derivative `∂Φ/∂n = U·n` (an inlet
//! with its velocity, a wall with none), and every other patch has none. The flux is the
//! Laplacian's own, so mass is conserved to the linear solver's tolerance.
//!
//! This solves **no viscosity and no turbulence**: there is no boundary layer, no separation and
//! no drag. The pressure written is Bernoulli's, `p = ½(U_ref² − |U|²)` (kinematic, relative to
//! the mean speed on the patches where `p` is fixed), which holds only along the potential
//! flow. Compare it with a viscous run for what the walls change, never as a prediction of one.

use vortia_core::Vec3;
use vortia_fv::ops;
use vortia_fv::{Boundary, LduMatrix, Performance, ScalarBc, VectorBc};
use vortia_mesh::PatchKind;

use crate::case::Case;
use crate::control::{LinearSolver, RunControl, solve_line};
use crate::error::{Result, SolverError};
use crate::ico::{FlowFields, flux_field, write_flow};

/// The one solve of a potential run.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub time: String,
    pub solves: Vec<Performance>,
    pub written: bool,
}

/// Runs the case: one linear solve, written as the first time step.
pub fn run(case: &Case, mut log: impl FnMut(&str)) -> Result<Vec<Step>> {
    let (mesh, fv) = case.mesh()?;
    let run = RunControl::read(case)?;
    let start = case.dir.join(&run.start_name);
    let FlowFields {
        mut u_field,
        mut p_field,
        u_bc,
        p_bc,
        ..
    } = FlowFields::read(&start, &mesh, &fv)?;
    let (solver, controls) = LinearSolver::read(case, "Phi")?;
    let sn_grad = case.uncorrected_sn_grad("laplacian(1,Phi)")?;
    case.require_gauss_linear_grad("Phi")?;

    // Φ's conditions from the flow's.
    let mut conditions = Vec::with_capacity(mesh.patches().len());
    let mut has_level = false;
    for ((patch, pc), uc) in mesh
        .patches()
        .iter()
        .zip(&p_bc.conditions)
        .zip(&u_bc.conditions)
    {
        let normal = |f: usize| {
            let s = fv.geo.face_areas.get(f).copied().unwrap_or_default();
            let m = fv.mag_sf.get(f).copied().unwrap_or(0.0);
            if m > 0.0 { s / m } else { Vec3::default() }
        };
        let bc = if patch.kind == PatchKind::Empty {
            ScalarBc::Empty
        } else if matches!(pc, ScalarBc::FixedValue(_)) {
            has_level = true;
            ScalarBc::FixedValue(vec![0.0; patch.size])
        } else if let VectorBc::FixedValue(v) = uc {
            ScalarBc::FixedGradient(
                patch
                    .faces()
                    .zip(v)
                    .map(|(f, &v)| v.dot(normal(f)))
                    .collect(),
            )
        } else {
            ScalarBc::ZeroGradient
        };
        conditions.push(bc);
    }
    if !has_level {
        return Err(SolverError::Setup(
            "potential flow needs a patch where p is fixed (the outlet): without one Φ has no level"
                .into(),
        ));
    }
    let phi_bc = Boundary { conditions };

    let name = run.name(1);
    log(&format!("Time = {name}\n\n"));
    let ones = vec![1.0; mesh.n_faces()];
    let mut m = LduMatrix::new(&mesh);
    ops::laplacian(&mut m, &mesh, &fv, &phi_bc, &ones, sn_grad)?;
    let mut potential = vec![0.0; mesh.n_cells()];
    let perf = solver.solve(&m, &mut potential, &controls)?;
    log(&solve_line("Phi", &perf));

    let flux = ops::laplacian_flux(&mesh, &fv, &phi_bc, &ones, sn_grad, &potential);
    let u: Vec<Vec3> = ops::grad(&mesh, &fv, &phi_bc, &potential);

    // Bernoulli against the mean speed where the pressure is fixed.
    let (mut sum_flux, mut sum_speed) = (0.0, 0.0);
    for (patch, pc) in mesh.patches().iter().zip(&p_bc.conditions) {
        if !matches!(pc, ScalarBc::FixedValue(_)) {
            continue;
        }
        for f in patch.faces() {
            let q = flux.get(f).copied().unwrap_or(0.0).abs();
            let speed = mesh
                .owner()
                .get(f)
                .and_then(|&c| u.get(c))
                .map_or(0.0, |u| u.norm());
            sum_flux += q;
            sum_speed += q * speed;
        }
    }
    let u_ref = if sum_flux > 0.0 {
        sum_speed / sum_flux
    } else {
        0.0
    };
    let p: Vec<f64> = u
        .iter()
        .map(|u| 0.5 * (u_ref * u_ref - u.dot(*u)))
        .collect();
    write_flow(&case.dir, &name, (&mut u_field, &u), (&mut p_field, &p))?;
    flux_field(&mesh, &flux).write(&case.dir, &name)?;
    log("End\n");
    Ok(vec![Step {
        time: name,
        solves: vec![perf],
        written: true,
    }])
}
