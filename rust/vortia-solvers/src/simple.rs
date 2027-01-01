//! Steady incompressible flow with the SIMPLE algorithm:
//! `∇·(φ U) − ∇·(ν_eff (∇U + ∇Uᵀ)) = −∇p`, `∇·U = 0`.
//!
//! The engine's counterpart of OpenFOAM's `simpleFoam` (OpenFOAM,
//! GPL-3.0-or-later), laminar (`Stokes`) or with the k-ε or k-ω SST
//! model, `ν_eff = ν + ν_t`. Its pieces come in the same
//! order: the under-relaxed momentum equation and predictor, `HbyA` and its
//! flux, the pressure equation, the corrected flux, the relaxed pressure, the
//! corrected velocity and then the turbulence model. Each iteration is one
//! "time" step; `consistent yes` makes it SIMPLEC, which needs little relaxation
//! and far fewer iterations. The run stops early when every field in
//! `SIMPLE/residualControl` starts its iteration below its tolerance, or when `openingsControl` says
//! that nothing moves at its inlets and outlets any more ([`crate::openings`]). It reads `U`, `p`
//! (and `phi` when present) and `nu`,
//! with a turbulence model also `k`, `nut` and `epsilon` or `omega`, and
//! writes them back with `phi`. With a `T` and a `Pr` in
//! `transportProperties` it also solves the temperature the flow carries
//! (see [`crate::heat`]).

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, Entry, pattern};
use vortia_fv::correction;
use vortia_fv::limited::GradScheme;
use vortia_fv::ops::{self, Convection, FaceMean, SnGrad};
use vortia_fv::stress::div_dev2_grad_t;
use vortia_fv::surface::sn_grad;
use vortia_fv::vector::{FaceScheme, VectorBoundary, dot_interpolate_with, solution_directions};
use vortia_fv::{Boundary, FvGeometry, LduMatrix, Performance, VectorMatrix};
use vortia_mesh::PolyMesh;

use crate::case::{Case, KINEMATIC_DIFFUSIVITY, read_dict};
use crate::control::{LinearSolver, RunControl, solve_line};
use crate::convergence::Watched;
use crate::driven::{Incompressible, PRESSURE_KINDS, VELOCITY_KINDS};
use crate::error::{Result, SolverError};
use crate::explicit;
use crate::frames::Frames;
use crate::heat::Heat;
use crate::ico::{
    Algorithm, FlowFields, Step, adjust_phi, constrained_boundary, extrapolated, flux_field,
    laminar, switch, write_flow,
};
use crate::laplacian::{Ddt, transport_property};
use crate::mean_flow::{MeanFlow, active_options, is_mean_flow};
use crate::monitors::{Monitors, Snapshot, periodic_numbers};
use crate::openings::{self, Crossing, Openings};
use crate::rans::{Model, Turbulence};
use crate::runaway;
use crate::vortex::Vortex;

/// The schemes `simpleFoam` asks for, checked against what the engine has.
pub(crate) struct Schemes {
    pub(crate) ddt: Ddt,
    pub(crate) convection: Convection,
    pub(crate) momentum_sn_grad: SnGrad,
    pub(crate) pressure_sn_grad: SnGrad,
    /// The share of the gradient the non-orthogonal corrections of the two stay under, with a
    /// `limited` Laplacian.
    pub(crate) momentum_limit: Option<f64>,
    pub(crate) pressure_limit: Option<f64>,
    /// How `1/A` goes to the faces of the pressure equation.
    pub(crate) pressure_mean: FaceMean,
    /// `grad(U)`, which the viscous stress and the corrected Laplacian read.
    pub(crate) velocity_grad: GradScheme,
    /// How the velocity is taken to the faces for its flux.
    pub(crate) flux: FaceScheme,
}

impl Schemes {
    /// The schemes of a steady solver whose pressure is the field `p`
    /// (`p_rgh` for the buoyant ones).
    pub(crate) fn read(case: &Case, p: &str) -> Result<Self> {
        Self::read_for(case, p, true)
    }

    /// The schemes of a steady or a transient solver.
    pub(crate) fn read_for(case: &Case, p: &str, steady: bool) -> Result<Self> {
        let ddt = Ddt::read(case, "ddt(U)")?;
        if (ddt == Ddt::Steady) != steady {
            return Err(SolverError::Setup(if steady {
                "a steady solver needs ddt(U) steadyState".into()
            } else {
                "a transient solver needs ddt(U) Euler or backward".into()
            }));
        }
        let convection = case.convection_with_grad("div(phi,U)")?;
        // OpenFOAM 13 names it without the outer parentheses.
        let stress = case
            .scheme("divSchemes", "div((nuEff*dev2(T(grad(U)))))")
            .or_else(|_| case.scheme("divSchemes", "div(nuEff*dev2(T(grad(U))))"))?;
        if stress != ["Gauss", "linear"] {
            return Err(SolverError::Setup(format!(
                "div scheme '{}' for the viscous stress is not supported yet; use Gauss linear",
                stress.join(" ")
            )));
        }
        case.require_gauss_linear_grad(p)?;
        let (momentum_sn_grad, momentum_limit) =
            case.limited_laplacian_sn_grad("laplacian(nuEff,U)")?;
        let (pressure_sn_grad, pressure_limit, pressure_mean) =
            case.pressure_laplacian(&format!("laplacian((1|A(U)),{p})"))?;
        Ok(Self {
            ddt,
            convection,
            momentum_sn_grad,
            pressure_sn_grad,
            momentum_limit,
            pressure_limit,
            pressure_mean,
            velocity_grad: case.velocity_grad()?,
            flux: case.flux_scheme()?,
        })
    }
}

/// `fvSolution/relaxationFactors`: `fields` and `equations`, or the older
/// flat form, where names starting with `p` are fields and every name an
/// equation.
pub(crate) struct Relaxation {
    fields: Dictionary,
    equations: Dictionary,
}

impl Relaxation {
    pub(crate) fn read(case: &Case) -> Self {
        let d = case
            .solution
            .dict("relaxationFactors")
            .cloned()
            .unwrap_or_default();
        if d.dict("fields").is_some() || d.dict("equations").is_some() {
            return Self {
                fields: d.dict("fields").cloned().unwrap_or_default(),
                equations: d.dict("equations").cloned().unwrap_or_default(),
            };
        }
        let mut fields = Dictionary::new();
        for (k, e) in d.entries() {
            if k.starts_with('p') {
                fields.insert(k, e.clone());
            }
        }
        Self {
            fields,
            equations: d,
        }
    }

    fn factor(d: &Dictionary, name: &str) -> Option<f64> {
        d.scalar(name)
            .or_else(|| {
                d.entries().rev().find_map(|(k, _)| {
                    (k.starts_with('"') || k.contains('|') || k.contains(".*"))
                        .then(|| pattern::matches(k.trim_matches('"'), name))
                        .filter(|&m| m)
                        .and_then(|_| d.scalar(k))
                })
            })
            .or_else(|| d.scalar("default"))
            .filter(|f| f.is_finite())
    }

    pub(crate) fn field(&self, name: &str) -> Option<f64> {
        Self::factor(&self.fields, name)
    }

    pub(crate) fn equation(&self, name: &str) -> Option<f64> {
        Self::factor(&self.equations, name)
    }
}

/// `SIMPLE/residualControl`: the tolerance under which a field's first
/// initial residual of an iteration counts as converged.
pub(crate) fn residual_control(case: &Case) -> Vec<(String, f64)> {
    let Some(d) = case
        .solution
        .dict("SIMPLE")
        .and_then(|s| s.dict("residualControl"))
    else {
        return Vec::new();
    };
    d.entries()
        .filter_map(|(k, _)| d.scalar(k).map(|t| (k.trim_matches('"').to_owned(), t)))
        .collect()
}

/// Refuses a turbulence or transport model the engine does not have: it
/// has laminar flow, k-ε and k-ω SST, of a Newtonian fluid. `takes` as in
/// [`check_options`].
pub(crate) fn check_models(case: &Case, takes: Takes) -> Result<()> {
    Model::read(case)?;
    check_options(case, takes)?;
    let transport = read_dict(&case.constant_file("transportProperties"))?;
    if let Some(model) = transport.word("viscosityModel")
        && model != "constant"
    {
        return Err(SolverError::Setup(format!(
            "viscosityModel '{model}' is not supported yet; use constant"
        )));
    }
    match transport.word("transportModel") {
        None | Some("Newtonian") => Ok(()),
        Some(other) => Err(SolverError::Setup(format!(
            "transportModel '{other}' is not supported yet; use Newtonian"
        ))),
    }
}

/// What a solver takes of what [`check_options`] would refuse.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Takes {
    pub(crate) mean_flow: bool,
    pub(crate) frames: bool,
}

/// Refuses active `MRFProperties` and `fvOptions` a solver does not take. `mean_flow` says that it
/// takes the force that keeps a periodic flow going ([`crate::mean_flow`]), and `frames` that it
/// takes zones that turn ([`crate::frames`]).
pub(crate) fn check_options(case: &Case, Takes { mean_flow, frames }: Takes) -> Result<()> {
    let refused = |what: &str| {
        Err(SolverError::Setup(format!(
            "{what} is not supported yet; remove it or set its entries inactive"
        )))
    };
    let path = case.dir.join("constant").join("MRFProperties");
    if !frames
        && (path.is_file() || path.with_extension("gz").is_file())
        && has_active_entry(&read_dict(&path)?)
    {
        return refused("constant/MRFProperties");
    }
    let taken = |d: &Dictionary| mean_flow && is_mean_flow(d);
    match active_options(case)?.iter().find(|(_, _, d)| !taken(d)) {
        Some((file, ..)) => refused(file),
        None => Ok(()),
    }
}

/// Whether `d` holds a sub-dictionary that is not `active false`, which is
/// how `MRFProperties` switches its entries on and off.
fn has_active_entry(d: &Dictionary) -> bool {
    d.entries().any(|(_, e)| match e {
        Entry::Dict(sub) => switch(sub, "active") != Some(false),
        Entry::Directive(_) => true,
        Entry::Values(_) => false,
    })
}

/// The viscosity of the momentum equation: in the cells, on the boundary
/// faces, and on every face.
pub(crate) struct Viscosity<'a> {
    pub(crate) cells: &'a [f64],
    pub(crate) boundary: &'a [Option<f64>],
    pub(crate) faces: &'a [f64],
}

/// The momentum equation of a steady solver without its pressure term:
/// convection, `ν_eff` diffusion and the viscous stress's transpose part
/// (OpenFOAM's `fvm::div(phi, U) + divDevReff(U)`), under-relaxed by
/// `alpha_u`.
pub(crate) fn momentum_equation(
    (mesh, fv): (&PolyMesh, &FvGeometry),
    (u_bc, u, phi): (&VectorBoundary, &[Vec3], &[f64]),
    nu: &Viscosity,
    schemes: &Schemes,
    alpha_u: Option<f64>,
) -> Result<VectorMatrix> {
    let mut u_eqn =
        VectorMatrix::convection(mesh, fv, u_bc, phi, u, schemes.convection.interpolation)?;
    if schemes.convection.bounded {
        ops::bounded_correction(&mut u_eqn.ldu, mesh, fv, phi);
    }
    let mut u_lap = VectorMatrix::laplacian(
        mesh,
        fv,
        u_bc,
        nu.faces,
        u,
        schemes.momentum_sn_grad.without_correction(),
    )?;
    // `Gauss linear corrected`: the non-orthogonal part is explicit, from
    // the velocity gradient of this iteration.
    let velocity = explicit::Velocity { bc: u_bc, cells: u };
    if schemes.momentum_sn_grad == SnGrad::Corrected {
        explicit::subtract_vector_laplacian_correction(
            &mut u_lap.source,
            (mesh, fv),
            (schemes.velocity_grad, schemes.momentum_limit),
            &velocity,
            nu.faces,
        );
    }
    u_eqn.sub(&u_lap);
    let stress = div_dev2_grad_t(
        schemes.velocity_grad,
        mesh,
        fv,
        u_bc,
        u,
        nu.cells,
        nu.boundary,
    );
    for ((s, &d), &v) in u_eqn.source.iter_mut().zip(&stress).zip(fv.volumes()) {
        *s = *s + d * v;
    }
    // `linearUpwind`: the matrix holds the upwind part; the gradient's
    // correction of each face value goes to the source, as `fvm::div`
    // adds it.
    if let Some(scheme) = schemes.convection.interpolation.grad_scheme() {
        explicit::subtract_linear_upwind_correction(
            &mut u_eqn.source,
            (mesh, fv),
            scheme,
            &velocity,
            phi,
        );
    }
    if let Some(alpha) = alpha_u {
        u_eqn.relax(mesh, u, alpha);
    }
    Ok(u_eqn)
}

/// SIMPLEC (`consistent yes`): the neighbours' share of a pressure correction, which `1 / A`
/// leaves out, taken to be the cell's own.
#[derive(Clone, Copy)]
pub(crate) struct Simplec {
    /// The `snGrad(p)` its flux takes.
    sn_grad: SnGrad,
    mean: FaceMean,
}

impl Simplec {
    /// Whether the algorithm's dictionary asks for it, and how.
    pub(crate) fn read(case: &Case, algorithm: &str) -> Result<Option<Self>> {
        case.solution
            .dict(algorithm)
            .and_then(|d| switch(d, "consistent"))
            .unwrap_or(false)
            .then(|| {
                Ok(Self {
                    sn_grad: case.face_sn_grad("snGrad(p)")?,
                    mean: case.simplec_mean()?,
                })
            })
            .transpose()
    }
}

/// What [`Simplec`] adds to the pressure's coefficient, in the cells and on the faces.
pub(crate) struct Share {
    sn_grad: SnGrad,
    pub(crate) cells: Vec<f64>,
    pub(crate) faces: Vec<f64>,
}

impl Share {
    pub(crate) fn new(
        (mesh, fv): (&PolyMesh, &FvGeometry),
        simplec: Simplec,
        cells: Vec<f64>,
    ) -> Self {
        let faces = simplec
            .mean
            .apply(mesh, fv, &cells, &extrapolated(mesh, &cells));
        Self {
            sn_grad: simplec.sn_grad,
            cells,
            faces,
        }
    }

    /// Gives back to `HbyA` and its flux what the larger coefficient will take of the pressure
    /// they already have, so that only its change feels it.
    pub(crate) fn add(
        &self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        (p_bc, p): (&Boundary, &[f64]),
        (phi_hbya, hbya): (&mut [f64], &mut [Vec3]),
    ) {
        let sn = sn_grad(mesh, fv, p_bc, p, self.sn_grad);
        for (((x, &m), &g), &a) in phi_hbya
            .iter_mut()
            .zip(&self.faces)
            .zip(&sn)
            .zip(&fv.mag_sf)
        {
            *x += m * g * a;
        }
        let grad_p = ops::grad(mesh, fv, p_bc, p);
        for ((x, &m), &g) in hbya.iter_mut().zip(&self.cells).zip(&grad_p) {
            *x = *x + g * m;
        }
    }
}

/// Runs the case and returns what each iteration did. `log` receives the
/// lines OpenFOAM would print.
pub fn run(case: &Case, mut log: impl FnMut(&str)) -> Result<Vec<Step>> {
    let (mesh, fv) = case.turning_mesh()?;
    let takes = Takes {
        mean_flow: true,
        frames: true,
    };
    check_models(case, takes)?;
    let nu = transport_property(case, "nu", KINEMATIC_DIFFUSIVITY)?;
    let mut schemes = Schemes::read(case, "p")?;
    let simple = Algorithm::read(case, "SIMPLE", mesh.n_cells())?;
    // SIMPLEC, and the `snGrad(p)` its flux takes; the correction of the pressure's Laplacian
    // goes by its own name too.
    let consistent = Simplec::read(case, "SIMPLE")?;
    if consistent.is_some() {
        (
            schemes.pressure_sn_grad,
            schemes.pressure_limit,
            schemes.pressure_mean,
        ) = case.pressure_laplacian("laplacian((1|((1|(1|A(U)))-H(1))),p)")?;
    }
    let relaxation = Relaxation::read(case);
    let residuals = residual_control(case);
    let mut openings = Openings::read(case)?;
    let (u_solver, u_controls) = LinearSolver::read(case, "U")?;
    let (p_solver, p_controls) = LinearSolver::read(case, "p")?;
    let run = RunControl::read(case)?;

    let start = case.dir.join(&run.start_name);
    let FlowFields {
        mut u_field,
        mut p_field,
        mut u_bc,
        mut p_bc,
        mut u,
        mut p,
        mut phi,
        need_reference,
    } = FlowFields::read_driven(&start, &mesh, &fv, "p", (PRESSURE_KINDS, VELOCITY_KINDS))?;
    let driven = Incompressible::read((&p_field, &u_field), &mesh, &fv)?;
    let frames = Frames::read(case, &mesh, &fv)?;
    if let Some(frames) = &frames {
        frames.start(&mesh, &start, &mut u_bc, &mut phi)?;
    }
    let mut turbulence =
        Turbulence::read(case, &mesh, &fv, &start, nu, (&u_bc, &u, &[]), |name| {
            relaxation.equation(name)
        })?;
    let mut heat = Heat::read(case, &mesh, &start, nu, |name| relaxation.equation(name))?;
    let mut mean_flow = MeanFlow::read(case, &start, &fv)?;
    let valid = solution_directions(&mesh, &fv);
    let names = ["Ux", "Uy", "Uz"];
    let alpha_u = relaxation.equation("U");
    let alpha_p = relaxation.field("p");

    let mut steps = Vec::new();
    let mut monitors = Monitors::read(case, (&mesh, &fv), &run.start_name, &mut log)?;
    let lifts = monitors.lift().is_some();
    let recorded = monitors.every_coefficient().count();
    let mut forces = Watched::read(case, recorded, frames.is_some())?;
    let mut vortex = Vortex::read(case, (&mesh, &fv), (&p_bc, &u_bc), lifts)?;
    for step in 1..=run.n_steps {
        crate::cancel::check()?;
        let name = run.name(step);
        log(&format!("Time = {name}\n\n"));
        let p_prev = p.clone();
        let p_bc_prev = driven.as_ref().map(|_| p_bc.clone());
        if let Some(d) = &driven {
            d.velocity(&mesh, &fv, &mut u_bc, &phi);
        }
        let mut solves: Vec<(String, Performance)> = Vec::new();

        let (nu_cells, nu_boundary, nu_faces) = match &turbulence {
            Some(t) => t.nu_eff(&mesh, &fv),
            None => (
                vec![nu; mesh.n_cells()],
                vec![Some(nu); mesh.addressing().edges()],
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
            alpha_u,
        )?;
        if let Some(force) = &mean_flow {
            force.push(&mut u_eqn, &fv);
        }
        if let Some(frames) = &frames {
            frames.push(&mut u_eqn, &fv, &u);
        }
        if simple.momentum_predictor {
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

        let r_au: Vec<f64> = u_eqn.a(&mesh, &fv).iter().map(|&a| 1.0 / a).collect();
        let h = u_eqn.h(&mesh, &fv, &u, valid);
        let mut hbya: Vec<Vec3> = h.iter().zip(&r_au).map(|(&h, &r)| h * r).collect();
        let hbya_b = constrained_boundary(&mesh, &u_bc, &u, &hbya);
        let mut phi_hbya = dot_interpolate_with(schemes.flux, &mesh, &fv, &hbya, &hbya_b);
        if let Some(frames) = &frames {
            frames.make_relative(&mut phi_hbya);
        }
        if need_reference {
            adjust_phi(&mesh, &u_bc, &mut phi_hbya)?;
        }
        // SIMPLEC: the neighbours' share of the correction, which SIMPLE leaves out, taken to be
        // the cell's own. Once settled the two give the same flow.
        let r_au = match consistent {
            None => r_au,
            Some(simplec) => {
                let r_atu: Vec<f64> = r_au
                    .iter()
                    .zip(&u_eqn.h1(&fv))
                    .map(|(&r, &h1)| 1.0 / (1.0 / r - h1))
                    .collect();
                // Without relaxation a cell away from the walls has nothing left of its own.
                if !r_atu.iter().all(|t| t.is_finite() && *t > 0.0) {
                    return Err(SolverError::Setup(
                        "SIMPLE consistent (SIMPLEC) needs a relaxation factor of U below 1".into(),
                    ));
                }
                let more = r_atu.iter().zip(&r_au).map(|(&t, &a)| t - a).collect();
                Share::new((&mesh, &fv), simplec, more).add(
                    (&mesh, &fv),
                    (&p_bc, &p),
                    (&mut phi_hbya, &mut hbya),
                );
                r_atu
            }
        };
        let r_au_f = schemes
            .pressure_mean
            .apply(&mesh, &fv, &r_au, &extrapolated(&mesh, &r_au));
        if let Some(d) = &driven {
            d.pressure(&mesh, &mut p_bc, &u_bc.face_values(&mesh, &u), &phi);
        }

        for non_orth in 0..=simple.n_non_orth {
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
                explicit::laplacian_correction(
                    (&mesh, &fv),
                    &p_bc,
                    &p,
                    &r_au_f,
                    schemes.pressure_limit,
                )
            });
            if let Some(flux) = &corrected {
                correction::subtract_divergence(&mut m.source, &mesh, flux);
            }
            let div = ops::surface_integrate(&mesh, &fv, &phi_hbya);
            for ((s, &d), &v) in m.source.iter_mut().zip(&div).zip(fv.volumes()) {
                *s += v * d;
            }
            if need_reference {
                ops::set_reference(&mut m, simple.ref_cell, simple.ref_value);
            }
            let perf = p_solver.solve(&m, &mut p, &p_controls)?;
            log(&solve_line("p", &perf));
            solves.push(("p".to_owned(), perf));
            if non_orth == simple.n_non_orth {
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

        if let Some(alpha) = alpha_p {
            for (pc, &prev) in p.iter_mut().zip(&p_prev) {
                *pc = prev + alpha * (*pc - prev);
            }
            if let (Some(d), Some(before)) = (&driven, &p_bc_prev) {
                d.relax(&mut p_bc, before, alpha);
            }
        }
        let grad_p = ops::grad(&mesh, &fv, &p_bc, &p);
        for (((uc, &hb), &r), &g) in u.iter_mut().zip(&hbya).zip(&r_au).zip(&grad_p) {
            *uc = hb - g * r;
        }
        runaway::check(&name, &u)?;
        if let Some(d) = &driven {
            d.velocity(&mesh, &fv, &mut u_bc, &phi);
        }
        if let Some(force) = mean_flow.as_mut() {
            force.correct(&fv, &mut u, &r_au, None, &mut log);
        }
        if let Some(t) = turbulence.as_mut() {
            solves.extend(t.correct(&mesh, &fv, &u, &u_bc, &phi, &mut log)?);
        }
        if let Some(h) = heat.as_mut() {
            solves.extend(h.solve(&mesh, &fv, &phi, turbulence.as_ref(), &mut log)?);
        }

        let counted = without_rounding(&solves, &u, &p);
        let converged = !residuals.is_empty()
            && mean_flow.as_ref().is_none_or(MeanFlow::settled)
            && converged(&residuals, &counted, &FIELDS);
        let worst = furthest(&residuals, &counted, &FIELDS);
        let still = match openings.as_mut() {
            Some(o) if !converged => {
                let crossing = Crossing {
                    phi: &phi,
                    u: &u_bc.face_values(&mesh, &u),
                    p: &p_bc.face_values(&mesh, &p, &fv.delta_coeffs),
                    t: heat.as_ref().map(Heat::on_boundary),
                };
                o.still(openings::values(&mesh, &fv, &crossing), worst)
            }
            _ => false,
        };
        let mut written = run.writes(step) || converged || still;
        let mut steady = false;
        if !monitors.is_empty() {
            let nu_boundary = match &turbulence {
                Some(t) => t.nu_eff(&mesh, &fv).1,
                None => laminar(&mesh, nu),
            };
            let flow = Snapshot {
                mesh: &mesh,
                fv: &fv,
                u: &u,
                p: &p,
                u_bc: &u_bc,
                p_bc: &p_bc,
                compressible: false,
                nu_boundary: &nu_boundary,
                t: heat.as_ref().map(Heat::everywhere),
                frames: frames.as_ref(),
                numbers: &periodic_numbers(mean_flow.as_ref(), heat.as_ref()),
            };
            monitors.record(&flow, run.time(step), run.delta_t)?;
            for (f, now) in forces.iter_mut().zip(monitors.every_coefficient()) {
                if let Some(now) = now {
                    f.take_new(now);
                }
            }
            steady = !converged
                && !forces.is_empty()
                && forces.iter().all(|f| worst.0 <= f.lost())
                && forces.iter().all(Watched::steady);
            written |= steady;
            if written {
                monitors.write(&flow, &case.dir, &name, (&u_field, &p_field))?;
            }
        }
        if written && vortex.is_some() {
            u_field.store_patch_values(&mesh, &["fixedValue"], &u_bc.face_values(&mesh, &u));
            let p_b = p_bc.face_values(&mesh, &p, &fv.delta_coeffs);
            p_field.store_patch_values(&mesh, &["fixedValue"], &p_b);
        }
        if let Some(d) = driven.as_ref().filter(|_| written) {
            let p_b = p_bc.face_values(&mesh, &p, &fv.delta_coeffs);
            let u_b = u_bc.face_values(&mesh, &u);
            d.store(&mesh, (&mut p_field, &p_b), (&mut u_field, &u_b));
        }
        if let Some(frames) = frames.as_ref().filter(|_| written) {
            frames.store(&mesh, &mut u_field, &u_bc.face_values(&mesh, &u));
        }
        if written {
            write_flow(&case.dir, &name, (&mut u_field, &u), (&mut p_field, &p))?;
            flux_field(&mesh, &phi).write(&case.dir, &name)?;
            if let Some(force) = &mean_flow {
                force.write(&case.dir, &name)?;
            }
            if let Some(t) = turbulence.as_mut() {
                t.write(&mesh, &case.dir, &name)?;
            }
            if let Some(h) = &heat {
                h.write((&mesh, &fv), turbulence.as_ref(), &case.dir, &name)?;
            }
        }
        steps.push(Step {
            time: name,
            solves,
            written,
        });
        if converged {
            log(&format!(
                "\nSIMPLE solution converged in {step} iterations\n\n"
            ));
            break;
        }
        if let Some(o) = openings.as_ref().filter(|_| still) {
            log(&o.said(step));
            break;
        }
        if let Some(f) = forces.first().filter(|_| steady) {
            log(&f.said(step));
            break;
        }
        if let (Some(v), Some(lift)) = (vortex.as_mut(), monitors.lift()) {
            v.update(lift, &mut p_bc, &mut u_bc);
        }
    }
    monitors.flush()?;
    log("End\n");
    Ok(steps)
}

/// The solves without those of a field that is only rounding: the velocity across a wedge when the
/// flow does not turn, or the pressure of a periodic flow between plane walls, whose losses the
/// force makes up for. Its equation has nothing to solve, and its residual, relative to itself,
/// never falls: with it no such run would ever be converged.
fn without_rounding(
    solves: &[(String, Performance)],
    u: &[Vec3],
    p: &[f64],
) -> Vec<(String, Performance)> {
    const ROUNDING: f64 = 1.0e-12;
    let largest = u.iter().fold(Vec3::default(), |m, v| {
        Vec3::new(m.x.max(v.x.abs()), m.y.max(v.y.abs()), m.z.max(v.z.abs()))
    });
    let speed = largest.x.max(largest.y).max(largest.z);
    let limit = ROUNDING * speed;
    let (low, high) = p
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), &p| (l.min(p), h.max(p)));
    let still = |name: &str| match name {
        _ if limit == 0.0 => false,
        "Ux" => largest.x <= limit,
        "Uy" => largest.y <= limit,
        "Uz" => largest.z <= limit,
        "p" => high - low <= limit * speed,
        _ => false,
    };
    let kept = solves.iter().filter(|(name, _)| !still(name));
    kept.cloned().collect()
}

/// What `simpleFoam` may be asked to converge.
const FIELDS: [&str; 8] = ["U", "p", "epsilon", "omega", "k", "nuTilda", "T", "Tsolid"];

/// How each of `fields` that `residualControl` names began this iteration, a vector by its largest
/// component, with its tolerance.
fn first_residuals<'a>(
    control: &'a [(String, f64)],
    solves: &'a [(String, Performance)],
    fields: &'a [&str],
) -> impl Iterator<Item = (f64, f64)> + 'a {
    let of = |name: &str| {
        solves
            .iter()
            .find(|(f, _)| f == name)
            .map(|(_, p)| p.initial_residual)
    };
    fields.iter().filter_map(move |&field| {
        let (_, tolerance) = control.iter().find(|(k, _)| pattern::matches(k, field))?;
        let first = if field == "U" {
            ["Ux", "Uy", "Uz"]
                .iter()
                .filter_map(|c| of(c))
                .reduce(f64::max)
        } else {
            of(field)
        };
        Some((first?, *tolerance))
    })
}

/// Whether every one of `fields` that `residualControl` names began this
/// iteration below its tolerance.
pub(crate) fn converged(
    control: &[(String, f64)],
    solves: &[(String, Performance)],
    fields: &[&str],
) -> bool {
    let mut all = first_residuals(control, solves, fields).peekable();
    all.peek().is_some() && all.all(|(r, tolerance)| r < tolerance)
}

/// The largest first residual of the `fields` that `residualControl` names, and the largest over
/// its tolerance. Infinite when it names none.
fn furthest(
    control: &[(String, f64)],
    solves: &[(String, Performance)],
    fields: &[&str],
) -> (f64, f64) {
    first_residuals(control, solves, fields)
        .map(|(r, tolerance)| (r, r / tolerance))
        .reduce(|(a, b), (r, over)| (a.max(r), b.max(over)))
        .unwrap_or((f64::INFINITY, f64::INFINITY))
}
