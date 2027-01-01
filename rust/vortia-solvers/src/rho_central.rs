//! Transient compressible flow of a perfect gas with the central-upwind
//! scheme of Kurganov and Tadmor, explicit in time.
//!
//! The engine's counterpart of OpenFOAM's `rhoCentralFoam` (OpenFOAM v1912,
//! GPL-3.0-or-later), laminar, with a fixed time step or, under
//! `ddtSchemes localEuler`, a time step of its own for each cell: the densities of
//! mass, momentum and energy are advanced from the fluxes of the two
//! directed face values the limited `reconstruct(...)` schemes give, and
//! the velocity, the energy, the temperature and the pressure follow from
//! them, in the order the original takes them. A viscous gas adds the
//! implicit diffusion of the velocity and the energy and the work of the
//! viscous stress, as the original does. It reads `T`, `U` and `p`
//! (and `rho` when present) and writes them back with `rho`.

use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::{Data, Location, ScalarField, VectorField};
use vortia_foamfile::Dictionary;
use vortia_fv::limited::{self, GradScheme};
use vortia_fv::ops::{self, SnGrad};
use vortia_fv::par::{self, leave};
use vortia_fv::reconstruct::{Reconstruction, interpolate};
use vortia_fv::smooth::smooth;
use vortia_fv::stress::{self, Tensor, dev2_stress_of, dot_interpolate_tensor};
use vortia_fv::vector::solution_directions;
use vortia_fv::{
    Boundary, Controls, FvGeometry, ScalarBc, ScalarMatrix, VectorBc, VectorBoundary, VectorMatrix,
    correction,
};
use vortia_mesh::{PatchKind, PolyMesh};

use crate::case::{Case, VELOCITY, check_dimensions};
use crate::coded::Programmed;
use crate::control::{LinearSolver, RunControl, solve_line};
use crate::convergence::{Fields, Limits, Monitor, Origin};
use crate::driven::{
    CENTRAL_PRESSURE_KINDS, CENTRAL_VELOCITY_KINDS, PressureVelocity, TotalPressure,
};
use crate::error::{Result, SolverError};
use crate::far_field::FreeStream;
use crate::gas_turbulence::{GasSst, Turbulence};
use crate::ico::{Step, hold_turning_walls, switch};
use crate::lusgs;
use crate::monitors::{Monitors, Snapshot};
use crate::rans::{Model, face_diffusivity};
use crate::rho_simple::{WithBoundary, calculated_field, mul, mul_b, read_calculated};
use crate::spalart::{self, SpalartAllmaras};
use crate::thermo::{DENSITY, Flow, Gas, PRESSURE, Thermo};

/// `max(a, b)` as OpenFOAM writes it, which keeps `b` when `a` is not
/// greater, NaN included.
fn max(a: f64, b: f64) -> f64 {
    if a > b { a } else { b }
}

/// `min(a, b)`, the same way.
fn min(a: f64, b: f64) -> f64 {
    if a < b { a } else { b }
}

/// `magSqr(v)`.
fn mag_sqr(v: Vec3) -> f64 {
    v.x * v.x + v.y * v.y + v.z * v.z
}

/// Which flux the case asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FluxScheme {
    Kurganov,
    Tadmor,
    /// Vortia's own option, not one of `rhoCentralFoam`'s: see [`hllc`].
    Hllc,
}

/// The schemes `rhoCentralFoam` reads.
struct Schemes {
    flux: FluxScheme,
    rho: Reconstruction,
    u: Reconstruction,
    t: Reconstruction,
    /// The gradients the limiters read, per reconstructed field: `rho`,
    /// `rPsi`, `c`, `e` and the momentum (`rhoU` itself for a `V` scheme,
    /// else its squared magnitude).
    grads: [GradScheme; 5],
}

impl Schemes {
    fn read(case: &Case, vortia: bool) -> Result<Self> {
        let flux = match case.schemes.word("fluxScheme") {
            None | Some("Kurganov") => FluxScheme::Kurganov,
            Some("Tadmor") => FluxScheme::Tadmor,
            Some("HLLC") if vortia => FluxScheme::Hllc,
            Some("HLLC") => {
                return Err(SolverError::Setup(
                    "fluxScheme 'HLLC' needs the application vortiaCentralFoam".into(),
                ));
            }
            Some(other) => {
                return Err(SolverError::Setup(format!(
                    "fluxScheme '{other}' is not Tadmor, Kurganov or HLLC"
                )));
            }
        };
        let read = |key: &str, vector: bool| -> Result<Reconstruction> {
            let words = case.scheme("interpolationSchemes", key)?;
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            Ok(Reconstruction::from_scheme(&words, vector)?)
        };
        let u = read("reconstruct(U)", true)?;
        let momentum = match u {
            Reconstruction::Limited { vector: true, .. } => "grad(rhoU)",
            _ => "grad(magSqr(rhoU))",
        };
        let grad = |key: &str| case.grad_scheme(key);
        Ok(Self {
            flux,
            rho: read("reconstruct(rho)", false)?,
            u,
            t: read("reconstruct(T)", false)?,
            grads: [
                grad("grad(rho)")?,
                grad("grad(rPsi)")?,
                grad("grad(c)")?,
                grad("grad(e)")?,
                grad(momentum)?,
            ],
        })
    }
}

/// The controls of a local time step.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LocalTime {
    max_co: f64,
    max_delta_t: f64,
    smoothing: f64,
}

impl LocalTime {
    /// `maxCo`, `maxDeltaT` and `rDeltaTSmoothingCoeff` from `over` where it
    /// has them, else from `controlDict`.
    fn read(case: &Case, over: Option<&vortia_foamfile::Dictionary>) -> Result<Self> {
        let get = |key: &str| {
            over.and_then(|d| d.scalar(key))
                .or(case.control.scalar(key))
        };
        let max_co = get("maxCo")
            .ok_or_else(|| SolverError::Setup("controlDict has no number 'maxCo'".into()))?;
        if !(max_co > 0.0 && max_co.is_finite()) {
            return Err(SolverError::Setup("maxCo must be positive".into()));
        }
        let max_delta_t = get("maxDeltaT").unwrap_or(1.0e15);
        if max_delta_t.is_nan() || max_delta_t <= 0.0 {
            return Err(SolverError::Setup("maxDeltaT must be positive".into()));
        }
        Ok(Self {
            max_co,
            max_delta_t,
            smoothing: get("rDeltaTSmoothingCoeff").unwrap_or(0.02),
        })
    }
}

/// How the equations advance in time.
#[derive(Debug, Clone, PartialEq)]
enum Stepping {
    /// One `deltaT` everywhere.
    Euler,
    /// `localEuler`: each cell has the time step its Courant number allows,
    /// from `setRDeltaT.H`.
    Local {
        base: LocalTime,
        /// What a `timeActivatedFileUpdate` of the included `localTimeStep`
        /// makes of the controls from each time on.
        schedule: Vec<(f64, LocalTime)>,
    },
}

impl Stepping {
    fn read(case: &Case) -> Result<Self> {
        let mut found = None;
        for key in ["ddt(rho)", "ddt(rhoU)", "ddt(rhoE)"] {
            let word = case.scheme("ddtSchemes", key)?.first().cloned();
            let this = match word.as_deref() {
                Some("Euler") => false,
                Some("localEuler") => true,
                other => {
                    return Err(SolverError::Setup(format!(
                        "ddt scheme '{}' is not supported: use Euler or localEuler",
                        other.unwrap_or("")
                    )));
                }
            };
            if found.is_some_and(|f| f != this) {
                return Err(SolverError::Setup(
                    "ddt(rho), ddt(rhoU) and ddt(rhoE) must all be Euler or all localEuler".into(),
                ));
            }
            found = Some(this);
        }
        if found != Some(true) {
            return Ok(Self::Euler);
        }
        let base = LocalTime::read(case, None)?;
        let mut schedule = Vec::new();
        for file in &case.included {
            for (time, dict) in case.file_schedule(file)? {
                schedule.push((time, LocalTime::read(case, Some(&dict))?));
            }
        }
        schedule.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self::Local { base, schedule })
    }

    /// The controls in force when the step that starts at `time` is taken:
    /// those of the last scheduled file whose time has been reached by the
    /// end of the step before (the file is swapped then, and the next
    /// iteration reads it).
    fn at(&self, time: f64) -> Option<LocalTime> {
        match self {
            Self::Euler => None,
            Self::Local { base, schedule } => Some(
                schedule
                    .iter()
                    .rev()
                    .find(|(t, _)| *t <= time)
                    .map_or(*base, |(_, v)| *v),
            ),
        }
    }
}

/// `setRDeltaT.H`: the reciprocal time step of each cell from the sums of
/// its faces' largest fluxes, before the bound on diffusion and the
/// smoothing.
fn local_r_delta_t(volumes: &[f64], sum_amax: &[f64], time: LocalTime) -> Vec<f64> {
    let floor = 1.0 / time.max_delta_t;
    par::of2(sum_amax, volumes, |&s, &v| {
        max(floor, s / ((2.0 * time.max_co) * v))
    })
}

/// What a viscous gas adds: the schemes and the solvers of the velocity and
/// the energy equations.
struct Viscous {
    velocity_grad: GradScheme,
    energy_grad: GradScheme,
    /// The Laplacians' gradients, each with the coefficient of a `limited`
    /// scheme.
    momentum_sn_grad: (SnGrad, Option<f64>),
    energy_sn_grad: (SnGrad, Option<f64>),
    /// `snGrad(U)`, of the work of the viscous stress.
    face_sn_grad: (SnGrad, Option<f64>),
    u_solver: (LinearSolver, Controls),
    e_solver: (LinearSolver, Controls),
}

impl Viscous {
    fn read(case: &Case) -> Result<Self> {
        let stress = case.scheme("divSchemes", "div(tauMC)")?;
        if stress != ["Gauss", "linear"] {
            return Err(SolverError::Setup(format!(
                "div scheme '{}' for div(tauMC) is not supported yet; use Gauss linear",
                stress.join(" ")
            )));
        }
        let mu = case.scheme("interpolationSchemes", "interpolate(muEff)")?;
        if mu != ["linear"] {
            return Err(SolverError::Setup(format!(
                "interpolation scheme '{}' for muEff is not supported yet; use linear",
                mu.join(" ")
            )));
        }
        Ok(Self {
            velocity_grad: case.grad_scheme("grad(U)")?,
            energy_grad: case.grad_scheme("grad(e)")?,
            momentum_sn_grad: case.limited_laplacian_sn_grad("laplacian(muEff,U)")?,
            energy_sn_grad: case.limited_laplacian_sn_grad("laplacian(alphaEff,e)")?,
            face_sn_grad: case.limited_face_sn_grad("snGrad(U)")?,
            u_solver: LinearSolver::read(case, "U")?,
            e_solver: LinearSolver::read(case, "e")?,
        })
    }
}

/// The diagonal and the source of `fvm::ddt(ρ, ψ) − fvc::ddt(ρ, ψ)` for
/// Euler or local Euler: `fvm::ddt`'s, then `V` times `fvc::ddt` added to the
/// source, in OpenFOAM's order. `old_*` are the step's start.
fn ddt_correction<T>(
    rho: &[f64],
    old_rho: &[f64],
    old_x: &[T],
    x: &[T],
    volumes: &[f64],
    r_delta_t: &[f64],
) -> (Vec<f64>, Vec<T>)
where
    T: std::ops::Mul<f64, Output = T>
        + std::ops::Sub<Output = T>
        + std::ops::Add<Output = T>
        + Copy
        + Default
        + Send
        + Sync,
{
    let at = |v: &[f64], c: usize| v.get(c).copied().unwrap_or(0.0);
    let diag = par::of3(rho, volumes, r_delta_t, |&r, &v, &rd| rd * r * v);
    let source = par::map(diag.len().min(x.len()).min(old_x.len()), |c| {
        let (r, r0, v, rd) = (at(rho, c), at(old_rho, c), at(volumes, c), at(r_delta_t, c));
        let (x0, x) = (
            old_x.get(c).copied().unwrap_or_default(),
            x.get(c).copied().unwrap_or_default(),
        );
        // fvm::ddt's source, then the cell's `fvc::ddt` taken off it.
        let fvm = x0 * (rd * r0) * v;
        fvm + (x * r - x0 * r0) * rd * v
    });
    (diag, source)
}

/// What the viscous terms read of the start of the step.
struct Start {
    rho: Vec<f64>,
    u: Vec<Vec3>,
    he: Vec<f64>,
    /// `Sf & tauMC` on every face.
    tau_dot: Vec<Vec3>,
    /// `∇·tauMC` in every cell.
    div_tau: Vec<Vec3>,
    /// `muEff` on every face.
    mu_f: Vec<f64>,
    /// `grad(U)` in the cells, when the boundary it was taken with is the one the step keeps.
    grad: Option<Vec<Tensor>>,
}

/// The pressure, its conditions and its value on the boundary faces.
struct Pressure {
    file: ScalarField,
    bc: Boundary,
    /// The `totalPressure` patches, whose values follow the flow.
    total: TotalPressure,
}

impl Pressure {
    fn read(start: &std::path::Path, mesh: &PolyMesh) -> Result<(Self, Vec<f64>)> {
        let file = ScalarField::read(start.join("p"))?;
        check_dimensions("p", &file.dimensions, PRESSURE)?;
        let bc = Boundary::from_field_with(&file, mesh, CENTRAL_PRESSURE_KINDS)?;
        let total = TotalPressure::read(&file, mesh)?;
        if let Some(c) = bc.conditions.iter().find(|c| {
            !matches!(
                c,
                ScalarBc::FixedValue(_)
                    | ScalarBc::ZeroGradient
                    | ScalarBc::Reflect
                    | ScalarBc::Mixed { .. }
                    | ScalarBc::Empty
            )
        }) {
            return Err(SolverError::Setup(format!(
                "p: condition {c:?} is not supported yet; use fixedValue or zeroGradient"
            )));
        }
        let cells = file
            .internal
            .expand(mesh.n_cells())
            .ok_or_else(|| SolverError::Setup("p does not fit the mesh".into()))?;
        Ok((Self { file, bc, total }, cells))
    }
}

/// Integral conservation check for inviscid physical-time Euler runs.
/// State integrals use SI units. Boundary transfers are positive outwards.
/// Pressure forces are part of the momentum flux even at a stationary end.
#[derive(Default)]
struct Inventory {
    mass: f64,
    momentum: Vec3,
    energy: f64,
}

impl Inventory {
    fn add(&mut self, scale: f64, mass: f64, momentum: Vec3, energy: f64) {
        self.mass += scale * mass;
        self.momentum = self.momentum + momentum * scale;
        self.energy += scale * energy;
    }

    fn from_cells(volumes: &[f64], rho: &[f64], rho_u: &[Vec3], rho_e: &[f64]) -> Self {
        let mut total = Self::default();
        for (((&v, &r), &u), &e) in volumes.iter().zip(rho).zip(rho_u).zip(rho_e) {
            total.add(v, r, u, e);
        }
        total
    }

    fn report(&self, end: &Self, outward: &Self, mut log: impl FnMut(&str)) -> Result<()> {
        for (quantity, start, finish, flux) in [
            ("mass_kg", self.mass, end.mass, outward.mass),
            (
                "momentum_x_kg_m_s",
                self.momentum.x,
                end.momentum.x,
                outward.momentum.x,
            ),
            (
                "momentum_y_kg_m_s",
                self.momentum.y,
                end.momentum.y,
                outward.momentum.y,
            ),
            (
                "momentum_z_kg_m_s",
                self.momentum.z,
                end.momentum.z,
                outward.momentum.z,
            ),
            ("energy_J", self.energy, end.energy, outward.energy),
        ] {
            let defect = finish - start + flux;
            if !defect.is_finite() {
                return Err(SolverError::Setup(format!(
                    "non-finite conservation balance for {quantity}"
                )));
            }
            log(&format!(
                "Conservation {quantity} initial={start:.15e} final={finish:.15e} outward={flux:.15e} defect={defect:.15e}\n"
            ));
        }
        Ok(())
    }
}

/// The fluxes of one face, from its two directed states.
#[derive(Clone, Copy, Default)]
struct FaceFlux {
    /// Mass.
    phi: f64,
    /// Momentum, with the pressure.
    phi_up: Vec3,
    /// Energy, with the pressure work.
    phi_ep: f64,
    /// The larger of the two estimated fluxes, for the Courant number.
    amax_sf: f64,
    /// `a_pos U_pos + a_neg U_neg`, the velocity the stress works with.
    u_face: Vec3,
}

/// The slope limiters of a step's reconstructions, which from an iteration on may only close
/// (`freezeLimiters`).
///
/// A limiter answers to the last digits of the field it limits, so a run that is as good as steady
/// goes on trading the same small imbalance between cells. One that may close but not open again
/// can only move so far, and the balance closes behind it. Keeping the values of one iteration
/// does the same in a smooth flow, but a shock that still moves a little then meets limiters meant
/// for somewhere else, and the run blows up.
struct HeldLimiters {
    /// The last iteration whose limiters are free; `None` never holds them.
    from: Option<i64>,
    kept: Vec<Vec<f64>>,
    /// The reconstruction the step is at.
    next: usize,
    holding: bool,
}

/// Where a time directory keeps the held limiters, beside its fields.
const HELD_DIR: &str = "uniform";
const HELD_FILE: &str = "heldLimiters";
/// Two directions of `rho`, `rPsi`, `c`, `e` and the momentum.
const RECONSTRUCTIONS: usize = 10;

/// The first line of the file: what the limiters after it, little-endian `f32`, belong to. Those of
/// another scheme or mesh would hold the run at values that mean nothing to it.
fn held_head(s: &Schemes, faces: usize) -> String {
    format!(
        "vortia held limiters 1: {faces} faces, rho {:?}, U {:?}, T {:?}\n",
        s.rho, s.u, s.t
    )
}

impl HeldLimiters {
    fn read(control: &Dictionary) -> Result<Self> {
        let from = match control.get("freezeLimiters") {
            None => None,
            Some(_) => match control.label("freezeLimiters") {
                Some(n) if n >= 1 => Some(n),
                _ => {
                    return Err(SolverError::Setup(
                        "freezeLimiters must be a whole number of iterations, 1 or more".into(),
                    ));
                }
            },
        };
        Ok(Self {
            from,
            kept: Vec::new(),
            next: 0,
            holding: false,
        })
    }

    /// Goes on from the limiters kept in the start directory, when `iteration` is past the hold's
    /// start and they are of this mesh and these reconstructions. True when it does.
    fn resume(&mut self, start: &Path, iteration: i64, schemes: &Schemes, faces: usize) -> bool {
        if self.from.is_none_or(|n| iteration <= n) {
            return false;
        }
        let Ok(bytes) = std::fs::read(start.join(HELD_DIR).join(HELD_FILE)) else {
            return false;
        };
        let head = held_head(schemes, faces);
        let Some(values) = bytes.strip_prefix(head.as_bytes()) else {
            return false;
        };
        let size = faces * size_of::<f32>();
        if faces == 0 || values.len() != size * RECONSTRUCTIONS {
            return false;
        }
        self.kept = values
            .chunks_exact(size)
            .map(|field| {
                let (weights, _) = field.as_chunks();
                weights
                    .iter()
                    .map(|&b| f64::from(f32::from_le_bytes(b)))
                    .collect()
            })
            .collect();
        self.holding = true;
        true
    }

    /// Keeps the limiters with the state written in the time directory `time`, while they are held.
    fn write(&self, time: &Path, schemes: &Schemes, faces: usize) -> Result<()> {
        if !self.holding {
            return Ok(());
        }
        let mut bytes = held_head(schemes, faces).into_bytes();
        for &w in self.kept.iter().flatten() {
            #[allow(clippy::cast_possible_truncation)]
            bytes.extend((w as f32).to_le_bytes());
        }
        let dir = time.join(HELD_DIR);
        let file = dir.join(HELD_FILE);
        // A link would take the write elsewhere.
        let linked = |p: &Path| {
            p.symlink_metadata()
                .is_ok_and(|m| m.file_type().is_symlink())
        };
        if linked(&dir) || linked(&file) {
            return Err(SolverError::Setup(format!(
                "{} is a link; the slope limiters are not written through it",
                file.display()
            )));
        }
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&file, bytes))
            .map_err(|e| SolverError::Setup(format!("cannot write {}: {e}", file.display())))
    }

    /// Starts iteration `iteration` of the case; true when the hold begins with it. A run that goes
    /// on from past `from` without the limiters it had begins it at once, from those of its first step.
    fn start(&mut self, iteration: i64) -> bool {
        self.next = 0;
        let was = self.holding;
        self.holding = self.from.is_some_and(|n| iteration > n);
        self.holding && !was
    }

    /// The weights of the step's next reconstruction, towards the owner's value where `direction`
    /// is positive and the neighbour's where it is negative. While holding, each is the one that
    /// limits most of those since the hold began.
    fn hold(&mut self, direction: f64, mut weights: Vec<f64>) -> Vec<f64> {
        let at = self.next;
        self.next += 1;
        if self.from.is_none() {
            return weights;
        }
        match self.kept.get_mut(at) {
            Some(kept) => {
                if self.holding {
                    for (w, &k) in weights.iter_mut().zip(kept.iter()) {
                        // Upwind is a weight of 1 on the owner's side and of 0 on the other.
                        *w = if direction >= 0.0 { w.max(k) } else { w.min(k) };
                    }
                }
                kept.clone_from(&weights);
            }
            None => self.kept.push(weights.clone()),
        }
        weights
    }
}

/// One side of a face: the reconstructed fields.
#[derive(Clone, Copy)]
struct Side {
    rho: f64,
    rho_u: Vec3,
    r_psi: f64,
    c: f64,
    e: f64,
}

/// `rhoCentralFoam`'s flux of one face from its `pos` and `neg` sides, as
/// `rhoCentralFoam.C` assembles it.
fn face_flux(flux: FluxScheme, sf: Vec3, mag_sf: f64, pos: Side, neg: Side) -> FaceFlux {
    let u_pos = pos.rho_u / pos.rho;
    let u_neg = neg.rho_u / neg.rho;
    let p_pos = pos.rho * pos.r_psi;
    let p_neg = neg.rho * neg.r_psi;
    let phiv_pos = u_pos.dot(sf);
    let phiv_neg = u_neg.dot(sf);
    let c_sf_pos = pos.c * mag_sf;
    let c_sf_neg = neg.c * mag_sf;
    let ap = max(max(phiv_pos + c_sf_pos, phiv_neg + c_sf_neg), 0.0);
    let am = min(min(phiv_pos - c_sf_pos, phiv_neg - c_sf_neg), 0.0);
    let mut a_pos = ap / (ap - am);
    let amax_sf = max(am.abs(), ap.abs());
    let mut a_sf = am * a_pos;
    if flux == FluxScheme::Tadmor {
        a_sf = -0.5 * amax_sf;
        a_pos = 0.5;
    }
    let a_neg = 1.0 - a_pos;
    let phiv_pos = phiv_pos * a_pos;
    let phiv_neg = phiv_neg * a_neg;
    let aphiv_pos = phiv_pos - a_sf;
    let aphiv_neg = phiv_neg + a_sf;
    let central = FaceFlux {
        phi: aphiv_pos * pos.rho + aphiv_neg * neg.rho,
        phi_up: (pos.rho_u * aphiv_pos + neg.rho_u * aphiv_neg)
            + sf * (a_pos * p_pos + a_neg * p_neg),
        phi_ep: aphiv_pos * (pos.rho * (pos.e + 0.5 * mag_sqr(u_pos)) + p_pos)
            + aphiv_neg * (neg.rho * (neg.e + 0.5 * mag_sqr(u_neg)) + p_neg)
            + a_sf * p_pos
            - a_sf * p_neg,
        amax_sf: max(aphiv_pos.abs(), aphiv_neg.abs()),
        u_face: u_pos * a_pos + u_neg * a_neg,
    };
    match flux {
        FluxScheme::Hllc => hllc(central, sf, mag_sf, pos, neg),
        FluxScheme::Kurganov | FluxScheme::Tadmor => central,
    }
}

/// The HLLC flux (Toro, Spruce and Speares, 1994; Toro, *Riemann Solvers and Numerical Methods
/// for Fluid Dynamics*, chapter 10) with the mass, momentum and energy of `central` replaced.
///
/// The central fluxes know the two sound waves only and spread a slip line, such as the edge of a
/// jet, at their speed. This one adds the wave between them, so a slip line at rest passes
/// nothing. The Courant number and the velocity of the viscous work stay the central ones.
fn hllc(central: FaceFlux, sf: Vec3, mag_sf: f64, pos: Side, neg: Side) -> FaceFlux {
    let normal = sf / mag_sf;
    let speed = |s: Side| (s.rho_u / s.rho).dot(normal);
    let (un_pos, un_neg) = (speed(pos), speed(neg));
    let slowest = min(un_pos - pos.c, un_neg - neg.c);
    let fastest = max(un_pos + pos.c, un_neg + neg.c);
    // The mass each outer wave sweeps, and the speed of the wave between them.
    let swept_pos = pos.rho * (slowest - un_pos);
    let swept_neg = neg.rho * (fastest - un_neg);
    let (p_pos, p_neg) = (pos.rho * pos.r_psi, neg.rho * neg.r_psi);
    let middle =
        (p_neg - p_pos + un_pos * swept_pos - un_neg * swept_neg) / (swept_pos - swept_neg);
    // The state on the face's side of the middle wave.
    let (side, un, p, wave, swept, behind) = if middle >= 0.0 {
        (pos, un_pos, p_pos, slowest, swept_pos, slowest < 0.0)
    } else {
        (neg, un_neg, p_neg, fastest, swept_neg, fastest > 0.0)
    };
    let u = side.rho_u / side.rho;
    let energy = side.e + 0.5 * mag_sqr(u);
    let mut mass = side.rho * un;
    let mut momentum = side.rho_u * un + normal * p;
    let mut heat = (side.rho * energy + p) * un;
    if behind {
        let rho = swept / (wave - middle);
        let e = energy + (middle - un) * (middle + p / swept);
        mass += (rho - side.rho) * wave;
        momentum = momentum + ((u + normal * (middle - un)) * rho - side.rho_u) * wave;
        heat += (rho * e - side.rho * energy) * wave;
    }
    FaceFlux {
        phi: mass * mag_sf,
        phi_up: momentum * mag_sf,
        phi_ep: heat * mag_sf,
        ..central
    }
}

/// `solve(fvm::ddt(x) + fvc::div(flux))` with Euler's `ddt` and the
/// diagonal solver: `(x⁰ / Δt V − V ∇·φ) / (V / Δt)`, in OpenFOAM's order.
fn advance(old: &[f64], div: &[f64], volumes: &[f64], r_delta_t: &[f64]) -> Vec<f64> {
    let at = |v: &[f64], c: usize| v.get(c).copied().unwrap_or(0.0);
    par::map(old.len(), |c| {
        let (x, d, v, r) = (at(old, c), at(div, c), at(volumes, c), at(r_delta_t, c));
        let source = r * x * v - v * d;
        source / (r * v)
    })
}

/// [`advance`] with `V ∇·σ` taken from the right side as well:
/// `solve(ddt(x) + div(flux) − div(σ))`.
fn advance_with(
    old: &[f64],
    div: &[f64],
    extra: &[f64],
    volumes: &[f64],
    r_delta_t: &[f64],
) -> Vec<f64> {
    let at = |v: &[f64], c: usize| v.get(c).copied().unwrap_or(0.0);
    par::map(old.len(), |c| {
        let (x, d, v, r) = (at(old, c), at(div, c), at(volumes, c), at(r_delta_t, c));
        let source = (r * x * v - v * d) + v * at(extra, c);
        source / (r * v)
    })
}

/// [`advance`] for each component that is solved for (not the direction of
/// an empty patch), which keeps its old value otherwise.
fn advance_vector(
    mesh: &PolyMesh,
    fv: &vortia_fv::FvGeometry,
    valid: [bool; 3],
    old: &[Vec3],
    flux: &[Vec3],
    r_delta_t: &[f64],
) -> Vec<Vec3> {
    let solve = |ok: bool, pick: fn(&Vec3) -> f64| -> Option<Vec<f64>> {
        ok.then(|| {
            let old: Vec<f64> = old.iter().map(pick).collect();
            let flux: Vec<f64> = flux.iter().map(pick).collect();
            advance(
                &old,
                &ops::surface_integrate(mesh, fv, &flux),
                fv.volumes(),
                r_delta_t,
            )
        })
    };
    let x = solve(valid[0], |v| v.x);
    let y = solve(valid[1], |v| v.y);
    let z = solve(valid[2], |v| v.z);
    let at = |s: &Option<Vec<f64>>, i: usize, old: f64| {
        s.as_ref().and_then(|v| v.get(i)).copied().unwrap_or(old)
    };
    old.iter()
        .enumerate()
        .map(|(i, v)| Vec3::new(at(&x, i, v.x), at(&y, i, v.y), at(&z, i, v.z)))
        .collect()
}

/// Runs the case as `rhoCentralFoam` and returns what each step did. `log`
/// receives the lines OpenFOAM would print.
pub fn run(case: &Case, log: impl FnMut(&str)) -> Result<Vec<Step>> {
    run_as(case, log, false)
}

/// Runs the case as the app's `vortiaCentralFoam`: `rhoCentralFoam` with a
/// bound on the time step of the diffusion, a damped fall of the local time
/// step, the velocity of the swirl held at zero and the candidate updates
/// that leave the gas without a positive density or temperature rejected.
pub fn run_vortia(case: &Case, log: impl FnMut(&str)) -> Result<Vec<Step>> {
    run_as(case, log, true)
}

/// Candidate updates one step may reject, as `vortiaCentralFoam` allows.
const MAX_REJECTIONS: usize = 30;
/// How many of them shorten the step only where the update failed, when steps are local.
const LOCAL_REJECTIONS: usize = 15;

/// The temperature the energy is not allowed to reach down to.
const MINIMUM_TEMPERATURE: f64 = 1.0e-6;

fn run_as(case: &Case, mut log: impl FnMut(&str), vortia: bool) -> Result<Vec<Step>> {
    let (mesh, fv) = case.mesh()?;
    let gas = Gas::read_with(case, true)?;
    if gas.energy != crate::thermo::Energy::Internal {
        return Err(SolverError::Setup(
            "rhoCentralFoam solves the sensible internal energy: use energy sensibleInternalEnergy"
                .into(),
        ));
    }
    let model = Model::read(case)?;
    if !vortia && matches!(model, Model::KOmegaSst(_)) {
        return Err(SolverError::Setup(
            "rhoCentralFoam runs laminar flow or SpalartAllmaras; use vortiaCentralFoam for kOmegaSST"
                .into(),
        ));
    }
    let viscous = if !gas.inviscid() {
        Some(Viscous::read(case)?)
    } else {
        None
    };
    match &model {
        Model::Laminar => {}
        Model::SpalartAllmaras(_) | Model::KOmegaSst(_) if viscous.is_none() => {
            return Err(SolverError::Setup(
                "a turbulence model needs a viscous gas: set transport mu".into(),
            ));
        }
        Model::SpalartAllmaras(_) | Model::KOmegaSst(_) => {}
        Model::KEpsilon(variant, _) => {
            return Err(SolverError::Setup(format!(
                "{} is not supported in this solver; use SpalartAllmaras or kOmegaSST",
                variant.name()
            )));
        }
    }
    let stepping = Stepping::read(case)?;
    if stepping == Stepping::Euler && switch(&case.control, "adjustTimeStep") == Some(true) {
        return Err(SolverError::Setup(
            "rhoCentralFoam with adjustTimeStep is not supported yet; use a fixed deltaT".into(),
        ));
    }
    let max_diffusion_co = if vortia {
        if stepping == Stepping::Euler {
            return Err(SolverError::Setup(
                "vortiaCentralFoam requires localEuler".into(),
            ));
        }
        if switch(&case.control, "implicit").is_none() && case.control.get("implicit").is_some() {
            return Err(SolverError::Setup("implicit must be yes or no".into()));
        }
        let co = case.control.scalar("maxDiffusionCo").unwrap_or(0.1);
        if !(co > 0.0 && co.is_finite()) {
            return Err(SolverError::Setup(
                "maxDiffusionCo must be positive and finite".into(),
            ));
        }
        Some(co)
    } else {
        None
    };
    let schemes = Schemes::read(case, vortia)?;
    if !vortia && case.control.get("freezeLimiters").is_some() {
        return Err(SolverError::Setup(
            "rhoCentralFoam does not take freezeLimiters; use vortiaCentralFoam".into(),
        ));
    }
    if case.control.get("freezeLimiters").is_some()
        && switch(&case.control, "implicit") != Some(true)
    {
        // Tried with the implicit step only; holding exact weights blew up with the explicit one.
        return Err(SolverError::Setup(
            "freezeLimiters needs implicit yes".into(),
        ));
    }
    let mut limiters = HeldLimiters::read(&case.control)?;
    let sweeps = read_sweeps(&case.control, vortia)?;
    let run = RunControl::read(case)?;
    let start = case.dir.join(&run.start_name);

    let (mut p, mut p_cells) = Pressure::read(&start, &mesh)?;
    let mut p_b = p.bc.face_values(&mesh, &p_cells, &fv.delta_coeffs);
    let mut thermo = Thermo::read(gas, &mesh, &start, (&p_cells, &p_b))?;

    let mut u_field = VectorField::read(start.join("U"))?;
    check_dimensions("U", &u_field.dimensions, VELOCITY)?;
    let mut u_bc = VectorBoundary::from_field_with(&u_field, &mesh, CENTRAL_VELOCITY_KINDS)?;
    hold_turning_walls(&mut u_field, &mesh, &u_bc);
    let u_driven = PressureVelocity::read(&u_field, &mesh, &fv)?;
    let programmed = Programmed::read(&p.file, &u_field, &mesh)?;
    let stream = FreeStream::read(&p.file, &u_field, &mesh)?;
    if let Some(c) = u_bc.conditions.iter().find(|c| {
        !matches!(
            c,
            VectorBc::FixedValue(_)
                | VectorBc::ZeroGradient
                | VectorBc::Mixed { .. }
                | VectorBc::Wedge { .. }
                | VectorBc::Slip { .. }
                | VectorBc::Empty
        )
    }) {
        return Err(SolverError::Setup(format!(
            "U: condition {c:?} is not supported yet; use fixedValue or zeroGradient"
        )));
    }
    let mut u = u_field
        .internal
        .expand(mesh.n_cells())
        .ok_or_else(|| SolverError::Setup("U does not fit the mesh".into()))?;
    if vortia {
        if u.iter().any(|v| v.z.abs() > 1.0e-8) {
            return Err(SolverError::Setup(
                "the start contains azimuthal velocity; initialise a fresh no-swirl case".into(),
            ));
        }
        for v in &mut u {
            v.z = 0.0;
        }
    }
    let mut u_b = u_bc.face_values(&mesh, &u);
    u_driven.initial_values(&mesh, &mut u_b);
    stream.update(&mesh, &fv, &mut p.bc, &mut u_bc, &u_b);

    let (mut rho, mut rho_b): WithBoundary =
        if !vortia && (start.join("rho").is_file() || start.join("rho.gz").is_file()) {
            read_calculated(&mesh, &start.join("rho"), DENSITY)?
        } else {
            (mul(&p_cells, &thermo.psi), mul_b(&p_b, &thermo.psi_b))
        };
    // rhoU = rho U and rhoE = rho (e + ½|U|²), whose cells the equations
    // advance and whose boundary values the loop sets from the others.
    let mut rho_u: Vec<Vec3> = rho.iter().zip(&u).map(|(&r, &v)| v * r).collect();
    let mut rho_u_b: Vec<Option<Vec3>> = rho_b
        .iter()
        .zip(&u_b)
        .map(|(r, v)| r.zip(*v).map(|(r, v)| v * r))
        .collect();
    let mut rho_e: Vec<f64> = rho
        .iter()
        .zip(&thermo.he)
        .zip(&u)
        .map(|((&r, &e), &v)| r * (e + 0.5 * mag_sqr(v)))
        .collect();

    let valid = solution_directions(&mesh, &fv);
    let wedge = mesh
        .patches()
        .iter()
        .any(|p| p.kind == PatchKind::Wedge && p.size > 0);
    // Two dimensions, a slab or a revolved wedge: the third component of the velocity is held at
    // zero, which on a wedge is the swirl.
    if vortia && !(valid[0] && valid[1] && (wedge || !valid[2])) {
        return Err(SolverError::Setup(
            "vortiaCentralFoam requires a 2D mesh in the xy plane or an x-axis wedge in it".into(),
        ));
    }
    if vortia && wedge && switch(&case.control, "noSwirl") != Some(true) {
        return Err(SolverError::Setup(
            "vortiaCentralFoam requires an x-axis wedge in the xy plane and noSwirl true".into(),
        ));
    }
    let mut turbulence = match &model {
        Model::SpalartAllmaras(ras) => {
            let coeffs = ras.dict("SpalartAllmarasCoeffs").unwrap_or(ras);
            let sa = SpalartAllmaras::read(case, &mesh, &fv, &start, Some(coeffs), None, true)?;
            Some(Turbulence::SpalartAllmaras(Box::new(sa)))
        }
        Model::KOmegaSst(coeffs) => {
            let (u_init, unevaluated) = u_driven.initial_boundary(&u_bc);
            Some(Turbulence::KOmegaSst(Box::new(GasSst::read(
                case,
                (&mesh, &fv),
                &start,
                coeffs.as_ref(),
                (&rho, &rho_b),
                (&thermo.mu, &thermo.mu_b),
                (&u_init, &u, &unevaluated),
                [None, None],
            )?)))
        }
        _ => None,
    };
    let gamma = thermo.gas.cp_by_cpv();
    let n_internal = mesh.n_internal_faces();
    let n_faces = mesh.n_faces();
    let mut r_delta_t = vec![1.0 / run.delta_t; mesh.n_cells()];
    // `implicit yes`: each step's change goes through a lower-upper sweep, which lets `maxCo`
    // be far above the explicit limit.
    let implicit = (vortia && switch(&case.control, "implicit") == Some(true))
        .then(|| lusgs::Sweep::new(&mesh));
    // `implicitSweeps`: that many sweeps, with friction and conduction in their matrix.
    let coupled = sweeps.is_some();
    if let Some(t) = turbulence.as_mut() {
        t.start(
            (&mesh, &fv),
            (&u, &u_bc),
            &u_b,
            &spalart::Gas {
                rho: &rho,
                rho_b: &rho_b,
                rho_old: &rho,
                mu: &thermo.mu,
                mu_b: &thermo.mu_b,
                r_delta_t: &r_delta_t,
            },
        );
    }
    let volumes = fv.volumes();
    let total_volume: f64 = volumes.iter().sum();
    // Local time has no common elapsed time and viscous runs have extra surface terms.
    let inventory = (stepping == Stepping::Euler && viscous.is_none())
        .then(|| Inventory::from_cells(volumes, &rho, &rho_u, &rho_e));
    let mut outward = Inventory::default();

    // The energy a candidate update may not reach down to, from the
    // pressure the run starts with (a perfect gas's does not depend on it).
    let minimum_e = (
        p_cells
            .iter()
            .map(|&p| thermo.gas.he(p, MINIMUM_TEMPERATURE))
            .collect::<Vec<_>>(),
        p_b.iter()
            .map(|p| p.map(|p| thermo.gas.he(p, MINIMUM_TEMPERATURE)))
            .collect::<Vec<_>>(),
    );

    let mut steps = Vec::new();
    let mut monitor = if vortia {
        let nu = turbulence.as_ref().map(|t| t.monitored());
        Some(Monitor::new(
            &case.dir,
            Limits::read(&case.control)?,
            &Fields {
                p: (&p_cells, &p_b),
                t: (&thermo.t, &thermo.t_b),
                rho: (&rho, &rho_b),
                u: (&u, &u_b),
                nu_tilda: nu.map(|n| (n.cells.as_slice(), n.faces.as_slice())),
            },
            run.start_time,
            &mut log,
        ))
    } else {
        None
    };
    let mut records = Monitors::read(case, (&mesh, &fv), &run.start_name, &mut log)?;
    let mut converged = false;
    for step in 1..=run.n_steps {
        crate::cancel::check()?;
        let name = run.name(step);

        // The directed face values of the primitive fields.
        let r_psi = par::of(&thermo.psi, |&s| 1.0 / s);
        let r_psi_b = par::of(&thermo.psi_b, |s| s.map(|s| 1.0 / s));
        let c = par::of(&r_psi, |&r| (gamma * r).sqrt());
        let c_b = par::of(&r_psi_b, |r| r.map(|r| (gamma * r).sqrt()));
        // Of the case, not of this run: one that is continued goes on counting.
        let iteration = (run.time(step) / run.delta_t).round() as i64;
        if step == 1 && limiters.resume(&start, iteration, &schemes, n_internal) {
            log("Vortia: the slope limiters go on from where they were held\n");
        }
        if limiters.start(iteration) {
            log("Vortia: the slope limiters may only close from now on\n");
        }
        let mut scalar =
            |scheme: Reconstruction, cells: &[f64], boundary: &[Option<f64>], grad: GradScheme| {
                let mut side = |dir: f64| {
                    let w =
                        limiters.hold(dir, scheme.weights(&mesh, &fv, dir, cells, boundary, grad));
                    interpolate(&mesh, &w, cells, boundary)
                };
                (side(1.0), side(-1.0))
            };
        // What the step starts from, for the monitor's sample.
        let sampled_start = monitor.as_ref().filter(|m| m.due()).map(|_| {
            (
                p_cells.clone(),
                thermo.t.clone(),
                rho.clone(),
                u.clone(),
                c.clone(),
            )
        });
        let (rho_pos, rho_neg) = scalar(schemes.rho, &rho, &rho_b, schemes.grads[0]);
        let (r_psi_pos, r_psi_neg) = scalar(schemes.t, &r_psi, &r_psi_b, schemes.grads[1]);
        let (c_pos, c_neg) = scalar(schemes.t, &c, &c_b, schemes.grads[2]);
        let (e_pos, e_neg) = scalar(schemes.t, &thermo.he, &thermo.he_b, schemes.grads[3]);
        let mut vector = |dir: f64| {
            let w = limiters.hold(
                dir,
                schemes
                    .u
                    .weights_vector(&mesh, &fv, dir, &rho_u, &rho_u_b, schemes.grads[4]),
            );
            interpolate(&mesh, &w, &rho_u, &rho_u_b)
        };
        let (rho_u_pos, rho_u_neg) = (vector(1.0), vector(-1.0));

        let fluxes = par::map(n_faces, |f| {
            if f >= n_internal && rho_b.get(f - n_internal).copied().flatten().is_none() {
                return FaceFlux::default();
            }
            let at = |v: &[f64]| v.get(f).copied().unwrap_or(0.0);
            let vec_at = |v: &[Vec3]| v.get(f).copied().unwrap_or_default();
            let pos = Side {
                rho: at(&rho_pos),
                rho_u: vec_at(&rho_u_pos),
                r_psi: at(&r_psi_pos),
                c: at(&c_pos),
                e: at(&e_pos),
            };
            let neg = Side {
                rho: at(&rho_neg),
                rho_u: vec_at(&rho_u_neg),
                r_psi: at(&r_psi_neg),
                c: at(&c_neg),
                e: at(&e_neg),
            };
            let sf = fv.geo.face_areas.get(f).copied().unwrap_or_default();
            face_flux(schemes.flux, sf, at(&fv.mag_sf), pos, neg)
        });
        if inventory.is_some() {
            for out in fluxes.iter().skip(n_internal) {
                outward.add(run.delta_t, out.phi, out.phi_up, out.phi_ep);
            }
        }
        let phi = par::of(&fluxes, |x| x.phi);
        let phi_up = par::of(&fluxes, |x| x.phi_up);
        let phi_ep = par::of(&fluxes, |x| x.phi_ep);
        let amax_sf = par::of(&fluxes, |x| x.amax_sf);
        let u_face = par::of(&fluxes, |x| x.u_face);
        drop(fluxes);

        // centralCourantNo.H
        let sum_amax = surface_sum(&mesh, &amax_sf);
        let max_co = sum_amax
            .iter()
            .zip(volumes)
            .map(|(&s, &v)| s / v)
            .fold(f64::NEG_INFINITY, f64::max);
        let mean_co = 0.5 * (sum_amax.iter().sum::<f64>() / total_volume) * run.delta_t;
        let co = 0.5 * max_co * run.delta_t;
        log(&format!("Mean and max Courant Numbers = {mean_co} {co}\n"));
        let mut spread = None;
        if let Some(local) = stepping.at(run.start_time + (step - 1) as f64 * run.delta_t) {
            spread = Some(local.smoothing);
            let mut r = local_r_delta_t(volumes, &sum_amax, local);
            // vortiaCentralFoam also bounds the time step of the explicit
            // viscous work and the heat diffusion, which the acoustic
            // Courant number does not.
            if let (Some(co), Some(_)) = (max_diffusion_co, &viscous) {
                let gas = spalart::Gas {
                    rho: &rho,
                    rho_b: &rho_b,
                    rho_old: &rho,
                    mu: &thermo.mu,
                    mu_b: &thermo.mu_b,
                    r_delta_t: &r_delta_t,
                };
                let (mu_eff, mu_eff_b) = match &turbulence {
                    Some(t) => t.mu_eff(&gas),
                    None => (thermo.mu.clone(), thermo.mu_b.clone()),
                };
                let (alpha_eff, alpha_eff_b) =
                    alpha_eff(&thermo, turbulence.as_ref().and_then(|t| t.alphat()));
                let rate = diffusion_rate(
                    &mesh,
                    &fv,
                    (&rho, &rho_b),
                    (&mu_eff, &mu_eff_b),
                    (&alpha_eff, &alpha_eff_b),
                    gamma,
                    implicit.is_none(),
                );
                for (r, d) in r.iter_mut().zip(&rate) {
                    *r = max(*r, d / co);
                }
            }
            if coupled {
                hold_open_cells(&mesh, &sum_amax, &mut r, volumes);
            }
            if vortia || local.smoothing < 1.0 {
                smooth(&mesh, &mut r, local.smoothing);
            }
            // The step may not lengthen by more than a tenth at once.
            if vortia && step >= 3 {
                for (r, &before) in r.iter_mut().zip(&r_delta_t) {
                    *r = max(*r, 0.9 * before);
                }
            }
            r_delta_t = r;
            let low = r_delta_t.iter().copied().fold(f64::INFINITY, f64::min);
            let high = r_delta_t.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            log(&format!(
                "Flow time scale min/max = {}, {}\n",
                1.0 / high,
                1.0 / low
            ));
        }
        log(&format!("\nTime = {name}\n\n"));

        // tauMC and what the step started from, for the viscous terms.
        let viscous_start = viscous.as_ref().map(|v| {
            let (mu_eff, mu_eff_b) = match &turbulence {
                Some(t) => t.mu_eff(&spalart::Gas {
                    rho: &rho,
                    rho_b: &rho_b,
                    rho_old: &rho,
                    mu: &thermo.mu,
                    mu_b: &thermo.mu_b,
                    r_delta_t: &r_delta_t,
                }),
                None => (thermo.mu.clone(), thermo.mu_b.clone()),
            };
            // Before the first update, a pressure-driven outlet still holds
            // the value of its file, with no gradient.
            let (first_bc, unevaluated) = if step == 1 {
                u_driven.initial_boundary(&u_bc)
            } else {
                (u_bc.clone(), Vec::new())
            };
            let grad = stress::grad_with(v.velocity_grad, &mesh, &fv, &first_bc, &u, &unevaluated);
            let (tau, tau_b) = dev2_stress_of(&grad, &mu_eff, &mu_eff_b);
            let tau_dot = dot_interpolate_tensor(&mesh, &fv, &tau, &tau_b);
            let div_tau = divergence(&mesh, &fv, &tau_dot);
            Start {
                rho: rho.clone(),
                u: u.clone(),
                he: thermo.he.clone(),
                tau_dot,
                div_tau,
                mu_f: face_diffusivity(&mesh, &fv, &mu_eff, &mu_eff_b),
                grad: (step > 1).then_some(grad.0),
            }
        });

        let balance = match (&implicit, &viscous, &viscous_start) {
            (Some(_), Some(v), Some(start)) => {
                let flow = Flow {
                    u_b: &u_b,
                    phi: &phi,
                };
                let he_bc = thermo.energy_boundary(&mesh, &fv, &p_b, &flow);
                let alphat = turbulence.as_ref().and_then(|t| t.alphat());
                let own;
                let grad = match &start.grad {
                    Some(g) => g,
                    None => {
                        own = stress::grad(v.velocity_grad, &mesh, &fv, &u_bc, &u).0;
                        &own
                    }
                };
                let force =
                    |part| viscous_force(&mesh, &fv, &u_bc, v, start, (&u, Some(grad)), part);
                let on = (&u[..], &u_bc, Some(&grad[..]));
                let work = |part| viscous_work(&mesh, &fv, v, start, on, &u_face, part);
                let heat = |part| heat_diffusion(&mesh, &fv, v, &thermo, &he_bc, alphat, part);
                let (held_force, held_heat) = (force(Part::Implicit)?, heat(Part::Implicit)?);
                Some(Balance {
                    force: force(Part::Whole)?.residual(&mesh, &u, valid)?,
                    work: work(Part::Whole),
                    heat: heat(Part::Whole)?.residual(&mesh, &thermo.he),
                    implicit_force: held_force.residual(&mesh, &u, valid)?,
                    implicit_work: work(Part::Implicit),
                    implicit_heat: held_heat.residual(&mesh, &thermo.he),
                    matrix: coupled.then(|| conductances(&mesh, &held_force, &held_heat)),
                })
            }
            _ => None,
        };

        let part_left = if balance.is_some() {
            Part::Implicit
        } else {
            Part::Whole
        };

        // vortiaCentralFoam goes back to the state the step began with when
        // a candidate update leaves no positive density, energy or
        // temperature, and tries again with half the step: with local steps, in the
        // cells at fault and by smoothing around them, so that one cell does not hold
        // the whole domain still; in every cell once that has not been enough.
        let snapshot = vortia.then(|| {
            (
                (rho.clone(), rho_b.clone(), rho_u.clone(), rho_e.clone()),
                (
                    u_bc.clone(),
                    thermo.clone(),
                    p_cells.clone(),
                    p.bc.clone(),
                    p_b.clone(),
                ),
            )
        });
        let mut rejections = 0usize;
        // Each `reject!` restores the snapshot and retries through
        // `continue 'attempt`; an attempt that gets through is accepted.
        let mut accepted = false;
        'attempt: while !accepted {
            macro_rules! reject {
                ($what:expr, $cells:expr) => {
                    reject!($what, $cells, String::new())
                };
                ($what:expr, $cells:expr, $where:expr) => {{
                    let at_fault: Vec<usize> = $cells;
                    log(&format!(
                        "Vortia: rejected {}; halving local steps{}\n",
                        $what,
                        place(&at_fault, &fv.geo.cell_centres)
                    ));
                    rejections += 1;
                    if rejections > MAX_REJECTIONS {
                        return Err(SolverError::Setup(format!(
                            "no positive conservative update after {MAX_REJECTIONS} reductions{}",
                            $where
                        )));
                    }
                    match spread {
                        Some(smoothing)
                            if !at_fault.is_empty() && rejections <= LOCAL_REJECTIONS =>
                        {
                            for &cell in &at_fault {
                                if let Some(r) = r_delta_t.get_mut(cell) {
                                    *r *= 2.0;
                                }
                            }
                            smooth(&mesh, &mut r_delta_t, smoothing);
                        }
                        _ => {
                            for r in &mut r_delta_t {
                                *r *= 2.0;
                            }
                        }
                    }
                    if let Some((first, second)) = &snapshot {
                        (rho, rho_b, rho_u, rho_e) = first.clone();
                        (u_bc, thermo, p_cells, p.bc, p_b) = second.clone();
                    }
                    continue 'attempt;
                }};
            }
            // Density, momentum, then velocity.
            let swept = implicit.as_ref().map(|links| {
                let div_rho = ops::surface_integrate(&mesh, &fv, &phi);
                let div_momentum = divergence(&mesh, &fv, &phi_up);
                let div_e = ops::surface_integrate(&mesh, &fv, &phi_ep);
                let at = |v: &[f64], i: usize| v.get(i).copied().unwrap_or(0.0);
                let mut div = par::map(mesh.n_cells(), |i| {
                    let d = div_momentum.get(i).copied().unwrap_or_default();
                    lusgs::Conserved {
                        rho: at(&div_rho, i),
                        rho_u: Vec3::new(
                            if valid[0] { d.x } else { 0.0 },
                            if valid[1] { d.y } else { 0.0 },
                            if valid[2] { d.z } else { 0.0 },
                        ),
                        rho_e: at(&div_e, i),
                    }
                });
                if let Some(b) = &balance {
                    par::each(&mut div, |i, d| {
                        let vol = at(volumes, i);
                        let force = b.force.get(i).copied().unwrap_or_default();
                        d.rho_u = d.rho_u - force / vol;
                        d.rho_e -= at(&b.work, i) + at(&b.heat, i) / vol;
                    });
                }
                let flow = lusgs::Flow {
                    rho: &rho,
                    rho_u: &rho_u,
                    rho_e: &rho_e,
                    p: &p_cells,
                    c: &c,
                };
                lusgs::sweep(
                    &mesh,
                    &fv,
                    links,
                    &flow,
                    &r_delta_t,
                    &div,
                    balance.as_ref().and_then(|b| b.matrix.as_ref()),
                    sweeps.unwrap_or(1),
                )
            });
            let rho_new = match &swept {
                Some(d) => par::of2(&rho, d, |r, d| r + d.rho),
                None => advance(
                    &rho,
                    &ops::surface_integrate(&mesh, &fv, &phi),
                    volumes,
                    &r_delta_t,
                ),
            };
            if vortia {
                let empty = failing(&rho_new, |_, r| r > 1.0e-12);
                if !empty.is_empty() {
                    reject!("a non-positive density", empty);
                }
            }
            let rho_u_new = match &swept {
                Some(d) => par::of2(&rho_u, d, |m, d| *m + d.rho_u),
                None => advance_vector(&mesh, &fv, valid, &rho_u, &phi_up, &r_delta_t),
            };
            rho_u = rho_u_new;
            rho = rho_new;
            // `rho.correctBoundaryConditions()` leaves the faces of the other
            // patches alone (`calculated`) but takes the cell's density on a
            // wedge, whose condition is a constraint.
            for patch in mesh.patches() {
                if patch.kind != PatchKind::Wedge {
                    continue;
                }
                for f in patch.faces() {
                    let cell = mesh.owner().get(f).and_then(|&c| rho.get(c)).copied();
                    if let (Some(slot), Some(cell)) = (rho_b.get_mut(f - n_internal), cell) {
                        *slot = Some(cell);
                    }
                }
            }
            u = par::of2(&rho_u, &rho, |&m, &r| m / r);
            if vortia {
                par::each2(&mut u, &mut rho_u, |_, v, m| {
                    v.z = 0.0;
                    m.z = 0.0;
                });
            }
            u_driven.update(&mesh, &fv, &mut u_bc, &rho_b, &phi);
            stream.update(&mesh, &fv, &mut p.bc, &mut u_bc, &u_b);
            programmed.update_velocity(&mesh, &fv, &mut u_bc, (&u, &thermo.t, &p_cells));
            u_b = u_bc.face_values(&mesh, &u);
            // The momentum on the boundary takes the density the step began
            // with, which is not updated until the pressure is.
            rho_u_b = par::of2(&rho_b, &u_b, |r, v| r.zip(*v).map(|(r, v)| v * r));

            if let (Some(v), Some(start), false) = (&viscous, &viscous_start, coupled) {
                let mut eqn = momentum_equation(
                    &mesh,
                    &fv,
                    &u_bc,
                    v,
                    start,
                    (&rho, &u),
                    &r_delta_t,
                    part_left,
                )?;
                if let Some(b) = &balance {
                    for (s, &force) in eqn.source.iter_mut().zip(&b.implicit_force) {
                        *s = *s - force;
                    }
                }
                let mut solved = u.clone();
                // There is no swirl: what it came out at would be thrown away.
                let of = [valid[0], valid[1], valid[2] && !vortia];
                let perfs = eqn.solve_segregated(&mesh, &mut solved, None, of, |m, x, _| {
                    v.u_solver.0.solve(m, x, &v.u_solver.1)
                })?;
                for (cmpt, perf) in perfs {
                    let field = ["Ux", "Uy", "Uz"].get(cmpt).copied().unwrap_or("U");
                    log(&solve_line(field, &perf));
                }
                u = solved;
                if vortia {
                    for v in &mut u {
                        v.z = 0.0;
                    }
                }
                programmed.update_velocity(&mesh, &fv, &mut u_bc, (&u, &thermo.t, &p_cells));
                u_b = u_bc.face_values(&mesh, &u);
                rho_u = par::of2(&rho, &u, |&r, &x| x * r);
                rho_u_b = par::of2(&rho_b, &u_b, |r, x| r.zip(*x).map(|(r, x)| x * r));
            }

            // Energy, temperature and pressure.
            // The swept change of the energy, as the divergence that gives it over the step.
            let div_energy: Vec<f64> = match &swept {
                Some(d) => par::of2(d, &r_delta_t, |d, r| -d.rho_e * r),
                None => ops::surface_integrate(&mesh, &fv, &phi_ep),
            };
            let rho_e_new = match (&viscous, &viscous_start) {
                (Some(v), Some(start)) if !coupled => {
                    let mut work =
                        viscous_work(&mesh, &fv, v, start, (&u, &u_bc, None), &u_face, part_left);
                    if let Some(b) = &balance {
                        for (w, before) in work.iter_mut().zip(&b.implicit_work) {
                            *w -= before;
                        }
                    }
                    advance_with(&rho_e, &div_energy, &work, volumes, &r_delta_t)
                }
                _ => advance(&rho_e, &div_energy, volumes, &r_delta_t),
            };
            rho_e = rho_e_new;
            let e = par::of3(&rho_e, &rho, &u, |&re, &r, &v| re / r - 0.5 * mag_sqr(v));
            if vortia && !energy_is_physical(&e, &[], &minimum_e) {
                reject!(
                    "an explicit energy below the minimum",
                    failing(&e, |i, e| minimum_e.0.get(i).is_none_or(|&m| e > m)),
                    lowest_energy(&e, &minimum_e.0, &fv.geo.cell_centres, "cell")
                );
            }
            let set = thermo.set_energy(
                &mesh,
                e,
                &p_cells,
                &p_b,
                &Flow {
                    u_b: &u_b,
                    phi: &phi,
                },
            );
            match set {
                Ok(()) => {}
                Err(_) if vortia => reject!(
                    "a temperature that is not positive",
                    unphysical(&mesh, &thermo, &minimum_e)
                ),
                Err(e) => return Err(e),
            }
            if vortia && !energy_is_physical(&[], &thermo.he_b, &minimum_e) {
                let centres = fv.geo.face_centres.get(n_internal..).unwrap_or_default();
                let he: Vec<f64> = thermo.he_b.iter().map(|e| e.unwrap_or(f64::MAX)).collect();
                let least: Vec<f64> = minimum_e.1.iter().map(|m| m.unwrap_or(f64::MIN)).collect();
                reject!(
                    "an explicit energy below the minimum",
                    unphysical(&mesh, &thermo, &minimum_e),
                    lowest_energy(&he, &least, centres, "boundary face")
                );
            }
            if let (Some(v), Some(start), false) = (&viscous, &viscous_start, coupled) {
                let diffused = diffuse_energy(
                    &mesh,
                    &fv,
                    v,
                    &mut thermo,
                    start,
                    (&rho, &p_cells, &p_b),
                    &Flow {
                        u_b: &u_b,
                        phi: &phi,
                    },
                    &r_delta_t,
                    turbulence.as_ref().and_then(|t| t.alphat()),
                    balance.as_ref().map(|b| b.implicit_heat.as_slice()),
                    &mut log,
                );
                match diffused {
                    Ok(()) => {}
                    Err(_) if vortia => reject!(
                        "a temperature that is not positive",
                        unphysical(&mesh, &thermo, &minimum_e)
                    ),
                    Err(e) => return Err(e),
                }
                if vortia && !energy_is_physical(&thermo.he, &thermo.he_b, &minimum_e) {
                    reject!(
                        "a diffused energy below the minimum",
                        unphysical(&mesh, &thermo, &minimum_e)
                    );
                }
                rho_e = par::of3(&rho, &thermo.he, &u, |&r, &e, &v| {
                    r * (e + 0.5 * mag_sqr(v))
                });
            }
            p_cells = par::of2(&rho, &thermo.psi, |&r, &s| r / s);
            p.total
                .update(&mesh, &mut p.bc, (&rho_b, &thermo.psi_b), &u_b, &phi);
            programmed.update_pressure(&mesh, &fv, &mut p.bc, &u_b, &thermo.t_b, &p_cells);
            p_b = p.bc.face_values(&mesh, &p_cells, &fv.delta_coeffs);
            rho_b = mul_b(&thermo.psi_b, &p_b);
            accepted = true;
        }
        let _ = Location::Cells;
        if let (Some(t), Some(start)) = (turbulence.as_mut(), &viscous_start) {
            let sound_squared: Vec<f64> = thermo.psi.iter().map(|&s| gamma / s).collect();
            t.correct(
                (&mesh, &fv),
                (&u, &u_bc),
                &phi,
                (
                    &spalart::Gas {
                        rho: &rho,
                        rho_b: &rho_b,
                        rho_old: &start.rho,
                        mu: &thermo.mu,
                        mu_b: &thermo.mu_b,
                        r_delta_t: &r_delta_t,
                    },
                    &sound_squared,
                ),
                &mut log,
            )?;
        }

        for line in ["rho", "rhoU", "rhoE"] {
            log(&format!(
                "diagonal:  Solving for {line}, Initial residual = 0, Final residual = 0, No Iterations 0\n"
            ));
        }
        // The viscosity of the walls is the one the step took their friction with.
        let mu_boundary: Vec<Option<f64>> = match &viscous_start {
            _ if records.is_empty() => Vec::new(),
            Some(s) => (n_internal..n_faces)
                .map(|f| s.mu_f.get(f).copied())
                .collect(),
            None => vec![None; n_faces - n_internal],
        };
        let flow = Snapshot {
            mesh: &mesh,
            fv: &fv,
            u: &u,
            p: &p_cells,
            u_bc: &u_bc,
            p_bc: &p.bc,
            compressible: true,
            nu_boundary: &mu_boundary,
            t: Some((&thermo.t, &thermo.t_b)),
            frames: None,
            numbers: &[],
        };
        if !records.is_empty() {
            records.record(&flow, run.time(step), run.delta_t)?;
        }
        if let Some(m) = monitor.as_mut() {
            m.watch(records.coefficients());
            let sample = sampled_start.as_ref().map(|(p, t, rho, u, c)| {
                (
                    p.as_slice(),
                    t.as_slice(),
                    rho.as_slice(),
                    u.as_slice(),
                    c.as_slice(),
                )
            });
            let nu = turbulence.as_ref().map(|t| t.monitored());
            converged = m.check(
                (&mesh, &fv),
                &phi,
                &Fields {
                    p: (&p_cells, &p_b),
                    t: (&thermo.t, &thermo.t_b),
                    rho: (&rho, &rho_b),
                    u: (&u, &u_b),
                    nu_tilda: nu.map(|n| (n.cells.as_slice(), n.faces.as_slice())),
                },
                sample.map(|(p, t, rho, u, sound)| Origin {
                    p,
                    t,
                    rho,
                    u,
                    sound,
                }),
                &r_delta_t,
                run.start_time + step as f64 * run.delta_t,
                &mut log,
            )?;
        }
        // vortiaCentralFoam always keeps the state its run ends on, and the
        // one a converged run stops on.
        let written = run.writes(step) || (vortia && (step == run.n_steps || converged));
        if written && !records.is_empty() {
            records.write(&flow, &case.dir, &name, (&u_field, &p.file))?;
        }
        if written {
            u_field.internal = Data::NonUniform(u.clone());
            u_field.drop_zero_gradient_values();
            u_field.store_patch_values(&mesh, CENTRAL_VELOCITY_KINDS, &u_bc.face_values(&mesh, &u));
            u_field.write(&case.dir, &name)?;
            p.file.internal = Data::NonUniform(p_cells.clone());
            p.file.drop_zero_gradient_values();
            p.file
                .store_patch_values(&mesh, CENTRAL_PRESSURE_KINDS, &p_b);
            p.file.write(&case.dir, &name)?;
            thermo.to_write(&mesh).write(&case.dir, &name)?;
            if let Some(t) = &turbulence {
                t.write(&mesh, &case.dir, &name)?;
            }
            calculated_field(&mesh, "rho", Location::Cells, DENSITY, &rho, &rho_b)
                .write(&case.dir, &name)?;
            limiters.write(&case.dir.join(&name), &schemes, n_internal)?;
            if stepping != Stepping::Euler {
                let owner = mesh.owner();
                let on_faces: Vec<Option<f64>> = (n_internal..n_faces)
                    .map(|f| owner.get(f).and_then(|&o| r_delta_t.get(o)).copied())
                    .collect();
                calculated_field(
                    &mesh,
                    "rDeltaT",
                    Location::Cells,
                    [0, 0, -1, 0, 0, 0, 0],
                    &r_delta_t,
                    &on_faces,
                )
                .write(&case.dir, &name)?;
            }
        }
        steps.push(Step {
            time: name,
            solves: Vec::new(),
            written,
        });
        if converged {
            let settled = monitor.as_ref().is_some_and(Monitor::settled);
            log(if settled {
                "Vortia: the forces are steady; stopping the run\n"
            } else {
                "Vortia: converged; stopping the run\n"
            });
            break;
        }
    }
    records.flush()?;
    if let Some(m) = &monitor {
        m.finish(run.start_time + steps.len() as f64 * run.delta_t, &mut log);
    }
    if let Some(initial) = inventory {
        let end = Inventory::from_cells(volumes, &rho, &rho_u, &rho_e);
        initial.report(&end, &outward, &mut log)?;
    }
    log("End\n");
    let _ = (&mut p.bc, PatchKind::Empty);
    Ok(steps)
}

/// `−fvm::laplacian(μ, U) − fvc::div(tauMC)`: what viscosity does to the momentum of each cell,
/// with the viscosity and the transposed stress of the step's start. `grad` is `grad(U)`, when
/// it is known.
#[allow(clippy::too_many_arguments)]
fn viscous_force(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    u_bc: &VectorBoundary,
    v: &Viscous,
    start: &Start,
    (u, grad): (&[Vec3], Option<&[Tensor]>),
    part: Part,
) -> Result<VectorMatrix> {
    let mut eqn = VectorMatrix::new(mesh);
    let mu_f = &start.mu_f;
    let mut lap = VectorMatrix::laplacian(
        mesh,
        fv,
        u_bc,
        mu_f,
        u,
        v.momentum_sn_grad.0.without_correction(),
    )?;
    if part == Part::Whole && v.momentum_sn_grad.0 == SnGrad::Corrected {
        let own;
        let g = match grad {
            Some(g) => g,
            None => {
                own = stress::grad(v.velocity_grad, mesh, fv, u_bc, u).0;
                &own
            }
        };
        let mut corr = correction::sn_grad_correction_vector(mesh, fv, g);
        if let Some(k) = v.momentum_sn_grad.1 {
            corr = correction::limit_correction(mesh, fv, u, &corr, k, Vec3::norm);
        }
        let flux = correction::scale_by_gamma_mag_sf(fv, mu_f, &corr);
        correction::subtract_divergence(&mut lap.source, mesh, &flux);
    }
    eqn.sub(&lap);
    if part == Part::Implicit {
        return Ok(eqn);
    }
    par::each(&mut eqn.source, |c, s| {
        let d = start.div_tau.get(c).copied().unwrap_or_default();
        *s = *s + d * fv.volumes().get(c).copied().unwrap_or(0.0);
    });
    Ok(eqn)
}

/// `fvm::ddt(ρ, U) − fvc::ddt(ρ, U) − fvm::laplacian(μ, U) − fvc::div(tauMC)`
/// with the velocity the inviscid update gave and the density it ended on.
#[allow(clippy::too_many_arguments)]
fn momentum_equation(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    u_bc: &VectorBoundary,
    v: &Viscous,
    start: &Start,
    (rho, u): (&[f64], &[Vec3]),
    r_delta_t: &[f64],
    part: Part,
) -> Result<VectorMatrix> {
    let (diag, source) = ddt_correction(rho, &start.rho, &start.u, u, fv.volumes(), r_delta_t);
    let mut eqn = VectorMatrix::new(mesh);
    eqn.ldu.diag = diag;
    eqn.source = source;
    eqn.add(&viscous_force(mesh, fv, u_bc, v, start, (u, None), part)?);
    Ok(eqn)
}

/// The work of the viscous stress, `∇·(σ·U)`, in every cell: the stress of `u`, with the
/// transposed part of the step's start, on the faces' velocities. `grad` as in [`viscous_force`].
fn viscous_work(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    v: &Viscous,
    start: &Start,
    (u, u_bc, grad): (&[Vec3], &VectorBoundary, Option<&[Tensor]>),
    u_face: &[Vec3],
    part: Part,
) -> Vec<f64> {
    let scheme = match part {
        Part::Whole => v.face_sn_grad,
        Part::Implicit => (v.face_sn_grad.0.without_correction(), None),
    };
    let own;
    // Only the correction for skewed faces looks at it.
    let g = match grad {
        Some(g) => g,
        None if scheme.0 == SnGrad::Corrected => {
            own = stress::grad(v.velocity_grad, mesh, fv, u_bc, u).0;
            &own
        }
        None => &[],
    };
    let sn = correction::face_sn_grad_vector(mesh, fv, u_bc, u, scheme, g);
    let sigma_dot_u = par::map(sn.len(), |f| {
        let mu = start.mu_f.get(f).copied().unwrap_or(0.0);
        let mag = fv.mag_sf.get(f).copied().unwrap_or(0.0);
        let sn = sn.get(f).copied().unwrap_or_default();
        let tau = start.tau_dot.get(f).copied().unwrap_or_default();
        let u = u_face.get(f).copied().unwrap_or_default();
        (sn * (mu * mag) + tau).dot(u)
    });
    ops::surface_integrate(mesh, fv, &sigma_dot_u)
}

/// `−fvm::laplacian(αEff, e)`, with the diffusivity and the energy `thermo` holds.
fn heat_diffusion(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    v: &Viscous,
    thermo: &Thermo,
    he_bc: &Boundary,
    alphat: Option<&crate::rans::ModelField>,
    part: Part,
) -> Result<ScalarMatrix> {
    let mut eqn = ScalarMatrix::new(mesh);
    let (alpha_eff, alpha_eff_b) = alpha_eff(thermo, alphat);
    let alpha_f = face_diffusivity(mesh, fv, &alpha_eff, &alpha_eff_b);
    let mut lap = ScalarMatrix::laplacian(
        mesh,
        fv,
        he_bc,
        &alpha_f,
        v.energy_sn_grad.0.without_correction(),
    )?;
    if part == Part::Whole && v.energy_sn_grad.0 == SnGrad::Corrected {
        let g = limited::grad(v.energy_grad, mesh, fv, &thermo.he, &thermo.he_b);
        let mut corr = correction::sn_grad_correction(mesh, fv, &g);
        if let Some(k) = v.energy_sn_grad.1 {
            corr = correction::limit_correction(mesh, fv, &thermo.he, &corr, k, f64::abs);
        }
        let flux = correction::scale_by_gamma_mag_sf(fv, &alpha_f, &corr);
        correction::subtract_divergence(&mut lap.ldu.source, mesh, &flux);
    }
    eqn.sub(&lap);
    Ok(eqn)
}

/// What viscosity and conduction do to each cell at the start of a step. The implicit step
/// sweeps them with the convective fluxes, and the equations after it solve only for how they
/// change, so that a cell stops when all its fluxes balance. Left out of the sweep, the state a
/// run settled on depended on its time step and did not balance the mass.
struct Balance {
    /// The viscous force on each cell.
    force: Vec<Vec3>,
    /// The work of the viscous stress, per unit volume.
    work: Vec<f64>,
    /// The heat conducted into each cell.
    heat: Vec<f64>,
    /// The same three without what the matrices leave out: what the equations after the sweep
    /// start from.
    implicit_force: Vec<Vec3>,
    implicit_work: Vec<f64>,
    implicit_heat: Vec<f64>,
    /// What the sweeps hold of the three. With it there are no equations after them.
    matrix: Option<lusgs::Diffusion>,
}

/// The sweeps of each implicit step (`implicitSweeps`), when the case asks for them.
fn read_sweeps(control: &Dictionary, vortia: bool) -> Result<Option<usize>> {
    /// Far past what any step gains from: a typing error, not a choice.
    const MOST: i64 = 100;
    if control.get("implicitSweeps").is_none() {
        return Ok(None);
    }
    let refuse = |why: &str| Err(SolverError::Setup(why.into()));
    if !vortia {
        return refuse("rhoCentralFoam does not take implicitSweeps; use vortiaCentralFoam");
    }
    if switch(control, "implicit") != Some(true) {
        return refuse("implicitSweeps needs implicit yes");
    }
    match control.label("implicitSweeps") {
        Some(n) if (1..=MOST).contains(&n) => Ok(usize::try_from(n).ok()),
        _ => refuse("implicitSweeps must be a whole number from 1 to 100"),
    }
}

/// Keeps the step of the cells on open faces to a Courant number of 1. What a far field or an
/// outlet answers to a change of its cell is known only after the step: with a longer one the
/// cells there and their condition overshoot each other for ever.
fn hold_open_cells(mesh: &PolyMesh, sum_amax: &[f64], r_delta_t: &mut [f64], volumes: &[f64]) {
    let open = mesh.patches().iter().filter(|p| {
        !matches!(
            p.kind,
            PatchKind::Wall
                | PatchKind::Wedge
                | PatchKind::Empty
                | PatchKind::Symmetry
                | PatchKind::SymmetryPlane
        )
    });
    for &cell in open
        .flat_map(|p| p.faces())
        .filter_map(|f| mesh.owner().get(f))
    {
        if let (Some(r), Some(&s), Some(&v)) = (
            r_delta_t.get_mut(cell),
            sum_amax.get(cell),
            volumes.get(cell),
        ) {
            *r = max(*r, 0.5 * s / v);
        }
    }
}

/// Friction and conduction as the sweeps take them, out of the matrices of their equations.
fn conductances(mesh: &PolyMesh, force: &VectorMatrix, heat: &ScalarMatrix) -> lusgs::Diffusion {
    let faces = |lower: &[f64]| -> Vec<f64> { lower.iter().map(|k| max(-k, 0.0)).collect() };
    let mut edge = vec![Vec3::default(); mesh.n_cells()];
    let mut edge_heat = vec![0.0; mesh.n_cells()];
    let sides = mesh.owner().iter().skip(mesh.n_internal_faces());
    for ((&cell, &k), &h) in sides.zip(&force.internal_coeffs).zip(&heat.internal_coeffs) {
        if let Some(sum) = edge.get_mut(cell) {
            *sum = *sum + Vec3::new(max(k.x, 0.0), max(k.y, 0.0), max(k.z, 0.0));
        }
        if let Some(sum) = edge_heat.get_mut(cell) {
            *sum += max(h, 0.0);
        }
    }
    lusgs::Diffusion {
        momentum: faces(&force.ldu.lower),
        heat: faces(&heat.ldu.lower),
        edge,
        edge_heat,
    }
}

/// How much of the viscous fluxes. On a cell whose neighbour is not straight across the face
/// they have a part the matrices do not hold, taken from the gradients. After the sweep only
/// what the matrices hold may be solved for: the sweep has already taken the rest over the whole
/// step, and taking it again from the swept state pushes the wrong way once the step is longer
/// than the diffusion time of the cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Whole,
    /// The two-point differences alone, without the transposed stress either.
    Implicit,
}

/// `fvm::ddt(ρ, e) − fvc::ddt(ρ, e) − fvm::laplacian(αEff, e)`, solved, and
/// the temperature that follows. `counted` is the heat the step already has.
#[allow(clippy::too_many_arguments)]
fn diffuse_energy(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    v: &Viscous,
    thermo: &mut Thermo,
    start: &Start,
    (rho, p, p_b): (&[f64], &[f64], &[Option<f64>]),
    flow: &Flow<'_>,
    r_delta_t: &[f64],
    alphat: Option<&crate::rans::ModelField>,
    counted: Option<&[f64]>,
    log: &mut impl FnMut(&str),
) -> Result<()> {
    let he_bc = thermo.energy_boundary(mesh, fv, p_b, flow);
    let (diag, source) = ddt_correction(
        rho,
        &start.rho,
        &start.he,
        &thermo.he,
        fv.volumes(),
        r_delta_t,
    );
    let mut eqn = ScalarMatrix::new(mesh);
    eqn.ldu.diag = diag;
    eqn.ldu.source = source;
    let part = if counted.is_some() {
        Part::Implicit
    } else {
        Part::Whole
    };
    eqn.add(&heat_diffusion(mesh, fv, v, thermo, &he_bc, alphat, part)?);
    for (s, q) in eqn.ldu.source.iter_mut().zip(counted.unwrap_or_default()) {
        *s -= q;
    }
    let perf = eqn.solve(mesh, &mut thermo.he, |m, x| {
        v.e_solver.0.solve(m, x, &v.e_solver.1)
    })?;
    log(&solve_line("e", &perf));
    thermo.he_b = he_bc.face_values(mesh, &thermo.he, &fv.delta_coeffs);
    thermo.correct(mesh, p, p_b)
}

/// Whether every energy, cells and boundary faces, is finite and above the
/// minimum (`vortiaCentralFoam`'s `energyIsPhysical`; either list may be
/// left empty to check the other alone).
fn energy_is_physical(
    he: &[f64],
    he_b: &[Option<f64>],
    minimum: &(Vec<f64>, Vec<Option<f64>>),
) -> bool {
    he.iter()
        .zip(&minimum.0)
        .all(|(e, m)| e.is_finite() && e > m)
        && he_b.iter().zip(&minimum.1).all(|(e, m)| match (e, m) {
            (Some(e), Some(m)) => e.is_finite() && e > m,
            _ => true,
        })
}

/// The cells whose value is not finite or does not pass `good`.
fn failing(values: &[f64], good: impl Fn(usize, f64) -> bool) -> Vec<usize> {
    values
        .iter()
        .enumerate()
        .filter(|&(i, &v)| !v.is_finite() || !good(i, v))
        .map(|(i, _)| i)
        .collect()
}

/// The cells with an energy that is not above its minimum, or beside a boundary face whose
/// energy is not or whose temperature is not positive.
fn unphysical(
    mesh: &PolyMesh,
    thermo: &Thermo,
    minimum: &(Vec<f64>, Vec<Option<f64>>),
) -> Vec<usize> {
    let mut cells = failing(&thermo.he, |i, e| {
        minimum.0.get(i).is_none_or(|&least| e > least)
    });
    let beside = mesh.owner().iter().skip(mesh.n_internal_faces());
    for (k, &cell) in beside.enumerate() {
        let cold = |t: f64| !t.is_finite() || t <= 0.0;
        let low = |e: f64| {
            let least = minimum.1.get(k).copied().flatten();
            !e.is_finite() || least.is_some_and(|m| e <= m)
        };
        if thermo.t_b.get(k).copied().flatten().is_some_and(cold)
            || thermo.he_b.get(k).copied().flatten().is_some_and(low)
        {
            cells.push(cell);
        }
    }
    cells.sort_unstable();
    cells.dedup();
    cells
}

/// ` in N cells, the first at (x y z)` or nothing when there are none.
fn place(cells: &[usize], centres: &[Vec3]) -> String {
    match cells.first().and_then(|&c| centres.get(c)) {
        Some(c) => format!(
            " in {} cells, the first at ({:.6} {:.6} {:.6})",
            cells.len(),
            c.x,
            c.y,
            c.z
        ),
        None => String::new(),
    }
}

/// Where the energy is furthest below its minimum, for the message of a run that stops:
/// `: lowest at the cell at (x y z), energy E` or nothing when the lists are empty.
fn lowest_energy(he: &[f64], minimum: &[f64], centres: &[Vec3], what: &str) -> String {
    let worst = he
        .iter()
        .zip(minimum)
        .zip(centres)
        .map(|((e, m), c)| {
            (
                if e.is_finite() {
                    e - m
                } else {
                    f64::NEG_INFINITY
                },
                *e,
                *c,
            )
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match worst {
        Some((_, e, c)) => format!(
            ": lowest at the {what} at ({:.6} {:.6} {:.6}), energy {e:e} J/kg",
            c.x, c.y, c.z
        ),
        None => String::new(),
    }
}

/// `thermo.alphaEff(alphat)` of a gas solved for the internal energy:
/// `γ (α + αt)`, in the cells and on the boundary faces.
fn alpha_eff(
    thermo: &Thermo,
    alphat: Option<&crate::rans::ModelField>,
) -> (Vec<f64>, Vec<Option<f64>>) {
    let cp_by_cpv = thermo.gas.cp_by_cpv();
    let turbulent = |a: f64, t: Option<f64>| cp_by_cpv * (a + t.unwrap_or(0.0));
    let cells = par::map(thermo.alpha.len(), |i| {
        let a = thermo.alpha.get(i).copied().unwrap_or(0.0);
        turbulent(a, alphat.and_then(|t| t.cells.get(i).copied()))
    });
    let faces = par::map(thermo.alpha_b.len(), |i| {
        let a = thermo.alpha_b.get(i).copied().flatten()?;
        Some(turbulent(
            a,
            alphat.and_then(|t| t.faces.get(i).copied().flatten()),
        ))
    });
    (cells, faces)
}

/// The rate at which each cell's explicit viscous work and heat diffusion
/// would cross it, `Σ (Γ f |Sf| δ) / V` with `Γ = max(4/3 μEff/ρ,
/// γ αEff/ρ)` interpolated to the faces: what `vortiaCentralFoam`'s
/// `setRDeltaT.H` divides by `maxDiffusionCo`.
///
/// Without `sides` the wedge's two sides do not count. Nothing flows through them: what they
/// carry is the hoop stress, which the implicit step solves for. By the axis they are a fraction
/// of a millimetre apart, and counting them left the core of a turbulent jet marching hundreds
/// of times slower than the gas around it.
fn diffusion_rate(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    (rho, rho_b): (&[f64], &[Option<f64>]),
    (mu_eff, mu_eff_b): (&[f64], &[Option<f64>]),
    (alpha_eff, alpha_eff_b): (&[f64], &[Option<f64>]),
    gamma: f64,
    sides: bool,
) -> Vec<f64> {
    let diffusivity =
        |mu: f64, alpha: f64, rho: f64| max(4.0 / 3.0 * mu / rho, gamma * alpha / rho);
    let cells = par::of3(rho, mu_eff, alpha_eff, |&r, &m, &a| diffusivity(m, a, r));
    let faces = par::of3(rho_b, mu_eff_b, alpha_eff_b, |r, m, a| match (r, m, a) {
        (Some(r), Some(m), Some(a)) => Some(diffusivity(*m, *a, *r)),
        _ => None,
    });
    let on_faces = face_diffusivity(mesh, fv, &cells, &faces);
    let mut flux = par::of3(
        &on_faces,
        &fv.mag_sf,
        &fv.delta_coeffs,
        |g, mag_sf, delta| g * mag_sf * delta,
    );
    for patch in mesh.patches() {
        if sides || patch.kind != PatchKind::Wedge {
            continue;
        }
        for f in patch.faces() {
            if let Some(x) = flux.get_mut(f) {
                *x = 0.0;
            }
        }
    }
    par::of2(&surface_sum(mesh, &flux), fv.volumes(), |s, v| s / v)
}

/// `fvc::surfaceSum`: every cell's sum of its faces' values, the boundary
/// faces included.
fn surface_sum(mesh: &PolyMesh, face: &[f64]) -> Vec<f64> {
    let from = mesh.n_internal_faces();
    let at = |f: usize| face.get(f).copied().unwrap_or(0.0);
    let mut out: Vec<f64> = par::blank(mesh.n_cells());
    par::scatter(
        mesh.addressing(),
        &mut out,
        leave,
        |f, _, _| at(f),
        |v, x, _| *v += x,
        Some(|v: &mut f64, k: usize| *v += at(from + k)),
        leave,
    );
    out
}

/// `fvc::div` of a vector already on the faces.
fn divergence(mesh: &PolyMesh, fv: &FvGeometry, flux: &[Vec3]) -> Vec<Vec3> {
    let from = mesh.n_internal_faces();
    let at = |f: usize| flux.get(f).copied().unwrap_or_default();
    let mut out: Vec<Vec3> = par::blank(mesh.n_cells());
    par::scatter(
        mesh.addressing(),
        &mut out,
        leave,
        |f, _, _| at(f),
        |v, &x, side| match side {
            par::Side::Owner => *v = *v + x,
            par::Side::Neighbour => *v = *v - x,
        },
        Some(|v: &mut Vec3, k: usize| *v = *v + at(from + k)),
        |c, v| *v = *v / fv.volumes().get(c).copied().unwrap_or(1.0),
    );
    out
}

#[cfg(test)]
mod tests {
    use vortia_core::Aabb;
    use vortia_mesh::blocks::structured_box;

    use super::*;

    /// A cube of side 1 in 3×3×3 cells.
    fn cube() -> (PolyMesh, FvGeometry) {
        let bounds = Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 1.0),
        };
        let mesh = structured_box(bounds, [3, 3, 3]).unwrap();
        let fv = FvGeometry::new(&mesh);
        (mesh, fv)
    }

    /// The rate is `Σ Γ |Sf| δ / V`: a cell with six interior faces has
    /// `6 Γ / h²`, and a corner cell, whose three boundary faces are half a
    /// cell away, `9 Γ / h²`. The larger of the viscous and the thermal
    /// diffusivity is the one that counts.
    /// Air of one density, velocity and pressure.
    fn side(rho: f64, u: Vec3, p: f64) -> Side {
        Side {
            rho,
            rho_u: u * rho,
            r_psi: p / rho,
            c: (1.4 * p / rho).sqrt(),
            e: p / rho / 0.4,
        }
    }

    /// Two streams that slide along the face with one pressure: nothing crosses it with HLLC. The
    /// central flux mixes them, which is what thickened the edge of a jet.
    #[test]
    fn a_slip_line_passes_nothing_with_hllc() {
        let sf = Vec3::new(0.0, 2.0, 0.0);
        let (jet, still) = (
            side(0.3, Vec3::new(2000.0, 0.0, 0.0), 4.0e4),
            side(0.4, Vec3::default(), 4.0e4),
        );
        let hllc = face_flux(FluxScheme::Hllc, sf, 2.0, jet, still);
        assert!(hllc.phi.abs() < 1e-9 && hllc.phi_ep.abs() < 1e-3);
        assert!(hllc.phi_up.x.abs() < 1e-6 && (hllc.phi_up.y - 8.0e4).abs() < 1e-6);
        let central = face_flux(FluxScheme::Kurganov, sf, 2.0, jet, still);
        assert!(central.phi_up.x > 1.0e5, "{}", central.phi_up.x);
    }

    /// One state gives its own flux, faster than sound takes the side upwind, and turning the
    /// face round turns the flux.
    #[test]
    fn hllc_is_consistent_upwind_and_conservative() {
        let near = |a: &FaceFlux, m: f64, mom: Vec3, e: f64| {
            assert!((a.phi - m).abs() < 1e-9 * (1.0 + m.abs()), "{} {m}", a.phi);
            assert!(mag_sqr(a.phi_up - mom).sqrt() < 1e-9 * (1.0 + mag_sqr(mom).sqrt()));
            assert!((a.phi_ep - e).abs() < 1e-9 * (1.0 + e.abs()));
        };
        let exact = |s: Side, sf: Vec3| {
            let u = s.rho_u / s.rho;
            let (p, q) = (s.rho * s.r_psi, u.dot(sf));
            let e = s.rho * (s.e + 0.5 * mag_sqr(u));
            (s.rho * q, s.rho_u * q + sf * p, (e + p) * q)
        };
        let sf = Vec3::new(0.3, -0.4, 1.2);
        let size = mag_sqr(sf).sqrt();
        for v in [0.0, 60.0, -60.0, 900.0, -900.0] {
            let s = side(1.1, sf * (v / size) + Vec3::new(4.0, 3.0, 0.0), 1.0e5);
            let (m, mom, e) = exact(s, sf);
            near(&face_flux(FluxScheme::Hllc, sf, size, s, s), m, mom, e);
        }
        let fast = side(1.0, sf * (900.0 / size), 1.0e5);
        let other = side(0.7, sf * (800.0 / size), 0.8e5);
        let (m, mom, e) = exact(fast, sf);
        near(
            &face_flux(FluxScheme::Hllc, sf, size, fast, other),
            m,
            mom,
            e,
        );
        let (a, b) = (
            side(1.0, Vec3::new(20.0, -50.0, 90.0), 1.0e5),
            side(0.2, Vec3::new(-10.0, 5.0, 30.0), 0.2e5),
        );
        let there = face_flux(FluxScheme::Hllc, sf, size, a, b);
        let back = face_flux(FluxScheme::Hllc, sf * -1.0, size, b, a);
        near(&back, -there.phi, there.phi_up * -1.0, -there.phi_ep);
    }

    #[test]
    fn the_diffusion_rate_is_the_sum_of_the_faces_diffusivity_over_the_cell() {
        let (mesh, fv) = cube();
        let n = mesh.n_cells();
        let n_b = mesh.n_faces() - mesh.n_internal_faces();
        let rate = |mu: f64, alpha: f64| {
            diffusion_rate(
                &mesh,
                &fv,
                (&vec![2.0; n], &vec![Some(2.0); n_b]),
                (&vec![mu; n], &vec![Some(mu); n_b]),
                (&vec![alpha; n], &vec![Some(alpha); n_b]),
                1.4,
                true,
            )
        };
        let extremes = |r: Vec<f64>| {
            (
                r.iter().copied().fold(f64::INFINITY, f64::min),
                r.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            )
        };
        // Viscous: 4/3 · 4 / 2 = 8/3.
        let (low, high) = extremes(rate(4.0, 0.1));
        assert!((low - 54.0 * 8.0 / 3.0).abs() < 1e-9, "{low}");
        assert!((high - 81.0 * 8.0 / 3.0).abs() < 1e-9, "{high}");
        // Thermal: 1.4 · 10 / 2 = 7.
        let (low, high) = extremes(rate(4.0, 10.0));
        assert!((low - 54.0 * 7.0).abs() < 1e-9, "{low}");
        assert!((high - 81.0 * 7.0).abs() < 1e-9, "{high}");
    }

    #[test]
    fn an_energy_at_or_below_the_minimum_or_not_a_number_is_not_physical() {
        let minimum = (vec![-5.0, -5.0], vec![Some(-5.0), None]);
        assert!(energy_is_physical(
            &[1.0, -4.0],
            &[Some(0.0), Some(f64::NAN)],
            &minimum
        ));
        assert!(!energy_is_physical(&[1.0, -5.0], &[], &minimum));
        assert!(!energy_is_physical(&[1.0, f64::NAN], &[], &minimum));
        assert!(!energy_is_physical(&[], &[Some(-6.0), None], &minimum));
    }

    #[test]
    fn the_time_controls_in_force_are_those_of_the_last_file_reached() {
        let time = |max_co: f64| LocalTime {
            max_co,
            max_delta_t: 1.0,
            smoothing: 0.5,
        };
        let stepping = Stepping::Local {
            base: time(0.2),
            schedule: vec![(0.0, time(0.1)), (5000.0, time(0.3))],
        };
        // The step that starts at 4999 is the one before the file is swapped
        // at 5000, which the next one reads.
        assert_eq!(stepping.at(0.0), Some(time(0.1)));
        assert_eq!(stepping.at(4999.0), Some(time(0.1)));
        assert_eq!(stepping.at(5000.0), Some(time(0.3)));
        assert_eq!(Stepping::Euler.at(0.0), None);
        let plain = Stepping::Local {
            base: time(0.2),
            schedule: Vec::new(),
        };
        assert_eq!(plain.at(1.0e9), Some(time(0.2)));
    }
}
