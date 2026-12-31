//! What goes through each opening of a flow: how much, how warm and at what pressure.
//!
//! The mean temperature and the total pressure are weighted by the flow, as Fluent's
//! *mass-weighted average*: what a tank would hold after the stream filled it. The static pressure
//! is the plain mean over the opening.

use vortia_mesh::PatchKind;

use crate::case::{Case, FieldValues};
use crate::error::{PostError, Result};

/// An inlet or an outlet and what goes through it.
#[derive(Debug, Clone, PartialEq)]
pub struct OpeningFlow {
    pub name: String,
    /// In m².
    pub area: f64,
    /// What leaves through it: m³/s in an incompressible flow and kg/s in a gas, negative where it
    /// comes in.
    pub flux: f64,
    /// The mean speed across it, in m/s, positive on the way out.
    pub speed: f64,
    /// The mean static pressure, in Pa, or over the density (m²/s²) in an incompressible flow.
    pub pressure: f64,
    /// The mean of `p + U²/2`, in m²/s²: incompressible flows only.
    pub total_pressure: Option<f64>,
    pub temperature: Option<OpeningTemperature>,
}

/// The temperature of what goes through an opening, in K.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpeningTemperature {
    pub mean: f64,
    pub min: f64,
    pub max: f64,
    /// How far from the mean the stream is, as a standard deviation: 0 when it is well mixed.
    pub spread: f64,
}

/// Every opening of a flow at one time.
#[derive(Debug, Clone, PartialEq)]
pub struct OpeningsReport {
    pub time: String,
    /// Whether the pressures are over the density and the flows volumes.
    pub kinematic: bool,
    pub openings: Vec<OpeningFlow>,
    /// What leaves less what comes in, as a percentage of the larger.
    pub imbalance: f64,
}

impl OpeningsReport {
    /// The temperature the streams that come in have once mixed, in K, if nothing else heats or
    /// cools them.
    pub fn mixed_inflow(&self) -> Option<f64> {
        let (mut flow, mut heat) = (0.0, 0.0);
        for o in self.openings.iter().filter(|o| o.flux < 0.0) {
            flow += o.flux;
            heat += o.flux * o.temperature?.mean;
        }
        (flow < 0.0).then_some(heat / flow)
    }

    /// The mean temperature of all that leaves, in K.
    pub fn mean_outflow(&self) -> Option<f64> {
        let (mut flow, mut heat) = (0.0, 0.0);
        for o in self.openings.iter().filter(|o| o.flux > 0.0) {
            flow += o.flux;
            heat += o.flux * o.temperature?.mean;
        }
        (flow > 0.0).then_some(heat / flow)
    }

    /// One line for each opening, with a line of names above.
    pub fn csv(&self) -> String {
        let mut out = String::from(
            "opening,area,flux,speed,pressure,total_pressure,temperature_mean,temperature_min,temperature_max,temperature_spread\n",
        );
        for o in &self.openings {
            let t = o.temperature.map_or_else(
                || ",,,".to_owned(),
                |t| format!("{},{},{},{}", t.mean, t.min, t.max, t.spread),
            );
            out.push_str(&format!(
                "{},{},{},{},{},{},{t}\n",
                o.name.replace([',', '"', '\n'], "_"),
                o.area,
                o.flux,
                o.speed,
                o.pressure,
                o.total_pressure.map_or_else(String::new, |p| p.to_string()),
            ));
        }
        out
    }
}

impl Case {
    /// What goes through each inlet and outlet at `time`: every patch that is neither a wall nor
    /// a plane or a side of the mesh.
    pub fn openings(&self, time: &str) -> Result<OpeningsReport> {
        let phi = self.flux_field(time)?;
        let kinematic = self.is_kinematic()?;
        let heated = self.field_file(time, "T").is_ok();
        let mut openings = Vec::new();
        for patch in self.mesh().patches() {
            if patch.kind != PatchKind::Patch || patch.size == 0 {
                continue;
            }
            let through = Self::patch_flux_faces(&phi, patch)?;
            let scalar = |name: &str| match self.patch_field(time, name, &patch.name)? {
                FieldValues::Scalar(v) => Ok(v),
                FieldValues::Vector(_) => {
                    Err(PostError::Invalid(format!("{name} must be a scalar field")))
                }
            };
            let FieldValues::Vector(u) = self.patch_field(time, "U", &patch.name)? else {
                return Err(PostError::Invalid("U must be a vector field".into()));
            };
            let p = scalar("p")?;
            let (mut area, mut volume, mut push) = (0.0, 0.0, 0.0);
            for (f, (u, p)) in patch.faces().zip(u.iter().zip(&p)) {
                let s = self
                    .geometry()
                    .face_areas
                    .get(f)
                    .copied()
                    .unwrap_or_default();
                area += s.norm();
                volume += u.dot(s);
                push += p * s.norm();
            }
            let flux: f64 = through.iter().sum();
            // A mean over what goes through; over the area where nothing does.
            let weight: f64 = through.iter().map(|x| x.abs()).sum();
            let mean = |values: &mut dyn Iterator<Item = f64>| {
                if weight > 0.0 {
                    values.zip(&through).map(|(v, x)| v * x.abs()).sum::<f64>() / weight
                } else {
                    let (sum, n) = values.fold((0.0, 0.0), |(s, n), v| (s + v, n + 1.0));
                    sum / f64::max(n, 1.0)
                }
            };
            let temperature = if heated {
                let t = scalar("T")?;
                let average = mean(&mut t.iter().copied());
                let variance = mean(&mut t.iter().map(|t| (t - average).powi(2)));
                Some(OpeningTemperature {
                    mean: average,
                    min: t.iter().copied().fold(f64::INFINITY, f64::min),
                    max: t.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    spread: variance.max(0.0).sqrt(),
                })
            } else {
                None
            };
            openings.push(OpeningFlow {
                name: patch.name.clone(),
                area,
                flux,
                speed: volume / area,
                pressure: push / area,
                total_pressure: kinematic
                    .then(|| mean(&mut p.iter().zip(&u).map(|(p, u)| p + 0.5 * u.dot(*u)))),
                temperature,
            });
        }
        if openings.is_empty() {
            return Err(PostError::Invalid(
                "this case has no inlets or outlets: all its patches are walls, planes or sides"
                    .into(),
            ));
        }
        Ok(OpeningsReport {
            time: time.to_owned(),
            kinematic,
            openings,
            imbalance: self.mass_balance(time)?.percent(),
        })
    }
}
