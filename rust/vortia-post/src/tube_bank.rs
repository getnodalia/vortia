// SPDX-License-Identifier: MIT OR Apache-2.0
//! The heat transfer and the pressure drop across a bank of tubes, from one period of it: what the
//! correlations of heat exchangers give, measured in the results.
//!
//! The speed `U` is the mean one where the tubes leave the least room and the length their
//! diameter `D`. With the pressure drop of one row `Δp`, the heat into the fluid `q` per area of
//! tube and per `ρ c_p`, and `ΔT` how far the tubes are from the mixed temperature of the fluid (the
//! logarithmic mean over the period when they are at one temperature),
//!
//! `Eu = Δp / (ρU²/2)`,  `Nu = q D / (α ΔT)`.

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, FoamFile};
use vortia_mesh::{Patch, PatchKind};

use crate::case::{Case, FieldValues};
use crate::error::{PostError, Result};

/// One face of a tube.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TubePoint {
    /// Which row the tube is in, from 0.
    pub row: usize,
    /// From where the flow meets the tube, in degrees.
    pub angle: f64,
    /// The pressure against that at the first face, over `ρU²/2`.
    pub pressure: f64,
    /// The friction over `ρU²/2`, positive along the flow.
    pub friction: f64,
    /// The local Nusselt number.
    pub nusselt: Option<f64>,
}

/// What the tubes do to the temperature of the fluid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TubeBankHeat {
    pub prandtl: f64,
    /// The mixed temperature of the fluid that enters the period and of that which leaves it, in K.
    pub bulk: (f64, f64),
    /// The mean temperature of the tubes, in K.
    pub wall_temperature: f64,
    /// Whether they are all at that temperature.
    pub isothermal: bool,
    pub nusselt: f64,
}

/// One period of a bank of tubes with the flow along x.
#[derive(Debug, Clone, PartialEq)]
pub struct TubeBankReport {
    /// The tubes' diameter, in m.
    pub diameter: f64,
    /// Between the tubes of a row and between one row and the next, in m.
    pub pitches: (f64, f64),
    /// Whether each row is moved half a pitch from the one before.
    pub staggered: bool,
    /// The rows of one period.
    pub rows: usize,
    /// The mean speed ahead of the bank and that where the tubes leave the least room, in m/s.
    pub speeds: (f64, f64),
    pub reynolds: f64,
    /// The pressure drop of a row over `ρU²/2`.
    pub pressure_drop: f64,
    /// None when the case carries no temperature that goes on rising from period to period.
    pub heat: Option<TubeBankHeat>,
    /// The largest `y⁺` of the tubes.
    pub y_plus: f64,
    pub points: Vec<TubePoint>,
}

impl TubeBankReport {
    /// The pitches in diameters.
    pub fn pitch_ratios(&self) -> (f64, f64) {
        (
            self.pitches.0 / self.diameter,
            self.pitches.1 / self.diameter,
        )
    }

    /// Around the tubes, as a table.
    pub fn csv(&self) -> String {
        let mut out =
            String::from("row,angle_deg,pressure_coefficient,friction_coefficient,nusselt\n");
        for p in &self.points {
            let nusselt = p.nusselt.map_or_else(String::new, |n| n.to_string());
            out.push_str(&format!(
                "{},{},{},{},{nusselt}\n",
                p.row + 1,
                p.angle,
                p.pressure,
                p.friction
            ));
        }
        out
    }
}

/// A tube found in the mesh: half of it, cut by a symmetry plane.
struct Tube {
    /// The faces of the patch it is made of.
    faces: Vec<usize>,
    centre: Vec3,
    radius: f64,
    /// Whether it is at the lower side of the period.
    low: bool,
}

fn not_a_bank(why: impl std::fmt::Display) -> PostError {
    PostError::Invalid(format!("this is not one period of a bank of tubes: {why}"))
}

fn dictionary(path: std::path::PathBuf) -> Option<Dictionary> {
    FoamFile::open(path)
        .ok()
        .and_then(|f| f.dictionary().ok())
        .map(|(_, d)| d)
}

impl Case {
    /// The tubes of the bank this case is, by the shape of its mesh: one wall, two periodic sides
    /// and nothing else but symmetry planes and the sides of a 2D mesh.
    pub fn tube_bank_wall(&self) -> Option<&str> {
        let (mut wall, mut sides, mut planes) = (None, 0, 0);
        for patch in self.mesh().patches().iter().filter(|p| p.size > 0) {
            match patch.kind {
                PatchKind::Wall if wall.is_none() => wall = Some(patch.name.as_str()),
                PatchKind::Cyclic => sides += 1,
                PatchKind::Symmetry | PatchKind::SymmetryPlane => planes += 1,
                PatchKind::Empty => {}
                _ => return None,
            }
        }
        // A channel between two plates has the same sides, but its wall is flat.
        let round = |name: &str| {
            self.mesh()
                .patch(name)
                .is_some_and(|p| self.tubes(p).is_ok())
        };
        wall.filter(|w| sides == 2 && planes == 2 && round(w))
    }

    /// The half tubes of a wall between two symmetry planes across y, along x.
    fn tubes(&self, patch: &Patch) -> Result<Vec<Tube>> {
        let bounds = self.bounds();
        let (length, height) = (bounds.max.x - bounds.min.x, bounds.max.y - bounds.min.y);
        let near = 1.0e-6 * (length + height);
        let mut tubes = Vec::new();
        for low in [true, false] {
            // How far along x each face of this side reaches.
            let mut spans: Vec<(f64, f64, usize)> = patch
                .faces()
                .enumerate()
                .filter(|&(_, f)| {
                    let out = self.geometry().face_areas.get(f).map_or(0.0, |a| a.y);
                    (out < 0.0) == low
                })
                .map(|(k, f)| {
                    let (a, b) = self
                        .mesh()
                        .face_points(f)
                        .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.x), b.max(p.x)));
                    (a, b, k)
                })
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut groups: Vec<(f64, f64, Vec<usize>)> = Vec::new();
            for (a, b, k) in spans {
                match groups.last_mut() {
                    Some((_, end, faces)) if a <= *end + near => {
                        *end = end.max(b);
                        faces.push(k);
                    }
                    _ => groups.push((a, b, vec![k])),
                }
            }
            for (a, b, faces) in groups {
                let y = if low { bounds.min.y } else { bounds.max.y };
                tubes.push(Tube {
                    faces,
                    centre: Vec3::new(0.5 * (a + b), y, 0.0),
                    radius: 0.5 * (b - a),
                    low,
                });
            }
        }
        tubes.sort_by(|a, b| a.centre.x.total_cmp(&b.centre.x));
        let radius = tubes.first().map_or(0.0, |t| t.radius);
        for tube in &tubes {
            for &k in &tube.faces {
                for p in self.mesh().face_points(patch.start + k) {
                    let r = (p.x - tube.centre.x).hypot(p.y - tube.centre.y);
                    if (r - radius).abs() > 0.02 * radius {
                        return Err(not_a_bank(
                            "its walls are not half circles of one size with their centres on the symmetry planes",
                        ));
                    }
                }
            }
        }
        if tubes.is_empty() {
            return Err(not_a_bank("it has no walls"));
        }
        Ok(tubes)
    }

    /// Where the period starts along x, in the middle of its first side, and how long it is.
    fn period(&self) -> Result<(f64, f64)> {
        let mut middles = self
            .mesh()
            .patches()
            .iter()
            .filter(|p| p.kind == PatchKind::Cyclic && p.size > 0)
            .map(|p| {
                let centres = p
                    .faces()
                    .filter_map(|f| self.geometry().face_centres.get(f));
                centres.map(|c| c.x).sum::<f64>() / p.size as f64
            });
        match (middles.next(), middles.next(), middles.next()) {
            (Some(a), Some(b), None) if a != b => Ok((a.min(b), (b - a).abs())),
            _ => Err(not_a_bank("it needs two periodic sides across x")),
        }
    }

    /// The pressure gradient that drives the flow at `time`, over the density.
    fn driving_gradient(&self, time: &str) -> Option<f64> {
        std::fs::read_dir(self.path().join(time).join("uniform"))
            .ok()?
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with("Properties"))
            .find_map(|e| dictionary(e.path())?.scalar("gradient"))
            .filter(|g| g.is_finite())
    }

    /// The heat transfer and the pressure drop across the bank of tubes with `wall` as its tubes,
    /// at `time`.
    pub fn tube_bank(&self, time: &str, wall: &str) -> Result<TubeBankReport> {
        let patch = self
            .mesh()
            .patch(wall)
            .ok_or_else(|| PostError::Invalid(format!("no patch '{wall}'")))?;
        let tubes = self.tubes(patch)?;
        let rows = tubes.len();
        let sides = tubes.iter().map(|t| t.low);
        let staggered = sides.clone().zip(sides.skip(1)).all(|(a, b)| a != b) && rows > 1;
        if !staggered
            && tubes
                .iter()
                .any(|t| Some(t.low) != tubes.first().map(|t| t.low))
        {
            return Err(not_a_bank(
                "its rows are neither one behind the other nor staggered",
            ));
        }
        let bounds = self.bounds();
        let extent = bounds.max - bounds.min;
        let (start, period) = self.period()?;
        let (across, along) = (2.0 * extent.y, period / rows as f64);
        let diameter = 2.0 * tubes.first().map_or(0.0, |t| t.radius);

        let FieldValues::Vector(u) = self.field(time, "U")? else {
            return Err(PostError::Invalid("U must be a vector field".into()));
        };
        let flow = u
            .iter()
            .zip(&self.geometry().cell_volumes)
            .map(|(u, v)| u.x * v)
            .sum::<f64>()
            / period;
        let ahead = flow / (extent.y * extent.z);
        let mut room = across - diameter;
        if staggered {
            room = room.min(2.0 * (along.hypot(0.5 * across) - diameter));
        }
        let speed = ahead * across / room;
        if !(speed.is_finite() && speed > 0.0) {
            return Err(PostError::Invalid(
                "nothing flows along x through this bank".into(),
            ));
        }
        let report = self.wall(time, wall)?;
        if !report.kinematic {
            return Err(PostError::Invalid(
                "a bank of tubes is measured in an incompressible flow only".into(),
            ));
        }
        let nu = self.kinematic_viscosity()?;
        let gradient = self.driving_gradient(time).ok_or_else(|| {
            PostError::Invalid(format!(
                "{time}/uniform holds no pressure gradient: the flow must be driven by a meanVelocityForce"
            ))
        })?;
        let dynamic = 0.5 * speed * speed;

        // The heat, when the temperature goes on from period to period.
        let warming = dictionary(self.path().join("constant").join("periodicHeat"))
            .and_then(|d| d.scalar("bulkTemperature"));
        let mut heat = None;
        let mut local = vec![None; patch.size];
        if let (Some(bulk), Some(q)) = (warming, &report.heat_flux)
            && let FieldValues::Scalar(t) = self.patch_field(time, "T", wall)?
        {
            let (_, prandtl) = self.kinematic_fluid()?;
            let mean = |v: &[f64]| {
                v.iter().zip(&report.areas).map(|(v, a)| v * a).sum::<f64>() / report.area
            };
            let (flux, wall_temperature) = (mean(q), mean(&t));
            // Tubes at one temperature leave a share of how far the fluid is from them, which the
            // solver keeps. Their heat alone does not say it in a slow flow: some of it goes
            // upstream by conduction, against the flow.
            let kept = dictionary(self.path().join(time).join("uniform/periodicHeat"))
                .and_then(|d| d.scalar("ratio"))
                .filter(|r| *r > 0.0);
            let leaves = kept.map_or(bulk + flux * report.area / flow, |r| {
                wall_temperature - (wall_temperature - bulk) * r
            });
            let isothermal = t
                .iter()
                .all(|t| (t - wall_temperature).abs() <= 1.0e-3 * (wall_temperature - bulk).abs());
            let (first, last) = (wall_temperature - bulk, wall_temperature - leaves);
            let apart = if isothermal && first / last > 0.0 && (first / last - 1.0).abs() > 1.0e-9 {
                (first - last) / (first / last).ln()
            } else {
                0.5 * (first + last)
            };
            let scale = diameter * prandtl / nu;
            for tube in &tubes {
                // Every row is the same against the temperature of the fluid that reaches it.
                let share = (tube.centre.x - start) / period;
                let here = if isothermal && last / first > 0.0 {
                    wall_temperature - first * (last / first).powf(share)
                } else {
                    bulk + (leaves - bulk) * share
                };
                for &k in &tube.faces {
                    if let (Some(slot), Some(q), Some(t)) = (local.get_mut(k), q.get(k), t.get(k)) {
                        *slot = Some(q * scale / (t - here)).filter(|n| n.is_finite());
                    }
                }
            }
            heat = Some(TubeBankHeat {
                prandtl,
                bulk: (bulk, leaves),
                wall_temperature,
                isothermal,
                nusselt: flux * scale / apart,
            });
        }

        let pressure = match self.patch_field(time, "p", wall)? {
            FieldValues::Scalar(p) => p,
            FieldValues::Vector(_) => Vec::new(),
        };
        let centre = |k: usize| {
            let f = patch.start + k;
            self.geometry()
                .face_centres
                .get(f)
                .copied()
                .unwrap_or_default()
        };
        let mut points = Vec::with_capacity(patch.size);
        for (row, tube) in tubes.iter().enumerate() {
            let mut faces = tube.faces.clone();
            faces.sort_by(|&a, &b| centre(a).x.total_cmp(&centre(b).x));
            // The pressure of the solution repeats itself; the real one falls along the bank too.
            let real = |k: usize| {
                pressure
                    .get(k)
                    .map_or(f64::NAN, |p| p - gradient * centre(k).x)
            };
            let front = faces.first().map_or(f64::NAN, |&k| real(k));
            for k in faces {
                let at = centre(k) - tube.centre;
                let (x, y) = (at.x, at.y.abs());
                let angle = y.atan2(-x);
                // Along the wall, away from where the flow meets it.
                let up = if tube.low { 1.0 } else { -1.0 };
                let along = Vec3::new(angle.sin(), up * angle.cos(), 0.0);
                let stress = report.shear.get(k).map_or(0.0, |s| -s.dot(along));
                points.push(TubePoint {
                    row,
                    angle: angle.to_degrees(),
                    pressure: (real(k) - front) / dynamic,
                    friction: stress / dynamic,
                    nusselt: local.get(k).copied().flatten(),
                });
            }
        }
        Ok(TubeBankReport {
            diameter,
            pitches: (across, along),
            staggered,
            rows,
            speeds: (ahead, speed),
            reynolds: speed * diameter / nu,
            pressure_drop: gradient * along / dynamic,
            heat,
            y_plus: report.y_plus_range().map_or(f64::NAN, |(_, _, max)| max),
            points,
        })
    }
}
