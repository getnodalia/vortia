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
//!
//! In a bank that was followed in time and averaged as it went (`fieldAverage`) all of them are
//! means over that time.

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
    pub read: TubeBankRead,
}

/// The Reynolds number from which a bank in line comes out low even when it is followed in time.
/// With pitches of two diameters it holds at 3e4, and at 1e5 the heat is a third and the pressure
/// drop almost a half below what is measured, whatever the cells.
pub const IN_LINE_IN_TIME: f64 = 5.0e4;

impl TubeBankReport {
    /// Whether it was followed in time and still comes out low.
    pub fn is_beyond_what_time_mends(&self) -> bool {
        !self.staggered && self.read != TubeBankRead::Steady && self.reynolds > IN_LINE_IN_TIME
    }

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

/// What the results of a bank of tubes are read from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TubeBankRead {
    /// A flow that was looked for as a steady one.
    Steady,
    /// One moment of a flow that changes with time.
    Moment,
    /// The mean over this many seconds of a flow that changes with time.
    Mean(f64),
}

/// A tube found in the mesh, or the part of one that is in the period.
struct Tube {
    /// The faces of the patch it is made of.
    faces: Vec<usize>,
    centre: Vec3,
    radius: f64,
}

/// The circle through `points`, by least squares: `x² + y² = 2ax + 2by + c`.
fn circle(points: &[(f64, f64)]) -> Option<((f64, f64), f64)> {
    let n = points.len() as f64;
    let mean = |f: &dyn Fn(f64, f64) -> f64| points.iter().map(|&(x, y)| f(x, y)).sum::<f64>() / n;
    let (mx, my) = (mean(&|x, _| x), mean(&|_, y| y));
    let about = |f: &dyn Fn(f64, f64) -> f64| mean(&|x, y| f(x - mx, y - my));
    let (xx, xy, yy) = (
        about(&|x, _| x * x),
        about(&|x, y| x * y),
        about(&|_, y| y * y),
    );
    let along_x = 0.5 * about(&|x, y| x * (x * x + y * y));
    let along_y = 0.5 * about(&|x, y| y * (x * x + y * y));
    let det = xx * yy - xy * xy;
    if det <= 1.0e-9 * (xx + yy).powi(2) {
        return None;
    }
    let (a, b) = (
        (along_x * yy - along_y * xy) / det,
        (along_y * xx - along_x * xy) / det,
    );
    let radius = (a * a + b * b + xx + yy).sqrt();
    radius.is_finite().then_some(((mx + a, my + b), radius))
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
    /// The tubes of the bank this case is, by the shape of its mesh: one wall, two periodic sides,
    /// two symmetry planes or two more periodic ones, and nothing else but the sides of a 2D mesh.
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
        wall.filter(|w| matches!((sides, planes), (2, 2) | (4, 0)) && round(w))
    }

    /// The tubes a wall is made of, along x.
    fn tubes(&self, patch: &Patch) -> Result<Vec<Tube>> {
        // Faces that share a point are of one tube.
        let mut groups: Vec<usize> = (0..patch.size).collect();
        fn root(groups: &mut [usize], mut i: usize) -> usize {
            while let Some(&up) = groups.get(i).filter(|&&up| up != i) {
                i = up;
            }
            i
        }
        let mut seen = std::collections::HashMap::new();
        for (k, face) in patch.faces().enumerate() {
            for &point in self.mesh().face(face) {
                let other = *seen.entry(point).or_insert(k);
                let (a, b) = (root(&mut groups, k), root(&mut groups, other));
                if let Some(slot) = groups.get_mut(a.max(b)) {
                    *slot = a.min(b);
                }
            }
        }
        let mut pieces: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for k in 0..patch.size {
            pieces.entry(root(&mut groups, k)).or_default().push(k);
        }
        let round = || {
            not_a_bank(
                "its walls are not circles, or halves of them, of one size and across the flow",
            )
        };
        let mut tubes = Vec::new();
        for faces in pieces.into_values() {
            let points: Vec<(f64, f64)> = faces
                .iter()
                .flat_map(|k| self.mesh().face_points(patch.start + k))
                .map(|p| (p.x, p.y))
                .collect();
            let ((x, y), radius) = circle(&points).ok_or_else(round)?;
            let same = tubes.first().map_or(radius, |t: &Tube| t.radius);
            let on = |&(a, b): &(f64, f64)| ((a - x).hypot(b - y) - radius).abs() <= 0.02 * radius;
            if (radius - same).abs() > 0.02 * same || !points.iter().all(on) {
                return Err(round());
            }
            tubes.push(Tube {
                faces,
                centre: Vec3::new(x, y, 0.0),
                radius,
            });
        }
        if tubes.is_empty() {
            return Err(not_a_bank("it has no walls"));
        }
        tubes.sort_by(|a, b| a.centre.x.total_cmp(&b.centre.x));
        Ok(tubes)
    }

    /// Where the period starts along x, in the middle of its first side, and how long it is.
    fn period(&self) -> Result<(f64, f64)> {
        let mut middles = Vec::new();
        for p in self.mesh().patches() {
            if p.kind != PatchKind::Cyclic || p.size == 0 {
                continue;
            }
            let areas = p.faces().filter_map(|f| self.geometry().face_areas.get(f));
            let (across_x, across_y) = areas.fold((0.0, 0.0), |(x, y), a| (x + a.x, y + a.y));
            if across_x.abs() > across_y.abs() {
                let centres = p
                    .faces()
                    .filter_map(|f| self.geometry().face_centres.get(f));
                middles.push(centres.map(|c| c.x).sum::<f64>() / p.size as f64);
            }
        }
        match middles[..] {
            [a, b] if a != b => Ok((a.min(b), (b - a).abs())),
            _ => Err(not_a_bank("it needs two periodic sides across x")),
        }
    }

    /// What the averages of `time` keep, when it has any of the flow.
    fn averages(&self, time: &str) -> Option<Dictionary> {
        let kept = dictionary(self.path().join(time).join("uniform/fieldAverage"))?;
        let (name, _) = kept.entries().next()?;
        let has = self.field_names(time).ok()?;
        ["UMean", "pMean"]
            .iter()
            .all(|n| has.iter().any(|h| h == n))
            .then(|| kept.dict(name).cloned())?
    }

    /// Whether the case looks for a flow that does not change with time.
    fn is_steady(&self) -> bool {
        dictionary(self.path().join("system/fvSchemes"))
            .and_then(|d| Some(d.dict("ddtSchemes")?.word("default")? == "steadyState"))
            .unwrap_or(false)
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
        let averages = self.averages(time);
        let read = match averages.as_ref().and_then(|d| d.scalar("totalTime")) {
            Some(time) => TubeBankRead::Mean(time),
            None if self.is_steady() => TubeBankRead::Steady,
            None => TubeBankRead::Moment,
        };
        let kind = if averages.is_some() { "Mean" } else { "" };
        let bounds = self.bounds();
        let extent = bounds.max - bounds.min;
        let (start, period) = self.period()?;
        let whole = self
            .mesh()
            .patches()
            .iter()
            .filter(|p| p.kind == PatchKind::Cyclic && p.size > 0)
            .count()
            == 4;
        // From one tube of a row to the next.
        let across = if whole { extent.y } else { 2.0 * extent.y };
        let diameter = 2.0 * tubes.first().map_or(0.0, |t| t.radius);
        // The parts of tubes that make each row: the two halves of one that the period cuts are
        // the same tube.
        let mut parts: Vec<Vec<&Tube>> = Vec::new();
        for tube in &tubes {
            match parts.last_mut() {
                Some(row)
                    if row.first().is_some_and(|t| {
                        (t.centre.x - tube.centre.x).abs() < 1.0e-3 * diameter
                    }) =>
                {
                    row.push(tube);
                }
                _ => parts.push(vec![tube]),
            }
        }
        let rows = parts.len();
        // How far each row is moved from the first, in pitches: 0 or a half.
        let first = tubes.first().map_or(0.0, |t| t.centre.y);
        let mut moved = Vec::with_capacity(rows);
        for row in &parts {
            let mut offs = row
                .iter()
                .map(|t| (2.0 * (t.centre.y - first) / across).rem_euclid(2.0))
                .map(|off| if off > 1.5 { off - 2.0 } else { off });
            let off = offs.next().unwrap_or(0.0);
            let straight = off.abs() < 1.0e-3 || (off - 1.0).abs() < 1.0e-3;
            if !straight || offs.any(|o| (o - off).abs() > 1.0e-3) {
                return Err(not_a_bank(
                    "its rows are neither one behind the other nor staggered",
                ));
            }
            moved.push(off > 0.5);
        }
        let staggered = rows > 1 && moved.windows(2).all(|w| w.first() != w.last());
        if !staggered && moved.iter().any(|&m| m) {
            return Err(not_a_bank(
                "its rows are neither one behind the other nor staggered",
            ));
        }
        let along = period / rows as f64;

        let FieldValues::Vector(u) = self.field(time, &format!("U{kind}"))? else {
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
        let report = self.wall_of(time, wall, kind)?;
        if !report.kinematic {
            return Err(PostError::Invalid(
                "a bank of tubes is measured in an incompressible flow only".into(),
            ));
        }
        let nu = self.kinematic_viscosity()?;
        let mean_of = |key: &str| averages.as_ref().and_then(|d| d.scalar(key));
        let gradient = mean_of("gradient").or_else(|| self.driving_gradient(time));
        let gradient = gradient.ok_or_else(|| {
            PostError::Invalid(format!(
                "{time}/uniform holds no pressure gradient: the flow must be driven by a meanVelocityForce"
            ))
        })?;
        let dynamic = 0.5 * speed * speed;

        // The heat, when the temperature goes on from period to period.
        let warming = dictionary(self.path().join("constant").join("periodicHeat"))
            .and_then(|d| d.scalar("bulkTemperature"))
            .map(|bulk| mean_of("bulkTemperature").unwrap_or(bulk));
        let mut heat = None;
        let mut local = vec![None; patch.size];
        if let (Some(bulk), Some(q)) = (warming, &report.heat_flux)
            && let FieldValues::Scalar(t) = self.patch_field(time, &format!("T{kind}"), wall)?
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

        let pressure = match self.patch_field(time, &format!("p{kind}"), wall)? {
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
        // The pressure of the solution repeats itself; the real one falls along the bank too.
        let real = |k: usize| {
            pressure
                .get(k)
                .map_or(f64::NAN, |p| p - gradient * centre(k).x)
        };
        let mut points: Vec<TubePoint> = Vec::with_capacity(patch.size);
        for (row, parts) in parts.iter().enumerate() {
            let mut around: Vec<(TubePoint, f64)> = Vec::new();
            for tube in parts {
                for &k in &tube.faces {
                    let at = centre(k) - tube.centre;
                    let angle = at.y.abs().atan2(-at.x);
                    // Along the wall, away from where the flow meets it.
                    let along = Vec3::new(angle.sin(), at.y.signum() * angle.cos(), 0.0);
                    let stress = report.shear.get(k).map_or(0.0, |s| -s.dot(along));
                    let point = TubePoint {
                        row,
                        angle: angle.to_degrees(),
                        pressure: real(k) / dynamic,
                        friction: stress / dynamic,
                        nusselt: local.get(k).copied().flatten(),
                    };
                    around.push((point, 1.0));
                }
            }
            around.sort_by(|a, b| a.0.angle.total_cmp(&b.0.angle));
            // The two sides of a whole tube are as good as each other.
            around.dedup_by(|b, a| {
                let same = (a.0.angle - b.0.angle).abs() < 1.0e-3;
                if same {
                    let (n, of) = (a.1, a.1 + b.1);
                    let mean = |a: f64, b: f64| (a * n + b) / of;
                    a.0.pressure = mean(a.0.pressure, b.0.pressure);
                    a.0.friction = mean(a.0.friction, b.0.friction);
                    a.0.nusselt = a.0.nusselt.zip(b.0.nusselt).map(|(a, b)| mean(a, b));
                    a.1 = of;
                }
                same
            });
            let front = around.first().map_or(f64::NAN, |(p, _)| p.pressure);
            points.extend(around.into_iter().map(|(p, _)| TubePoint {
                pressure: p.pressure - front,
                ..p
            }));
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
            read,
        })
    }
}
