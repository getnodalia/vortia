//! Transient incompressible laminar flow with the PISO algorithm:
//! `∂U/∂t + ∇·(φ U) − ∇·(ν∇U) = −∇p`, `∇·U = 0`.
//!
//! The engine's counterpart of OpenFOAM's `icoFoam` (OpenFOAM,
//! GPL-3.0-or-later), with its pieces in the same order: the momentum
//! predictor, then `nCorrectors` pressure corrections, each forming `HbyA`,
//! its flux with the `ddtCorr` coupling term, the pressure equation and the
//! corrected flux and velocity. It reads `U`, `p` (and `phi` when present)
//! from the start time and `nu` from `constant/transportProperties`, and
//! writes `U`, `p` and `phi`.

use vortia_core::Vec3;
use vortia_fields::{Data, Location, PatchField, ScalarField, TURNING_WALL, VectorField};
use vortia_foamfile::{Dictionary, Value};
use vortia_fv::ops::{self, Convection, SnGrad};
use vortia_fv::vector::{FaceScheme, dot_interpolate, dot_interpolate_with, solution_directions};
use vortia_fv::{
    Boundary, FvGeometry, LduMatrix, Performance, ScalarBc, TimeCoeffs, VectorBc, VectorBoundary,
    VectorMatrix,
};
use vortia_mesh::{PatchKind, PolyMesh};

use crate::case::{
    Case, KINEMATIC_DIFFUSIVITY, KINEMATIC_PRESSURE, VELOCITY, VOLUME_FLUX, check_dimensions,
};
use crate::control::{Clock, LinearSolver, RunControl, solve_line};
use crate::error::{Result, SolverError};
use crate::frames::Frames;
use crate::laplacian::{Ddt, transport_property};
use crate::marching::{
    Marched, old_name, read_last_step, read_older_flux, read_older_vec, write_last_step,
    write_old_vec,
};
use crate::monitors::{Monitors, Snapshot};
use crate::runaway;
use crate::scalar_transport::face_values;

/// What one time step did.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub time: String,
    /// Each solve in order, with the field it solved (`Ux`, `p`, …).
    pub solves: Vec<(String, Performance)>,
    pub written: bool,
}

/// The `PISO` (or `SIMPLE`) dictionary of `fvSolution`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Algorithm {
    pub(crate) n_correctors: usize,
    pub(crate) n_non_orth: usize,
    pub(crate) momentum_predictor: bool,
    pub(crate) ref_cell: usize,
    pub(crate) ref_value: f64,
    pub(crate) coupling: Coupling,
}

impl Algorithm {
    pub(crate) fn read(case: &Case, name: &str, n_cells: usize) -> Result<Self> {
        let d = case.solution.dict(name).cloned().unwrap_or_default();
        let count = |k: &str, def: usize| {
            d.label(k)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(def)
                .min(100)
        };
        if d.get("pRefPoint").is_some() {
            return Err(SolverError::Setup(format!(
                "{name} pRefPoint is not supported yet; use pRefCell"
            )));
        }
        let ref_cell = match d.label("pRefCell") {
            None => 0,
            Some(v) => usize::try_from(v).unwrap_or(usize::MAX),
        };
        if ref_cell >= n_cells {
            return Err(SolverError::Setup(format!(
                "pRefCell {} is not a cell of a {n_cells}-cell mesh",
                d.label("pRefCell").unwrap_or_default()
            )));
        }
        Ok(Self {
            n_correctors: count("nCorrectors", 1).max(1),
            n_non_orth: count("nNonOrthogonalCorrectors", 0),
            momentum_predictor: switch(&d, "momentumPredictor").unwrap_or(true),
            ref_cell,
            ref_value: d.scalar("pRefValue").unwrap_or(0.0),
            coupling: Coupling::read(&d, name)?,
        })
    }
}

/// How much of the gap between a step's flux and the flux of its velocity
/// the next step keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Coupling {
    /// OpenFOAM's: less the larger the gap is beside the flux. The answer
    /// then depends on the time step, and stops improving with it.
    Limited,
    /// All of it: `ddtCoupling full`, Vortia's own entry. The answer tends to
    /// one that the time step does not change.
    Full,
}

impl Coupling {
    fn read(d: &Dictionary, name: &str) -> Result<Self> {
        match d.value("ddtCoupling") {
            None if d.get("ddtCoupling").is_none() => Ok(Self::Limited),
            Some(Value::Word(w)) if w == "limited" => Ok(Self::Limited),
            Some(Value::Word(w)) if w == "full" => Ok(Self::Full),
            _ => Err(SolverError::Setup(format!(
                "{name} ddtCoupling must be 'limited' or 'full'"
            ))),
        }
    }
}

/// An OpenFOAM switch: `yes`/`no`, `on`/`off`, `true`/`false`, `1`/`0`.
pub(crate) fn switch(d: &Dictionary, key: &str) -> Option<bool> {
    match d.value(key)? {
        Value::Word(w) => match w.as_str() {
            "yes" | "on" | "true" | "y" | "t" => Some(true),
            "no" | "off" | "false" | "n" | "f" | "none" => Some(false),
            _ => None,
        },
        Value::Label(v) => Some(*v != 0),
        _ => None,
    }
}

/// The switch `key` of `d`, `default` when it is absent, and an error
/// naming `what` when it is there but is not a switch.
pub(crate) fn switch_or(d: &Dictionary, key: &str, default: bool, what: &str) -> Result<bool> {
    if d.get(key).is_none() {
        return Ok(default);
    }
    switch(d, key).ok_or_else(|| SolverError::Setup(format!("{what}: '{key}' is not a switch")))
}

/// The schemes `icoFoam` asks for, checked against what the engine has.
struct Schemes {
    ddt: Ddt,
    convection: Convection,
    momentum_sn_grad: SnGrad,
    pressure_sn_grad: SnGrad,
}

impl Schemes {
    fn read(case: &Case) -> Result<Self> {
        let ddt = Ddt::read(case, "ddt(U)")?;
        if ddt == Ddt::Steady {
            return Err(SolverError::Setup(
                "icoFoam is transient: ddt(U) must be Euler or backward".into(),
            ));
        }
        case.require_linear_interpolation()?;
        let convection = case.convection("div(phi,U)")?;
        case.require_gauss_linear_grad("p")?;
        Ok(Self {
            ddt,
            convection,
            momentum_sn_grad: case.uncorrected_sn_grad("laplacian(nu,U)")?,
            pressure_sn_grad: case.uncorrected_sn_grad("laplacian((1|A(U)),p)")?,
        })
    }
}

/// The velocity and kinematic pressure a pressure-velocity solver starts
/// from, with their conditions and the face flux.
pub(crate) struct FlowFields {
    pub u_field: VectorField,
    pub p_field: ScalarField,
    pub u_bc: VectorBoundary,
    pub p_bc: Boundary,
    pub u: Vec<Vec3>,
    pub p: Vec<f64>,
    /// `phi` from the start directory, or interpolated from `U`.
    pub phi: Vec<f64>,
    /// No fixed-value pressure anywhere, so the level must be pinned.
    pub need_reference: bool,
}

impl FlowFields {
    pub(crate) fn read(start: &std::path::Path, mesh: &PolyMesh, fv: &FvGeometry) -> Result<Self> {
        Self::read_pressure(start, mesh, fv, "p", &[])
    }

    /// As [`read`](Self::read) for a pressure of another name, whose
    /// conditions may include those `driven` names, set by the solver.
    pub(crate) fn read_pressure(
        start: &std::path::Path,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        p_name: &str,
        driven: &[&str],
    ) -> Result<Self> {
        Self::read_driven(start, mesh, fv, p_name, (driven, &[]))
    }

    /// As [`read_pressure`](Self::read_pressure), with the conditions of the velocity the solver
    /// sets after those of the pressure.
    pub(crate) fn read_driven(
        start: &std::path::Path,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        p_name: &str,
        (driven, u_driven): (&[&str], &[&str]),
    ) -> Result<Self> {
        let mut u_field = VectorField::read(start.join("U"))?;
        let p_field = ScalarField::read(start.join(p_name))?;
        check_dimensions("U", &u_field.dimensions, VELOCITY)?;
        check_dimensions(p_name, &p_field.dimensions, KINEMATIC_PRESSURE)?;
        let u_bc = VectorBoundary::from_field_with(&u_field, mesh, u_driven)?;
        hold_turning_walls(&mut u_field, mesh, &u_bc);
        let p_bc = Boundary::from_field_with(&p_field, mesh, driven)?;
        let u = u_field
            .internal
            .expand(mesh.n_cells())
            .ok_or_else(|| SolverError::Setup("U does not fit the mesh".into()))?;
        let p = p_field
            .internal
            .expand(mesh.n_cells())
            .ok_or_else(|| SolverError::Setup(format!("{p_name} does not fit the mesh")))?;
        let phi = if start.join("phi").is_file() || start.join("phi.gz").is_file() {
            face_values(mesh, &ScalarField::read(start.join("phi"))?)?
        } else {
            dot_interpolate(mesh, fv, &u, &u_bc.face_values(mesh, &u))
        };
        let need_reference = !p_bc
            .conditions
            .iter()
            .any(|c| matches!(c, ScalarBc::FixedValue(_)));
        Ok(Self {
            u_field,
            p_field,
            u_bc,
            p_bc,
            u,
            p,
            phi,
            need_reference,
        })
    }
}

/// Writes `U` and `p` into the time directory `name`.
pub(crate) fn write_flow(
    dir: &std::path::Path,
    name: &str,
    (u_field, u): (&mut VectorField, &[Vec3]),
    (p_field, p): (&mut ScalarField, &[f64]),
) -> Result<()> {
    u_field.internal = Data::NonUniform(u.to_vec());
    u_field.drop_zero_gradient_values();
    u_field.write(dir, name)?;
    p_field.internal = Data::NonUniform(p.to_vec());
    p_field.drop_zero_gradient_values();
    p_field.write(dir, name)?;
    Ok(())
}

/// Puts in the field the velocity of the walls that turn by themselves, for who reads it later.
pub(crate) fn hold_turning_walls(field: &mut VectorField, mesh: &PolyMesh, bc: &VectorBoundary) {
    if !bc.turning.is_empty() {
        let values = bc.face_values(mesh, &[]);
        field.store_patch_values(mesh, &[TURNING_WALL], &values);
    }
}

/// One viscosity on every boundary face.
pub(crate) fn laminar(mesh: &PolyMesh, nu: f64) -> Vec<Option<f64>> {
    vec![Some(nu); mesh.addressing().edges()]
}

/// Runs the case and returns what each time step did. `log` receives the
/// lines OpenFOAM would print.
pub fn run(case: &Case, mut log: impl FnMut(&str)) -> Result<Vec<Step>> {
    let (mesh, fv) = case.periodic_mesh()?;
    let nu = transport_property(case, "nu", KINEMATIC_DIFFUSIVITY)?;
    let nu_faces = vec![nu; mesh.n_faces()];
    let schemes = Schemes::read(case)?;
    let piso = Algorithm::read(case, "PISO", mesh.n_cells())?;
    let (u_solver, u_controls) = LinearSolver::read(case, "U")?;
    let (p_solver, p_controls) = LinearSolver::read(case, "p")?;
    let (p_final_solver, p_final_controls) = LinearSolver::read(case, "pFinal")?;
    let run = RunControl::read_adjustable(case)?;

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
    let valid = solution_directions(&mesh, &fv);
    let names = ["Ux", "Uy", "Uz"];

    let mut monitors = Monitors::read(case, (&mesh, &fv), &run.start_name, &mut log)?;
    let nu_boundary = laminar(&mesh, nu);
    let mut past = Past::read(schemes.ddt, &start, &mesh)?;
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
            log(&format!("Courant Number max: {}\n", rate * previous));
            log(&format!("deltaT = {delta_t}\n"));
        }
        log(&format!("Time = {name}\n\n"));
        past.begin(&u, &phi, delta_t)?;
        let mut solves = Vec::new();

        let mut u_eqn = past.ddt(&mesh, &fv);
        let mut convection = VectorMatrix::convection(
            &mesh,
            &fv,
            &u_bc,
            &phi,
            &u,
            schemes.convection.interpolation,
        )?;
        if schemes.convection.bounded {
            ops::bounded_correction(&mut convection.ldu, &mesh, &fv, &phi);
        }
        u_eqn.add(&convection);
        u_eqn.sub(&VectorMatrix::laplacian(
            &mesh,
            &fv,
            &u_bc,
            &nu_faces,
            &u,
            schemes.momentum_sn_grad,
        )?);

        if piso.momentum_predictor {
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

        let ddt_corr = past.ddt_corr(
            ((&mesh, &fv), (&u_bc, None), FaceScheme::Linear),
            piso.coupling,
        );
        for corr in 1..=piso.n_correctors {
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

            for non_orth in 0..=piso.n_non_orth {
                let mut m = LduMatrix::new(&mesh);
                ops::laplacian(&mut m, &mesh, &fv, &p_bc, &r_au_f, schemes.pressure_sn_grad)?;
                let div = ops::surface_integrate(&mesh, &fv, &phi_hbya);
                for ((s, &d), &v) in m.source.iter_mut().zip(&div).zip(fv.volumes()) {
                    *s += v * d;
                }
                if need_reference {
                    ops::set_reference(&mut m, piso.ref_cell, piso.ref_value);
                }
                let last = non_orth == piso.n_non_orth;
                let perf = if corr == piso.n_correctors && last {
                    p_final_solver.solve(&m, &mut p, &p_final_controls)?
                } else {
                    p_solver.solve(&m, &mut p, &p_controls)?
                };
                log(&solve_line("p", &perf));
                solves.push(("p".to_owned(), perf));
                if last {
                    let flux = ops::laplacian_flux(
                        &mesh,
                        &fv,
                        &p_bc,
                        &r_au_f,
                        schemes.pressure_sn_grad,
                        &p,
                    );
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
        runaway::check(&name, &u)?;

        let written = tick.writes;
        if !monitors.is_empty() {
            let flow = Snapshot {
                mesh: &mesh,
                fv: &fv,
                u: &u,
                p: &p,
                u_bc: &u_bc,
                p_bc: &p_bc,
                compressible: false,
                nu_boundary: &nu_boundary,
                t: None,
                frames: None,
                numbers: &[],
            };
            monitors.record(&flow, tick.time, delta_t)?;
            if written {
                monitors.write(&flow, &case.dir, &name, (&u_field, &p_field))?;
            }
        }
        if written {
            write_flow(&case.dir, &name, (&mut u_field, &u), (&mut p_field, &p))?;
            flux_field(&mesh, &phi).write(&case.dir, &name)?;
            past.write(&case.dir, &name, &mesh, &u_field, (tick.time, steps.len()))?;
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

/// Half the largest ratio of a cell's summed absolute flux to its volume: the
/// Courant number is this times the time step (OpenFOAM's `CourantNo.H`).
pub(crate) fn courant_rate(mesh: &PolyMesh, volumes: &[f64], phi: &[f64]) -> f64 {
    let mut sum = vec![0.0; mesh.n_cells()];
    let internal = mesh.n_internal_faces();
    for (f, &flux) in phi.iter().enumerate() {
        if let Some(c) = mesh.owner().get(f).and_then(|&c| sum.get_mut(c)) {
            *c += flux.abs();
        }
        let neighbour = mesh.neighbour().get(f).filter(|_| f < internal);
        if let Some(c) = neighbour.and_then(|&c| sum.get_mut(c)) {
            *c += flux.abs();
        }
    }
    0.5 * sum
        .iter()
        .zip(volumes)
        .filter(|&(_, &v)| v > 0.0)
        .map(|(&s, &v)| s / v)
        .fold(0.0, f64::max)
}

/// A cell field's own values on every boundary face (`None` on empty faces):
/// OpenFOAM's `extrapolatedCalculated`.
pub(crate) fn extrapolated(mesh: &PolyMesh, cells: &[f64]) -> Vec<Option<f64>> {
    let mut out = Vec::with_capacity(mesh.n_faces().saturating_sub(mesh.n_internal_faces()));
    for patch in mesh.patches() {
        for f in patch.faces() {
            out.push(if patch.kind == PatchKind::Empty {
                None
            } else {
                mesh.owner().get(f).and_then(|&c| cells.get(c)).copied()
            });
        }
    }
    out
}

/// `HbyA` on the boundary: the velocity where the velocity is fixed
/// (OpenFOAM's `constrainHbyA`), else the cell's own value.
pub(crate) fn constrained_boundary(
    mesh: &PolyMesh,
    bc: &VectorBoundary,
    u: &[Vec3],
    hbya: &[Vec3],
) -> Vec<Option<Vec3>> {
    let fixed = bc.face_values(mesh, u);
    let mut out = Vec::with_capacity(fixed.len());
    let mut k = 0;
    for (i, patch) in mesh.patches().iter().enumerate() {
        for (j, f) in patch.faces().enumerate() {
            let own = mesh.owner().get(f).and_then(|&c| hbya.get(c)).copied();
            let v = fixed.get(k).copied().flatten();
            out.push(match (patch.kind == PatchKind::Empty, bc.fixes_value(i)) {
                (true, _) => None,
                (false, true) => v,
                // `rAU*H` is built with the conditions the patch type
                // forces on a field: a wedge turns the cell's value onto
                // its side.
                (false, false) => match (bc.conditions.get(i), own) {
                    (Some(VectorBc::Wedge { face_t, .. }), Some(o)) => {
                        Some(vortia_fv::fvgeom::transform(face_t, o))
                    }
                    (Some(VectorBc::Slip { normals }), Some(o)) => {
                        let n = normals.get(j).copied().unwrap_or_default();
                        Some(o - n * n.dot(o))
                    }
                    // A slip or symmetry plane keeps the components its mask fixes at their
                    // reference (zero normal to the plane) and the cell's value in the others:
                    // no mass crosses it.
                    (Some(VectorBc::Mixed { mask, ref_value }), Some(o)) => {
                        match (mask.get(j), ref_value.get(j)) {
                            (Some(m), Some(r)) => Some(Vec3::new(
                                m.x * r.x + (1.0 - m.x) * o.x,
                                m.y * r.y + (1.0 - m.y) * o.y,
                                m.z * r.z + (1.0 - m.z) * o.z,
                            )),
                            _ => own,
                        }
                    }
                    _ => own,
                },
            });
            k += 1;
        }
    }
    out
}

/// The velocity and flux of the steps before, which the time derivative of
/// the momentum equation and its coupling to the flux are made of.
pub(crate) struct Past {
    pub(crate) u: Marched<Vec3>,
    pub(crate) phi: Marched<f64>,
    /// The step before the one under way, and the one under way.
    before: Option<f64>,
    delta_t: Option<f64>,
    /// How far the flux was from that of the velocity one and two steps back, in a mesh that
    /// moves, where it can no longer be worked out from the two.
    gaps: Option<(Vec<f64>, Option<Vec<f64>>)>,
}

/// The mesh of a step, the velocity on its boundary, its parts that turn, and how a flux is taken
/// from the velocity.
type Where<'a> = (
    (&'a PolyMesh, &'a FvGeometry),
    (&'a VectorBoundary, Option<&'a Frames>),
    FaceScheme,
);

/// How far the flux is from that of the velocity.
fn gap(phi: &[f64], u: &[Vec3], ((mesh, fv), (bc, frames), flux): Where) -> Vec<f64> {
    let mut interpolated = dot_interpolate_with(flux, mesh, fv, u, &bc.face_values(mesh, u));
    // The flux of a zone that turns is the one relative to it.
    if let Some(frames) = frames {
        frames.make_relative(&mut interpolated);
    }
    phi.iter().zip(&interpolated).map(|(p, i)| p - i).collect()
}

impl Past {
    /// The past of a run that marches with `ddt` from the time in `start`.
    pub(crate) fn read(ddt: Ddt, start: &std::path::Path, mesh: &PolyMesh) -> Result<Self> {
        let continued = ddt == Ddt::Backward;
        let u = continued.then(|| read_older_vec(start, "U", mesh.n_cells()));
        let phi = continued.then(|| read_older_flux(start, mesh));
        let (u, phi) = (u.transpose()?.flatten(), phi.transpose()?.flatten());
        // One without the other is not a past the step can be made from.
        let (u, phi) = match (u, phi) {
            (Some(u), Some(phi)) => (Some(u), Some(phi)),
            _ => (None, None),
        };
        Ok(Self {
            u: Marched::new(ddt, u),
            phi: Marched::new(ddt, phi),
            before: None,
            delta_t: read_last_step(start),
            gaps: None,
        })
    }

    /// Starts a step of `dt` from `u` and `phi`.
    pub(crate) fn begin(&mut self, u: &[Vec3], phi: &[f64], dt: f64) -> Result<()> {
        self.before = self.delta_t.replace(dt);
        self.u.begin(u, dt, self.before)?;
        self.phi.begin(phi, dt, self.before)
    }

    /// Where a run that goes on was a step before its start, if it needs to know: how long that
    /// step was.
    pub(crate) fn goes_on_from(&self) -> Option<f64> {
        self.delta_t.filter(|_| self.phi.before_start().is_some())
    }

    /// Takes the gap a step before the start, in the mesh as it was then: `carry` takes a flux on
    /// the faces of the mesh of the start to that one's.
    pub(crate) fn start_from(&mut self, carry: impl Fn(&[f64]) -> Vec<f64>, then: Where) {
        if let (Some(phi), Some(u)) = (self.phi.before_start(), self.u.before_start()) {
            let gap = gap(&carry(phi), u, then);
            self.gaps = Some((then.0.0.to_file_faces(&gap), None));
        }
    }

    /// Follows a mesh that moves from where the step [begins](Self::begin) to where it ends:
    /// `carry` takes a flux on the faces of the mesh of the files to those of the new one, and
    /// `now` is the old one.
    pub(crate) fn moved(&mut self, now: Where, next: &PolyMesh) {
        let mesh = now.0.0;
        let old = mesh.to_file_faces(&gap(self.phi.old(), self.u.old(), now));
        self.phi
            .change_all(|phi| next.from_moved_faces(&mesh.to_file_faces(phi)));
        let older = self.gaps.take().map(|(old, _)| old);
        self.gaps = Some((old, older));
    }

    /// The length of the step before the one under way.
    pub(crate) fn before(&self) -> Option<f64> {
        self.before
    }

    /// What `∂U/∂t` takes of the velocity being worked out, in 1/s.
    pub(crate) fn rate(&self) -> f64 {
        self.u.coeffs().new
    }

    /// `∂U/∂t`.
    pub(crate) fn ddt(&self, mesh: &PolyMesh, fv: &FvGeometry) -> VectorMatrix {
        VectorMatrix::ddt(mesh, fv, self.u.coeffs().new, &self.u.known())
    }

    /// OpenFOAM's `ddtCorr(U, phi)`: how far the flux of the steps before is
    /// from the flux of their velocity, per unit time, zero on patches that
    /// fix the velocity and scaled down where the two disagree strongly
    /// unless the coupling is full.
    pub(crate) fn ddt_corr(&self, now: Where, coupling: Coupling) -> Vec<f64> {
        let ((mesh, _), (bc, _), _) = now;
        let (old, older) = match &self.gaps {
            Some((old, older)) => {
                // The faces of the seam met others then.
                let here = |gap: &Vec<f64>| {
                    let mut gap = mesh.from_file_faces(gap.clone());
                    for (f, _) in mesh.joined_faces() {
                        if let Some(gap) = gap.get_mut(f) {
                            *gap = 0.0;
                        }
                    }
                    gap
                };
                let older = older.as_ref().filter(|_| self.phi.older().is_some());
                (here(old), older.map(here))
            }
            None => (
                gap(self.phi.old(), self.u.old(), now),
                (self.phi.older().zip(self.u.older())).map(|(phi, u)| gap(phi, u, now)),
            ),
        };
        ddt_corr(
            mesh,
            bc,
            self.phi.old(),
            &old,
            older.as_deref(),
            (self.u.coeffs(), coupling),
        )
    }

    /// Writes what a continued run needs beside the time `name`: nothing for
    /// a first-order scheme. `at` is the time and the steps taken before it.
    pub(crate) fn write(
        &self,
        case: &std::path::Path,
        name: &str,
        mesh: &PolyMesh,
        u_field: &VectorField,
        (time, steps): (f64, usize),
    ) -> Result<()> {
        let (Some(u), Some(phi), Some(dt)) = (self.u.to_keep(), self.phi.to_keep(), self.delta_t)
        else {
            return Ok(());
        };
        write_old_vec(case, name, u_field, u)?;
        let mut flux = flux_field(mesh, phi);
        flux.name = old_name("phi");
        flux.write(case, name)?;
        write_last_step(case, name, (time, steps as u64 + 1), dt)
    }
}

/// [`Past::ddt_corr`] from the gaps between flux and velocity one and two
/// steps back.
fn ddt_corr(
    mesh: &PolyMesh,
    bc: &VectorBoundary,
    phi_old: &[f64],
    old: &[f64],
    older: Option<&[f64]>,
    (coeffs, coupling): (TimeCoeffs, Coupling),
) -> Vec<f64> {
    const SMALL: f64 = 1e-15;
    let mut out: Vec<f64> = phi_old
        .iter()
        .zip(old)
        .enumerate()
        .map(|(f, (&phi, &corr))| {
            let coeff = match coupling {
                Coupling::Limited => 1.0 - (corr.abs() / (phi.abs() + SMALL)).min(1.0),
                Coupling::Full => 1.0,
            };
            match older.and_then(|o| o.get(f)) {
                Some(&before) => coeff * coeffs.known(corr, Some(before)),
                None => coeff * coeffs.old * corr,
            }
        })
        .collect();
    for (i, patch) in mesh.patches().iter().enumerate() {
        if bc.fixes_value(i) || patch.kind == PatchKind::Empty {
            for f in patch.faces() {
                if let Some(v) = out.get_mut(f) {
                    *v = 0.0;
                }
            }
        }
    }
    out
}

/// Scales the outflow through patches that do not fix the velocity so as
/// much leaves as enters (OpenFOAM's `adjustPhi`), when the pressure has no
/// fixed level to let the imbalance out.
pub(crate) fn adjust_phi(mesh: &PolyMesh, bc: &VectorBoundary, phi: &mut [f64]) -> Result<()> {
    const SMALL: f64 = 1e-15;
    const VSMALL: f64 = 1e-300;
    let (mut mass_in, mut fixed_out, mut adjustable_out) = (0.0, 0.0, 0.0);
    for (i, patch) in mesh.patches().iter().enumerate() {
        if patch.kind == PatchKind::Empty {
            continue;
        }
        for f in patch.faces() {
            let v = phi.get(f).copied().unwrap_or(0.0);
            if v < 0.0 {
                mass_in -= v;
            } else if bc.fixes_value(i) {
                fixed_out += v;
            } else {
                adjustable_out += v;
            }
        }
    }
    let total: f64 = VSMALL
        + phi
            .iter()
            .take(mesh.n_internal_faces())
            .map(|v| v.abs())
            .sum::<f64>();
    let mut mass_corr = 1.0;
    let mag_adjustable: f64 = f64::abs(adjustable_out);
    if mag_adjustable > VSMALL && mag_adjustable / total > SMALL {
        mass_corr = (mass_in - fixed_out) / adjustable_out;
    } else if (fixed_out - mass_in).abs() / total > 1e-8 {
        return Err(SolverError::Setup(format!(
            "continuity error cannot be removed by adjusting the outflow: inflow {mass_in}, \
             fixed outflow {fixed_out}, adjustable outflow {adjustable_out}; check the \
             velocity boundary conditions"
        )));
    }
    for (i, patch) in mesh.patches().iter().enumerate() {
        if bc.fixes_value(i) || patch.kind == PatchKind::Empty {
            continue;
        }
        for f in patch.faces() {
            if let Some(v) = phi.get_mut(f)
                && *v > 0.0
            {
                *v *= mass_corr;
            }
        }
    }
    Ok(())
}

/// `phi` as the `surfaceScalarField` OpenFOAM writes.
pub(crate) fn flux_field(mesh: &PolyMesh, phi: &[f64]) -> ScalarField {
    let phi = &mesh.to_file_faces(phi);
    let mesh = mesh.file_mesh();
    let n_internal = mesh.n_internal_faces();
    let boundary = mesh
        .patches()
        .iter()
        .map(|patch| {
            let empty = patch.kind == PatchKind::Empty;
            let kind = match patch.kind {
                PatchKind::Empty | PatchKind::Cyclic | PatchKind::Sliding => patch.kind.name(),
                _ => "calculated",
            };
            PatchField {
                key: patch.name.clone(),
                kind: kind.to_owned(),
                value: (!empty).then(|| {
                    Data::NonUniform(
                        patch
                            .faces()
                            .map(|f| phi.get(f).copied().unwrap_or(0.0))
                            .collect(),
                    )
                }),
                settings: Dictionary::new(),
            }
        })
        .collect();
    let dims = VOLUME_FLUX
        .into_iter()
        .map(|d| Value::Label(i64::from(d)))
        .collect();
    ScalarField {
        name: "phi".into(),
        location: Location::Faces,
        dimensions: Value::Dimensions(dims),
        internal: Data::NonUniform(phi.iter().take(n_internal).copied().collect()),
        boundary,
        boundary_directives: Dictionary::new(),
        extra: Dictionary::new(),
    }
}

#[cfg(test)]
mod tests {
    use vortia_foamfile::{Dictionary, Tokenizer};

    use super::switch_or;

    #[test]
    fn a_switch_is_a_word_or_a_number() {
        let src = "a 1; b 0; c f; d on; e maybe;";
        let d = Dictionary::parse(&mut Tokenizer::new(src.as_bytes()), false, 0).unwrap();
        let read = |k: &str| switch_or(&d, k, false, "test");
        assert!(read("a").unwrap());
        assert!(!read("b").unwrap());
        assert!(!read("c").unwrap());
        assert!(read("d").unwrap());
        assert!(read("e").is_err());
        assert!(switch_or(&d, "absent", true, "test").unwrap());
    }
}
