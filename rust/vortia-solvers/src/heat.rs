// SPDX-License-Identifier: MIT OR Apache-2.0
//! Heat carried by an incompressible flow: the temperature `T` as a
//! scalar that the flow convects and diffuses,
//!
//! `∂T/∂t + ∇·(φ T) − ∇·(α_eff ∇T) = 0`,  `α_eff = ν/Pr + ν_t/Prt`.
//!
//! It is the energy equation of OpenFOAM's `buoyantBoussinesqSimpleFoam`
//! without the buoyancy: the temperature does not act on the flow. It is on
//! when the start time has a `T` and `constant/transportProperties` gives the
//! laminar Prandtl number `Pr` (the turbulent one, `Prt`, is 0.85 unless it
//! says otherwise). On a wall with a ν_t wall function the heat has a law of
//! its own, because the layer it crosses by conduction depends on the fluid:
//! see [`crate::wall_heat`].
//!
//! A wall whose `T` condition is `turbulentHeatFluxTemperature` with `heatSource flux` takes the
//! heat flux `q` (W/m², into the fluid); `transportProperties` then gives the fluid's `rhoCp`.
//! A turbulent run writes `alphat` with the temperature, so that the heat through its walls can be
//! read back.
//!
//! A wall whose `T` condition is `conjugate` is the face of a solid in `constant/solid`; the
//! solid's temperature is solved with the fluid's and written beside it ([`crate::conjugate`]).
//!
//! In a periodic flow `constant/periodicHeat` says that the temperature goes on changing from one
//! period to the next ([`crate::periodic_heat`]).

use vortia_fields::{Data, PatchField};
use vortia_foamfile::Dictionary;
use vortia_fv::{FvGeometry, Performance};
use vortia_mesh::PolyMesh;

use crate::case::{Case, read_dict};
use crate::conjugate::{Conjugate, has_solid};
use crate::error::{Result, SolverError};
use crate::marching::write_old;
use crate::periodic_heat::PeriodicHeat;
use crate::rans::{EquationSetup, InletSource, Kind, ModelField, Turbulence, solve, transport};

/// `[0 0 0 1 0 0 0]`.
const TEMPERATURE: [i32; 7] = [0, 0, 0, 1, 0, 0, 0];

/// The Prandtl number of the turbulent heat flux when `transportProperties`
/// has no `Prt`.
pub(crate) const DEFAULT_PRT: f64 = 0.85;

/// The temperature of a run and what it needs to be solved.
pub(crate) struct Heat {
    t: ModelField,
    setup: EquationSetup,
    nu: f64,
    pr: f64,
    prt: f64,
    /// The solid this temperature is tied to, when a wall is `conjugate`.
    solid: Option<Conjugate>,
    /// How it goes from one period to the next, when the flow is periodic and heated.
    periodic: Option<PeriodicHeat>,
    /// The time step under way, 0 in a steady run.
    step: f64,
}

/// A number of `transportProperties`, with or without its dimensions.
fn number(props: &Dictionary, key: &str) -> Option<f64> {
    props
        .values(key)
        .and_then(|v| v.last())
        .and_then(vortia_foamfile::Value::as_scalar)
}

/// A wall with a given heat flux: `heatSource flux` and `q`, in W/m². The flux is per area only,
/// not a power over the patch. `None`, unsupported, for anything else.
fn heat_flux(pf: &PatchField<f64>, rho_cp: f64) -> Option<Kind> {
    if pf.settings.word("heatSource") != Some("flux") {
        return None;
    }
    let q = Data::<f64>::parse(pf.settings.values("q")?, "q").ok()?;
    let flux = match q {
        Data::Uniform(v) => vec![v / rho_cp],
        Data::NonUniform(v) => v.iter().map(|v| v / rho_cp).collect(),
    };
    flux.iter()
        .all(|v| v.is_finite())
        .then_some(Kind::HeatFlux {
            flux,
            gradient: Vec::new(),
        })
}

impl Heat {
    /// The temperature, when the case has one to solve: a `T` in the start
    /// time and a `Pr` in `transportProperties`. `None` otherwise, so cases
    /// that carry a `T` for another reason are left alone.
    pub(crate) fn read(
        case: &Case,
        mesh: &PolyMesh,
        start: &std::path::Path,
        nu: f64,
        relax: impl Fn(&str) -> Option<f64>,
    ) -> Result<Option<Self>> {
        let props = read_dict(&case.constant_file("transportProperties"))?;
        let Some(pr) = number(&props, "Pr") else {
            return Ok(None);
        };
        if !(start.join("T").is_file() || start.join("T.gz").is_file()) {
            return Ok(None);
        }
        let prt = number(&props, "Prt").unwrap_or(DEFAULT_PRT);
        for (name, value) in [("Pr", pr), ("Prt", prt)] {
            if !(value.is_finite() && value > 0.0) {
                return Err(SolverError::Setup(format!(
                    "transportProperties: {name} must be positive"
                )));
            }
        }
        let rho_cp = number(&props, "rhoCp").filter(|r| r.is_finite() && *r > 0.0);
        let t = ModelField::read(mesh, start, "T", TEMPERATURE, |pf| match pf.kind.as_str() {
            "fixedValue" => Some(Kind::Fixed(Vec::new())),
            "zeroGradient" => Some(Kind::ZeroGradient),
            "inletOutlet" => Some(Kind::Mixed {
                source: InletSource::Value,
                ref_value: Vec::new(),
                fraction: Vec::new(),
            }),
            "turbulentHeatFluxTemperature" => heat_flux(pf, rho_cp.unwrap_or(1.0)),
            "conjugate" => Some(Kind::Coupled {
                ref_value: Vec::new(),
                fraction: Vec::new(),
            }),
            _ => None,
        })?;
        for (patch, kind) in mesh.patches().iter().zip(&t.kinds) {
            let Kind::HeatFlux { flux, .. } = kind else {
                continue;
            };
            if rho_cp.is_none() {
                return Err(SolverError::Setup(
                    "transportProperties needs rhoCp (the fluid's density times its specific heat, in J/m3K) for a wall with a heat flux"
                        .into(),
                ));
            }
            if flux.len() != 1 && flux.len() != patch.size {
                return Err(SolverError::Setup(format!(
                    "T: patch '{}' needs a 'q' of {} items",
                    patch.name, patch.size
                )));
            }
        }
        let mut setup = EquationSetup::read(case, "T", "alphaEff", relax("T"))?;
        let periodic = PeriodicHeat::read(case, mesh, start, &t, &mut setup)?;
        let coupled: Vec<usize> = t
            .kinds
            .iter()
            .enumerate()
            .filter(|(_, k)| matches!(k, Kind::Coupled { .. }))
            .map(|(i, _)| i)
            .collect();
        let solid = match (coupled.is_empty(), has_solid(case)) {
            (true, _) => None,
            (false, false) => {
                return Err(SolverError::Setup(
                    "T has a conjugate wall but the case has no constant/solid region".into(),
                ));
            }
            (false, true) => {
                let rho_cp = number(&props, "rhoCp").ok_or_else(|| {
                    SolverError::Setup(
                        "transportProperties needs rhoCp (the fluid's density times its specific heat, in J/m3K) to couple a solid"
                            .into(),
                    )
                })?;
                if !(rho_cp.is_finite() && rho_cp > 0.0) {
                    return Err(SolverError::Setup(
                        "transportProperties: rhoCp must be positive".into(),
                    ));
                }
                Some(Conjugate::read(case, mesh, start, &coupled, rho_cp)?)
            }
        };
        Ok(Some(Self {
            t,
            setup,
            nu,
            pr,
            prt,
            solid,
            periodic,
            step: 0.0,
        }))
    }

    /// Prepares a transient run, going on from the past in `start`.
    pub(crate) fn make_transient(
        &mut self,
        case: &Case,
        start: &std::path::Path,
        n_cells: usize,
    ) -> Result<()> {
        if self.solid.is_some() {
            return Err(SolverError::Setup(
                "a transient run does not couple a solid yet; remove the conjugate walls".into(),
            ));
        }
        if let Some(periodic) = &mut self.periodic {
            periodic.make_transient(start, &mut self.setup);
        }
        self.setup.make_transient(case, "T", start, n_cells)
    }

    /// Starts a time step of `dt` after one of `before`.
    pub(crate) fn begin_step(&mut self, dt: f64, before: Option<f64>) -> Result<()> {
        self.step = dt;
        self.setup.begin_step(&self.t.cells, dt, before)
    }

    /// `α_eff` on every face: from `ν + ν_t` there, and from the wall's own law on the walls
    /// that have one.
    fn alpha_eff(
        &self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        turbulence: Option<&Turbulence>,
    ) -> Vec<f64> {
        let Some(turbulence) = turbulence else {
            return vec![self.nu / self.pr; mesh.n_faces()];
        };
        let mut alpha = turbulence.nu_eff(mesh, fv).2;
        for a in &mut alpha {
            *a = (*a - self.nu).max(0.0) / self.prt + self.nu / self.pr;
        }
        let walls = turbulence.wall_heat(mesh, self.nu, (self.pr, self.prt));
        for (a, wall) in alpha.iter_mut().skip(mesh.n_internal_faces()).zip(walls) {
            if let Some(ratio) = wall {
                *a = self.nu * ratio;
            }
        }
        alpha
    }

    /// The temperature in the cells and on the boundary faces.
    pub(crate) fn everywhere(&self) -> (&[f64], &[Option<f64>]) {
        (&self.t.cells, &self.t.faces)
    }

    /// The bulk temperature where the flow enters the period, when it is periodic and heated.
    pub(crate) fn bulk(&self) -> Option<f64> {
        self.periodic.as_ref().map(PeriodicHeat::bulk_now)
    }

    /// The temperature on the boundary faces.
    pub(crate) fn on_boundary(&self) -> &[Option<f64>] {
        &self.t.faces
    }

    /// One solve of the temperature with the flux `phi` and the turbulence of
    /// the run, `None` when it is laminar.
    pub(crate) fn solve(
        &mut self,
        mesh: &PolyMesh,
        fv: &FvGeometry,
        phi: &[f64],
        turbulence: Option<&Turbulence>,
        log: &mut dyn FnMut(&str),
    ) -> Result<Vec<(String, Performance)>> {
        let gamma = self.alpha_eff(mesh, fv, turbulence);
        let delta = self.setup.wall_delta(fv);
        if let Some(solid) = &self.solid {
            solid.apply_to_fluid(mesh, &mut self.t, &gamma, delta);
        }
        for (patch, kind) in mesh.patches().iter().zip(&mut self.t.kinds) {
            if let Kind::HeatFlux { flux, gradient } = kind {
                *gradient = patch
                    .faces()
                    .enumerate()
                    .map(|(i, f)| {
                        // One value for the whole patch, or one per face.
                        let q = flux.get(i).or(flux.first()).copied().unwrap_or(0.0);
                        let alpha = gamma.get(f).copied().unwrap_or(0.0);
                        if alpha > 0.0 { q / alpha } else { 0.0 }
                    })
                    .collect();
            }
        }
        if let Some(periodic) = &mut self.periodic {
            let flow = (phi, &gamma[..]);
            let Some(eqn) = periodic.equation((mesh, fv), &self.t, &self.setup, flow)? else {
                return Ok(Vec::new());
            };
            let perf = solve(mesh, eqn, &mut self.t, &self.setup, &[], "T", log)?;
            self.t.follow_heat_flux(mesh, delta);
            let flow = (phi, &gamma[..], delta);
            if let Some(moved) = periodic.settle((mesh, fv), &mut self.t, flow, self.step, log)? {
                self.setup.change_past(|t| moved.on(t));
            }
            return Ok(vec![perf]);
        }
        let mut eqn = transport(mesh, fv, &self.t, &self.setup, phi, &gamma)?;
        self.setup.add_ddt(&mut eqn, fv);
        let mut solves = vec![solve(mesh, eqn, &mut self.t, &self.setup, &[], "T", log)?];
        self.t.follow_heat_flux(mesh, delta);
        if let Some(solid) = self.solid.as_mut() {
            let perf = solid.solve_solid(mesh, &self.t, &gamma, delta)?;
            log(&Conjugate::log_line(&perf));
            let (from_fluid, into_solid) = solid.balance(mesh, fv, &self.t, &gamma, delta);
            log(&format!(
                "conjugate: {from_fluid:.6e} W leave the fluid, {into_solid:.6e} W enter the solid, hottest solid cell {:.4} K\n",
                solid.peak()
            ));
            solves.push(perf);
        }
        Ok(solves)
    }

    /// Writes `T` into `dir/time`, and `alphat` when the flow is turbulent.
    pub(crate) fn write(
        &self,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        turbulence: Option<&Turbulence>,
        dir: &std::path::Path,
        time: &str,
    ) -> Result<()> {
        if let Some(turbulence) = turbulence {
            let alpha = self.alpha_eff(mesh, fv, Some(turbulence));
            turbulence
                .alphat(mesh, self.prt, self.nu / self.pr, &alpha)
                .write(dir, time)?;
        }
        let mut out = self.t.to_write(mesh);
        if let Some(old) = self.setup.to_keep() {
            write_old(dir, time, &out, old)?;
        }
        out.drop_zero_gradient_values();
        out.write(dir, time)?;
        if let Some(solid) = &self.solid {
            solid.write(dir, time)?;
        }
        if let Some(periodic) = &self.periodic {
            periodic.write(dir, time)?;
        }
        Ok(())
    }
}
