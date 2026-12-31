// SPDX-License-Identifier: MIT OR Apache-2.0
//! The heat transfer and the friction along a straight duct, section by section: what a textbook
//! correlation gives, measured in the results.
//!
//! At each section the mean speed `U` is the mean over the area, and the temperature of the fluid
//! `T_b` the one it would have if it were mixed there, `∫ u T dA / ∫ u dA`. With the wall's
//! temperature `T_w`, its heat flux `q` and its stress `τ`,
//!
//! `Nu = (q/ρc_p) D / (α (T_w − T_b))`,  `f = 8 (τ/ρ) / U²` (Darcy's),  `D = 4A/P`.

use vortia_mesh::PatchKind;

use crate::case::{Case, FieldValues};
use crate::error::{PostError, Result};

/// One section of the duct.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DuctStation {
    /// Where it is along the duct, in m.
    pub x: f64,
    /// The mean speed along the duct, in m/s.
    pub speed: f64,
    /// The mixed temperature of the fluid, in K.
    pub bulk_temperature: f64,
    /// The mean temperature of the wall, in K.
    pub wall_temperature: f64,
    /// Heat into the fluid per area and per unit of `ρ c_p`, in K m/s.
    pub heat_flux: f64,
    /// The Nusselt number on the hydraulic diameter; not finite where the wall and the fluid are
    /// at the same temperature.
    pub nusselt: f64,
    /// Darcy's friction factor.
    pub friction: f64,
}

/// A duct along x, section by section.
#[derive(Debug, Clone, PartialEq)]
pub struct DuctReport {
    pub stations: Vec<DuctStation>,
    /// Four times the section over its wetted perimeter, in m.
    pub hydraulic_diameter: f64,
    pub reynolds: f64,
    pub prandtl: f64,
    /// Whether the mesh is a wedge, so the duct is round.
    pub round: bool,
    /// The largest `y⁺` of the wall.
    pub y_plus: f64,
}

/// How far along the duct the developed values are read: what leaves is not free of the outlet.
const DEVELOPED: f64 = 0.9;
/// Where the values are compared with those to say whether they have settled.
const BEFORE: f64 = 0.7;

impl DuctReport {
    fn at(&self, share: f64) -> Option<&DuctStation> {
        let (first, last) = (self.stations.first()?.x, self.stations.last()?.x);
        let x = first + share * (last - first);
        self.stations
            .iter()
            .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
    }

    /// The section the developed values are read at.
    pub fn developed(&self) -> Option<&DuctStation> {
        self.at(DEVELOPED)
    }

    /// How much the Nusselt number and the friction still change towards that section, as a share
    /// of their values there.
    pub fn still_changing(&self) -> Option<(f64, f64)> {
        let (before, end) = (self.at(BEFORE)?, self.developed()?);
        Some((
            before.nusselt / end.nusselt - 1.0,
            before.friction / end.friction - 1.0,
        ))
    }

    /// Whether the wall is at one temperature all along: within a hundredth of how far it is from
    /// the fluid that comes in.
    pub fn wall_is_isothermal(&self) -> bool {
        let t = self.stations.iter().map(|s| s.wall_temperature);
        let (low, high) = t.fold((f64::MAX, f64::MIN), |(l, h), t| (l.min(t), h.max(t)));
        self.stations
            .first()
            .is_some_and(|s| high - low <= 0.01 * (s.wall_temperature - s.bulk_temperature).abs())
    }

    /// Whether the first cells of a turbulent duct are too large to reach the layer at the wall and
    /// too small for wall functions, so that the heat and the friction read low. It goes by the
    /// largest `y⁺`, at the inlet, which is half as large again as further down.
    pub fn is_between_wall_treatments(&self) -> bool {
        self.reynolds >= 2300.0 && (8.5..30.0).contains(&self.y_plus)
    }

    /// The stations as a table.
    pub fn csv(&self) -> String {
        let mut out = String::from(
            "x_m,speed_m_s,bulk_temperature_K,wall_temperature_K,heat_flux_over_rho_cp_K_m_s,nusselt,darcy_friction\n",
        );
        for s in &self.stations {
            out.push_str(&format!(
                "{},{},{},{},{},{},{}\n",
                s.x,
                s.speed,
                s.bulk_temperature,
                s.wall_temperature,
                s.heat_flux,
                s.nusselt,
                s.friction
            ));
        }
        out
    }
}

/// The sums over one slice of the mesh.
#[derive(Default, Clone, Copy)]
struct Slice {
    x: f64,
    volume: f64,
    flow: f64,
    heat: f64,
    wall_area: f64,
    wall_temperature: f64,
    heat_flux: f64,
    stress: f64,
}

impl Case {
    /// The wall of the duct this case is, by the shape of its mesh: one wall, an inlet and an
    /// outlet, and nothing else but symmetry planes and the sides of a 2D mesh.
    pub fn duct_wall(&self) -> Option<&str> {
        let (mut wall, mut ends) = (None, 0);
        for patch in self.mesh().patches().iter().filter(|p| p.size > 0) {
            match patch.kind {
                PatchKind::Wall if wall.is_none() => wall = Some(patch.name.as_str()),
                PatchKind::Patch => ends += 1,
                PatchKind::Empty
                | PatchKind::Wedge
                | PatchKind::Symmetry
                | PatchKind::SymmetryPlane => {}
                _ => return None,
            }
        }
        wall.filter(|_| ends == 2)
    }

    /// The heat transfer and friction along a duct that runs along x with `wall` as its wall, at
    /// `time`. The mesh must be made of slices across x, as an extruded one is.
    pub fn duct(&self, time: &str, wall: &str) -> Result<DuctReport> {
        let report = self.wall(time, wall)?;
        let (nu, prandtl) = self.kinematic_fluid()?;
        let q = report.heat_flux.as_ref().ok_or_else(|| {
            PostError::Invalid(
                "the flow carries no temperature: it needs a T and a Pr in transportProperties"
                    .into(),
            )
        })?;
        let (FieldValues::Vector(u), FieldValues::Scalar(t), FieldValues::Scalar(t_wall)) = (
            self.field(time, "U")?,
            self.field(time, "T")?,
            self.patch_field(time, "T", wall)?,
        ) else {
            return Err(PostError::Invalid(
                "U must be a vector field and T a scalar one".into(),
            ));
        };
        let patch = self
            .mesh()
            .patch(wall)
            .ok_or_else(|| PostError::Invalid(format!("no patch '{wall}'")))?;

        let mut faces: Vec<(f64, usize, usize)> = patch
            .faces()
            .enumerate()
            .filter_map(|(k, f)| Some((self.geometry().face_centres.get(f)?.x, k, f)))
            .collect();
        faces.sort_by(|a, b| a.0.total_cmp(&b.0));
        let bounds = self.bounds();
        let length = bounds.max.x - bounds.min.x;
        // Slices are told apart by a millionth of the duct.
        let same = 1.0e-6 * length;
        let mut slices: Vec<Slice> = Vec::new();
        for &(x, k, _) in &faces {
            if slices.last().is_none_or(|s| x - s.x > same) {
                slices.push(Slice {
                    x,
                    ..Slice::default()
                });
            }
            let area = report.areas.get(k).copied().unwrap_or(0.0);
            if let Some(s) = slices.last_mut() {
                s.wall_area += area;
                s.wall_temperature += area * t_wall.get(k).copied().unwrap_or(0.0);
                s.heat_flux += area * q.get(k).copied().unwrap_or(0.0);
                s.stress -= area * report.shear.get(k).map_or(0.0, |s| s.x);
            }
        }
        if slices.len() < 3 {
            return Err(PostError::Invalid(format!(
                "the wall '{wall}' has fewer than 3 rows of faces along x: the duct must run along x"
            )));
        }
        for (c, (centre, &volume)) in self
            .geometry()
            .cell_centres
            .iter()
            .zip(&self.geometry().cell_volumes)
            .enumerate()
        {
            let next = slices.partition_point(|s| s.x < centre.x - same);
            let slice = slices
                .get_mut(next)
                .filter(|s| (s.x - centre.x).abs() <= same)
                .ok_or_else(|| {
                    PostError::Invalid(format!(
                        "the cell at x = {} has no wall face at the same x: the mesh must be made of slices across the duct",
                        centre.x
                    ))
                })?;
            let along = u.get(c).map_or(0.0, |u| u.x);
            slice.volume += volume;
            slice.flow += along * volume;
            slice.heat += along * volume * t.get(c).copied().unwrap_or(0.0);
        }
        let (volume, area) = slices
            .iter()
            .fold((0.0, 0.0), |(v, a), s| (v + s.volume, a + s.wall_area));
        let diameter = 4.0 * volume / area;
        let speed = slices.iter().map(|s| s.flow).sum::<f64>() / volume;
        if !(diameter.is_finite() && diameter > 0.0 && speed.is_finite() && speed != 0.0) {
            return Err(PostError::Invalid(
                "nothing flows along x in this duct".into(),
            ));
        }
        let stations = slices
            .iter()
            .map(|s| {
                let speed = s.flow / s.volume;
                let bulk = s.heat / s.flow;
                let wall = s.wall_temperature / s.wall_area;
                let flux = s.heat_flux / s.wall_area;
                DuctStation {
                    x: s.x,
                    speed,
                    bulk_temperature: bulk,
                    wall_temperature: wall,
                    heat_flux: flux,
                    nusselt: flux * diameter * prandtl / (nu * (wall - bulk)),
                    friction: 8.0 * s.stress / s.wall_area / (speed * speed.abs()),
                }
            })
            .collect();
        Ok(DuctReport {
            stations,
            hydraulic_diameter: diameter,
            reynolds: speed.abs() * diameter / nu,
            prandtl,
            round: self
                .mesh()
                .patches()
                .iter()
                .any(|p| p.kind == PatchKind::Wedge),
            y_plus: report.y_plus_range().map_or(f64::NAN, |(_, _, max)| max),
        })
    }
}
