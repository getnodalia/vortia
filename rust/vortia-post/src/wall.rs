//! What the flow does to a wall: shear stress, `y+`, the force on it and the
//! heat that passes through it.
//!
//! Definitions follow OpenFOAM's `wallShearStress`, `yPlus`, `forces` and
//! `wallHeatFlux` function objects as they come out for a wall-function
//! mesh: the stress is the effective viscosity times the velocity gradient
//! across the first cell, `nuEff × (U_wall − U_cell) / d` projected on the wall
//! (`d` the distance from the cell centre to the wall along its normal), so it
//! is negative for flow in the positive direction, as OpenFOAM reports it.

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, FoamFile, Value};

use crate::case::{Case, FieldValues};
use crate::error::{PostError, Result};

/// In J/(kmol·K).
const MOLAR_GAS_CONSTANT: f64 = 8_314.462_618;

/// What the wall's flow solver means by viscosity.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fluid {
    /// `nu` from `transportProperties`: stresses are per unit density. With a
    /// `Pr` there, a `T` is carried by the flow and its heat flux is per unit
    /// of `ρ Cp` (K m/s), with the `alphat` of the results; `prt`, the turbulent Prandtl number,
    /// is for results that have none.
    Kinematic { nu: f64, pr: Option<f64>, prt: f64 },
    /// A gas with a constant `Cp`, with `rho` from the fields.
    Gas { cp: f64, law: GasLaw },
}

/// The viscosity `μ` of a gas and its `κ/Cp`, as the solver takes them.
#[derive(Debug, Clone, Copy, PartialEq)]
enum GasLaw {
    /// `const`: `mu` and `Pr`.
    Constant { mu: f64, pr: f64 },
    /// `sutherland`: `As`, `Ts` and `κ/μCp` of the modified Eucken relation.
    Sutherland { a: f64, ts: f64, r_pr: f64 },
}

impl GasLaw {
    /// `μ` and `κ/Cp` at the temperature `t`; not a number where a law needs one and has none.
    fn at(self, t: f64) -> (f64, f64) {
        match self {
            Self::Constant { mu, pr } => (mu, mu / pr),
            Self::Sutherland { a, ts, r_pr } if t > 0.0 => {
                let mu = a * t.sqrt() / (1.0 + ts / t);
                (mu, mu * r_pr)
            }
            Self::Sutherland { .. } => (f64::NAN, f64::NAN),
        }
    }
}

/// A patch seen as a wall.
#[derive(Debug, Clone, PartialEq)]
pub struct WallReport {
    pub patch: String,
    /// Stresses and forces are per unit density (m²/s², m³/s²) rather than
    /// Pa and N: the solver is incompressible and its pressure is `p/ρ`.
    pub kinematic: bool,
    pub area: f64,
    /// The stress by the wall on the fluid on each face (OpenFOAM's
    /// `wallShearStress`).
    pub shear: Vec<Vec3>,
    /// `y u_τ / ν` on each face, `u_τ` from the stress above; `NaN` on a face
    /// with no first cell to measure.
    pub y_plus: Vec<f64>,
    /// Heat into the fluid per area (W/m²) on each face, positive when the
    /// wall is hotter than the fluid. For a gas with a temperature, and for an
    /// incompressible flow that carries one (`Pr` in `transportProperties`),
    /// where it is per unit of `ρ Cp` (K m/s, see `kinematic`).
    pub heat_flux: Option<Vec<f64>>,
    /// The area of each face, in face order.
    pub areas: Vec<f64>,
    /// `−∑ shear × area`: the viscous force the fluid puts on the wall.
    pub viscous_force: Vec3,
    /// `∑ p × area vector`: the pressure force on the wall; `None` without `p`.
    pub pressure_force: Option<Vec3>,
}

impl WallReport {
    /// The area-weighted mean stress.
    pub fn mean_shear(&self) -> Vec3 {
        if self.area > 0.0 {
            self.viscous_force * (-1.0 / self.area)
        } else {
            Vec3::default()
        }
    }

    /// Heat through the wall per second: `∑ q × area`, positive into the fluid.
    pub fn heat_rate(&self) -> Option<f64> {
        let q = self.heat_flux.as_ref()?;
        Some(q.iter().zip(&self.areas).map(|(q, a)| q * a).sum())
    }

    /// Smallest, mean (over faces) and largest `y+` of the faces that have one.
    pub fn y_plus_range(&self) -> Option<(f64, f64, f64)> {
        let v: Vec<f64> = self
            .y_plus
            .iter()
            .copied()
            .filter(|y| y.is_finite())
            .collect();
        let min = v.iter().copied().reduce(f64::min)?;
        let max = v.iter().copied().reduce(f64::max)?;
        Some((min, v.iter().sum::<f64>() / v.len() as f64, max))
    }
}

/// A number that is not negative, with or without its dimensions before it.
fn number(d: &Dictionary, key: &str) -> Option<f64> {
    d.values(key)
        .and_then(|v| v.last())
        .and_then(Value::as_scalar)
        .filter(|v| v.is_finite() && *v >= 0.0)
}

impl Case {
    /// Shear stress, `y+`, forces and heat flux on a patch at `time`.
    pub fn wall(&self, time: &str, patch_name: &str) -> Result<WallReport> {
        self.wall_of(time, patch_name, "")
    }

    /// [`Self::wall`] from the fields whose names end in `kind`, such as the `Mean` ones a run
    /// averages: those of `U`, `p` and `T`.
    pub(crate) fn wall_of(&self, time: &str, patch_name: &str, kind: &str) -> Result<WallReport> {
        let patch = self
            .mesh()
            .patch(patch_name)
            .ok_or_else(|| PostError::Invalid(format!("no patch '{patch_name}'")))?
            .clone();
        let fluid = self.fluid()?;
        let FieldValues::Vector(u_cells) = self.field(time, &format!("U{kind}"))? else {
            return Err(PostError::Invalid("U is not a vector field".into()));
        };
        let FieldValues::Vector(u_wall) =
            self.patch_field(time, &format!("U{kind}"), patch_name)?
        else {
            return Err(PostError::Invalid("U is not a vector field".into()));
        };
        let scalar = |name: &str| -> Result<Option<(Vec<f64>, Vec<f64>)>> {
            if self.field_names(time)?.iter().all(|n| n != name) {
                return Ok(None);
            }
            match (
                self.field(time, name)?,
                self.patch_field(time, name, patch_name)?,
            ) {
                (FieldValues::Scalar(c), FieldValues::Scalar(w)) => Ok(Some((c, w))),
                _ => Ok(None),
            }
        };
        let nut = scalar("nut")?;
        let alphat = scalar("alphat")?;
        let temperature = scalar(&format!("T{kind}"))?;
        let rho = scalar("rho")?;
        if matches!(fluid, Fluid::Gas { .. }) && rho.is_none() {
            return Err(PostError::Invalid(
                "a gas needs its density: the time has no 'rho'".into(),
            ));
        }
        let pressure = scalar(&format!("p{kind}"))?;

        let n = patch.size;
        let (mut shear, mut y_plus) = (Vec::with_capacity(n), Vec::with_capacity(n));
        let mut areas = Vec::with_capacity(n);
        let mut heat = Vec::with_capacity(n);
        let (mut area, mut viscous, mut pressure_force) = (0.0, Vec3::default(), Vec3::default());
        let turning = self.turning(time)?;
        let own = self.walls_that_turn(time)?;
        let own = own.iter().find(|(p, _)| p.name == patch.name);
        let turns = |cell: usize| {
            let zone = turning
                .iter()
                .find(|z| z.cells.binary_search(&cell).is_ok());
            zone.filter(|z| z.turns(&patch))
                .map(|z| z.turn)
                .or(own.map(|(_, t)| *t))
        };
        for (k, face) in patch.faces().enumerate() {
            let get = |v: &[Vec3]| v.get(k).copied();
            let (Some(&sf), Some(&fc), Some(&cell)) = (
                self.geometry().face_areas.get(face),
                self.geometry().face_centres.get(face),
                self.mesh().owner().get(face),
            ) else {
                return Err(PostError::Invalid("a wall face has no geometry".into()));
            };
            let (Some(&cc), Some(uc), Some(uw)) = (
                self.geometry().cell_centres.get(cell),
                u_cells.get(cell).copied(),
                get(&u_wall),
            ) else {
                return Err(PostError::Invalid("a wall face has no velocity".into()));
            };
            let magnitude = sf.norm();
            area += magnitude;
            areas.push(magnitude);
            if let Some((_, w)) = &pressure
                && let Some(p) = w.get(k)
            {
                pressure_force = pressure_force + sf * *p;
            }
            let normal = if magnitude > 0.0 {
                sf / magnitude
            } else {
                Vec3::default()
            };
            let d = (fc - cc).dot(normal);
            let at = |s: &Option<(Vec<f64>, Vec<f64>)>| -> (f64, f64) {
                s.as_ref().map_or((0.0, 0.0), |(c, w)| {
                    (
                        c.get(cell).copied().unwrap_or(0.0),
                        w.get(k).copied().unwrap_or(0.0),
                    )
                })
            };
            let (_, nut_w) = at(&nut);
            let (_, rho_w) = at(&rho);
            let (mu, alpha) = match fluid {
                Fluid::Gas { law, .. } => law.at(at(&temperature).1),
                Fluid::Kinematic { .. } => (0.0, 0.0),
            };
            let (nu_lam, scale) = match fluid {
                Fluid::Kinematic { nu, .. } => (nu, 1.0),
                Fluid::Gas { .. } if rho_w > 0.0 => (mu / rho_w, rho_w),
                Fluid::Gas { .. } => (f64::NAN, 0.0),
            };
            if d.is_nan() || d <= 0.0 || !nu_lam.is_finite() {
                shear.push(Vec3::default());
                y_plus.push(f64::NAN);
                heat.push(0.0);
                continue;
            }
            // A wall that turns carries what is by it along without friction: what counts is how
            // much faster the fluid goes than the wall would there.
            let jump = turns(cell).map_or(uw, |z| z.velocity(cc)) - uc;
            let tangential = jump - normal * jump.dot(normal);
            let nu_eff = nu_lam + nut_w;
            let tau = tangential * (nu_eff / d);
            // Per unit density; a gas multiplies by its density at the wall.
            let stress = tau * scale;
            viscous = viscous - stress * magnitude;
            y_plus.push(d * (tau.norm()).sqrt() / nu_lam);
            shear.push(stress);
            if let Fluid::Gas { cp, .. } = fluid {
                let (_, t_w) = at(&temperature);
                let (t_c, _) = at(&temperature);
                let (_, alphat_w) = at(&alphat);
                heat.push(cp * (alpha + alphat_w) * (t_w - t_c) / d);
            } else if let Fluid::Kinematic {
                nu,
                pr: Some(pr),
                prt,
            } = fluid
            {
                let (t_c, _) = at(&temperature);
                let (_, t_w) = at(&temperature);
                // The solver writes what it used at the wall; results without it are from before
                // the heat had a wall law of its own.
                let turbulent = if alphat.is_some() {
                    at(&alphat).1
                } else {
                    nut_w / prt
                };
                heat.push((nu / pr + turbulent) * (t_w - t_c) / d);
            } else {
                heat.push(0.0);
            }
        }
        let gas = matches!(fluid, Fluid::Gas { .. });
        let carries_heat = gas || matches!(fluid, Fluid::Kinematic { pr: Some(_), .. });
        Ok(WallReport {
            patch: patch.name,
            kinematic: !gas,
            area,
            areas,
            shear,
            y_plus,
            heat_flux: (carries_heat && temperature.is_some()).then_some(heat),
            viscous_force: viscous,
            pressure_force: pressure.is_some().then_some(pressure_force),
        })
    }

    /// The kinematic viscosity and the Prandtl number of an incompressible flow with heat.
    pub(crate) fn kinematic_fluid(&self) -> Result<(f64, f64)> {
        match self.fluid()? {
            Fluid::Kinematic {
                nu, pr: Some(pr), ..
            } if nu > 0.0 => Ok((nu, pr)),
            _ => Err(PostError::Invalid(
                "this needs an incompressible flow with a nu and a Pr in transportProperties"
                    .into(),
            )),
        }
    }

    /// Whether the flow is incompressible, its pressure over the density.
    pub(crate) fn is_kinematic(&self) -> Result<bool> {
        Ok(matches!(self.fluid()?, Fluid::Kinematic { .. }))
    }

    /// The kinematic viscosity of an incompressible flow.
    pub(crate) fn kinematic_viscosity(&self) -> Result<f64> {
        match self.fluid()? {
            Fluid::Kinematic { nu, .. } if nu > 0.0 => Ok(nu),
            _ => Err(PostError::Invalid(
                "this needs an incompressible flow with a nu in transportProperties".into(),
            )),
        }
    }

    /// One of the files of `constant`.
    fn properties(&self, name: &str) -> Option<Dictionary> {
        let file = FoamFile::open(self.path().join("constant").join(name)).ok()?;
        file.dictionary().ok().map(|(_, d)| d)
    }

    /// The properties of an incompressible fluid, with its viscosity.
    fn transport(&self) -> Option<(Dictionary, f64)> {
        // OpenFOAM 13 calls the first file by the second name.
        ["transportProperties", "physicalProperties"]
            .iter()
            .filter_map(|name| self.properties(name))
            .find_map(|d| number(&d, "nu").map(|nu| (d, nu)))
    }

    /// The viscosity of an incompressible fluid, and its density when the case says it: no solver
    /// needs it.
    pub(crate) fn incompressible(&self) -> Option<(f64, Option<f64>)> {
        let (d, nu) = self.transport()?;
        Some((nu, number(&d, "rho").filter(|rho| *rho > 0.0)))
    }

    /// The viscosity the case's solver uses, from `constant`.
    fn fluid(&self) -> Result<Fluid> {
        if let Some((d, nu)) = self.transport() {
            let pr = number(&d, "Pr").filter(|p| *p > 0.0);
            let prt = number(&d, "Prt").filter(|p| *p > 0.0).unwrap_or(0.85);
            return Ok(Fluid::Kinematic { nu, pr, prt });
        }
        if let Some(d) = self.properties("thermophysicalProperties")
            && let Some(m) = d.dict("mixture")
        {
            let transport = |key: &str| m.dict("transport").and_then(|t| number(t, key));
            let law = match (transport("mu"), transport("Pr").filter(|p| *p > 0.0)) {
                (Some(mu), Some(pr)) => Some(GasLaw::Constant { mu, pr }),
                _ => None,
            };
            let cp = m
                .dict("thermodynamics")
                .and_then(|t| number(t, "Cp"))
                .filter(|cp| *cp > 0.0);
            let weight = m
                .dict("specie")
                .and_then(|t| number(t, "molWeight"))
                .filter(|w| *w > 0.0);
            let law = law.or_else(|| {
                let r = MOLAR_GAS_CONSTANT / weight?;
                Some(GasLaw::Sutherland {
                    a: transport("As")?,
                    ts: transport("Ts")?,
                    r_pr: (1.32 * (cp? - r) + 1.77 * r) / cp?,
                })
            });
            if let (Some(law), Some(cp)) = (law, cp) {
                return Ok(Fluid::Gas { cp, law });
            }
        }
        Err(PostError::Invalid(
            "the viscosity is unknown: constant has no transportProperties 'nu' or \
             thermophysicalProperties mixture with mu, Pr and Cp"
                .into(),
        ))
    }
}
