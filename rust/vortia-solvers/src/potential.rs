//! Potential flow: incompressible, inviscid, irrotational (`U = ∇Φ`, `∇²Φ = 0`).
//!
//! The engine's counterpart of OpenFOAM's `potentialFoam` (OpenFOAM, GPL-3.0-or-later). It is a
//! different physical model from `simpleFoam`, not a simpler run of it, and the files it writes
//! say so only through the application name, so results must be labelled with it:
//!
//! - no viscosity and no turbulence: there is no boundary layer, no separation and no wake, so
//!   a body in the stream has zero drag (d'Alembert) and the pressure is the one Bernoulli gives;
//! - every wall is a slip wall: the flux through it is zero and the tangential speed is free;
//! - an inlet is a fixed flux (the velocity of its `U`, along its normal), an outlet a fixed
//!   `Φ = 0`; any other patch has no flux.
//!
//! The solution is the flux `φ = −∇Φ·S` of the potential, so continuity holds to the linear
//! solver's tolerance; the cell velocity is its reconstruction (`fvc::reconstruct(phi)`, as
//! `potentialFoam` does). The kinematic pressure is Bernoulli's, `p = H − |U|²/2`, with the head
//! `H` that makes the mean pressure over the outlet patches zero, as the case's `p` asks there.
//! It reads `U` and `p` (their conditions), `fvSolution` entries `Phi` (the linear solver) and
//! `potentialFlow/nNonOrthogonalCorrectors`, and writes `U`, `p` and `phi`.

use vortia_core::Vec3;
use vortia_fv::ops::{self, SnGrad};
use vortia_fv::surface::reconstruct;
use vortia_fv::{Boundary, FvGeometry, LduMatrix, ScalarBc, VectorBc};
use vortia_mesh::{PatchKind, PolyMesh};

use crate::case::Case;
use crate::control::{LinearSolver, RunControl, solve_line};
use crate::error::{Result, SolverError};
use crate::ico::{FlowFields, flux_field, write_flow};
use crate::laplacian::{Step, sn_grad};

/// The conditions of `Φ` from those of `U` and `p`: fixed `Φ = 0` where `p` is fixed, a flux
/// where `U` is a fixed value (zero for a wall, so slip), no flux elsewhere.
fn potential_boundary(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    fields: &FlowFields,
) -> Result<(Boundary, Vec<String>)> {
    let mut conditions = Vec::with_capacity(mesh.patches().len());
    let mut notes = Vec::new();
    for ((patch, u), p) in mesh
        .patches()
        .iter()
        .zip(&fields.u_bc.conditions)
        .zip(&fields.p_bc.conditions)
    {
        let bc = match (p, u) {
            (_, _) if patch.kind == PatchKind::Empty => ScalarBc::Empty,
            (ScalarBc::FixedValue(_), _) => {
                if let VectorBc::FixedValue(v) = u
                    && v.iter().any(|v| v.dot(*v) > 0.0)
                {
                    notes.push(format!(
                        "patch '{}' fixes both U and p; the potential takes the pressure and ignores U there",
                        patch.name
                    ));
                }
                ScalarBc::FixedValue(vec![0.0; patch.size])
            }
            (_, VectorBc::FixedValue(values)) => {
                let mut gradient = Vec::with_capacity(patch.size);
                for (f, v) in patch.faces().zip(values) {
                    let (Some(&sf), Some(&mag)) = (fv.geo.face_areas.get(f), fv.mag_sf.get(f))
                    else {
                        return Err(SolverError::Setup("the mesh has no face geometry".into()));
                    };
                    gradient.push(if mag > 0.0 { v.dot(sf) / mag } else { 0.0 });
                }
                ScalarBc::FixedGradient(gradient)
            }
            (_, VectorBc::ZeroGradient) => {
                return Err(SolverError::Setup(format!(
                    "patch '{}': U is a zero gradient with no fixed pressure, so the potential flow has nothing to fix there",
                    patch.name
                )));
            }
            _ => ScalarBc::ZeroGradient,
        };
        conditions.push(bc);
    }
    if !conditions
        .iter()
        .any(|c| matches!(c, ScalarBc::FixedValue(_)))
    {
        return Err(SolverError::Setup(
            "the potential flow needs an outlet whose pressure is fixed (it fixes Φ)".into(),
        ));
    }
    if !conditions
        .iter()
        .any(|c| matches!(c, ScalarBc::FixedGradient(g) if g.iter().any(|v| *v != 0.0)))
    {
        return Err(SolverError::Setup(
            "the potential flow needs an inlet whose velocity is fixed and not zero".into(),
        ));
    }
    Ok((Boundary { conditions }, notes))
}

/// The face flux of the solved potential, with the explicit non-orthogonal part the matrix
/// carried, so that it balances in every cell.
fn flux(mesh: &PolyMesh, fv: &FvGeometry, bc: &Boundary, phi: &[f64], sn: SnGrad) -> Vec<f64> {
    let ones = vec![1.0; mesh.n_faces()];
    let mut out = ops::laplacian_flux(mesh, fv, bc, &ones, sn, phi);
    if sn == SnGrad::Corrected {
        let g = ops::grad(mesh, fv, bc, phi);
        for f in 0..mesh.n_internal_faces() {
            let (Some(&l), Some(&u), Some(&w), Some(&cv), Some(&mag)) = (
                mesh.owner().get(f),
                mesh.neighbour().get(f),
                fv.weights.get(f),
                fv.corr_vecs.get(f),
                fv.mag_sf.get(f),
            ) else {
                continue;
            };
            let (Some(&gl), Some(&gu)) = (g.get(l), g.get(u)) else {
                continue;
            };
            if let Some(o) = out.get_mut(f) {
                *o += mag * cv.dot(gl * w + gu * (1.0 - w));
            }
        }
    }
    out
}

/// Runs the case. One step: the potential is linear, so there is nothing to iterate on beyond
/// the non-orthogonal correctors.
pub fn run(case: &Case, mut log: impl FnMut(&str)) -> Result<Vec<Step>> {
    let (mesh, fv) = case.mesh()?;
    let run = RunControl::read(case)?;
    let start = case.dir.join(&run.start_name);
    let mut fields = FlowFields::read(&start, &mesh, &fv)?;
    let (bc, notes) = potential_boundary(&mesh, &fv, &fields)?;
    for note in notes {
        log(&format!("Note: {note}\n"));
    }
    let sn = sn_grad(case, "laplacian(1,Phi)", "Phi")?;
    let (solver, controls) = LinearSolver::read(case, "Phi")?;
    let n_corr = case.non_orthogonal_correctors("potentialFlow");

    log("Calculating potential flow (incompressible, inviscid, irrotational)\n");
    let mut phi_cells = vec![0.0; mesh.n_cells()];
    let mut solves = Vec::new();
    for _ in 0..=n_corr {
        crate::cancel::check()?;
        let mut m = LduMatrix::new(&mesh);
        ops::diffusion(&mut m, &mesh, &fv, &bc, 1.0, sn, &phi_cells)?;
        let perf = solver.solve(&m, &mut phi_cells, &controls)?;
        log(&solve_line("Phi", &perf));
        solves.push(perf);
    }

    let phi = flux(&mesh, &fv, &bc, &phi_cells, sn);
    let u: Vec<Vec3> = reconstruct(&mesh, &fv, &phi);
    let kinetic: Vec<f64> = u.iter().map(|v| 0.5 * v.dot(*v)).collect();

    // The head that gives the outlets zero mean pressure, as their fixed `p` says.
    let (mut area, mut weighted) = (0.0, 0.0);
    for (patch, cond) in mesh.patches().iter().zip(&fields.p_bc.conditions) {
        if !matches!(cond, ScalarBc::FixedValue(_)) {
            continue;
        }
        for f in patch.faces() {
            let (Some(&c), Some(&a)) = (mesh.owner().get(f), fv.mag_sf.get(f)) else {
                continue;
            };
            area += a;
            weighted += a * kinetic.get(c).copied().unwrap_or(0.0);
        }
    }
    let head = if area > 0.0 { weighted / area } else { 0.0 };
    let p: Vec<f64> = kinetic.iter().map(|k| head - k).collect();

    let name = run.name(1);
    write_flow(
        &case.dir,
        &name,
        (&mut fields.u_field, &u),
        (&mut fields.p_field, &p),
    )?;
    flux_field(&mesh, &phi).write(&case.dir, &name)?;
    log("End\n");
    Ok(vec![Step {
        time: name,
        solves,
        written: true,
    }])
}
