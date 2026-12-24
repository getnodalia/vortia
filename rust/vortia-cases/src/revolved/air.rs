//! The air around a drawn nozzle: the jet leaves into a box that starts at the exit's plane, as the
//! outside of the nozzle is not drawn. The box is open on every side and holds still gas at the
//! back pressure and temperature.

use vortia_foamfile::RawPolyMesh;
use vortia_mesh::fluent_setup::{Gas, Setup, Viscous, Wall as ZoneWall, Zone};
use vortia_mesh::tri2d::{Region, Segment};

use super::{Physics, Revolved, Wall, cell_centres, mach_of_pressure};
use crate::error::{CaseError, Result};
use crate::files::File;
use crate::fluent::{self, FluentOptions, Start};
use crate::revolved::{QuasiOneD, area_ratio};
use crate::size;

/// How fast the cells grow away from the lip.
pub(super) const GROWTH: f64 = 0.1;
/// Triangles across the radius of the throat, at least.
const ACROSS_THROAT: f64 = 12.0;
/// The turbulent over the laminar viscosity of the gas that comes in.
const VISCOSITY_RATIO: f64 = 10.0;
const FAR_FIELD: &str = "farfield";

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(CaseError::Invalid(message.into()))
}

type P = [f64; 2];

fn distance(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The straight line from `a` to `b` in pieces whose cells grow from `fine`, at `a`, to `coarse`.
fn growing(a: P, b: P, fine: f64, coarse: f64, patch: &str) -> Vec<Segment> {
    let length = distance(a, b);
    let mut pieces = Vec::new();
    let (mut at, mut from) = (0.0, a);
    while at < length {
        let cell = (fine + GROWTH * at).min(coarse);
        // A few cells of the same size, or all that is left.
        let next = at + 4.0 * cell;
        let end = if cell >= coarse || length - next < 2.0 * cell {
            length
        } else {
            next
        };
        let f = end / length;
        let to = if end >= length {
            b
        } else {
            [a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1])]
        };
        pieces.push(Segment {
            points: vec![from, to],
            patch: patch.to_owned(),
            kind: "patch".to_owned(),
            size: Some(cell),
        });
        (at, from) = (end, to);
    }
    pieces
}

/// The same pieces walked the other way.
fn reversed(mut pieces: Vec<Segment>) -> Vec<Segment> {
    pieces.reverse();
    for piece in &mut pieces {
        piece.points.reverse();
    }
    pieces
}

impl Revolved {
    /// The size of the cells far from the walls.
    fn far_size(&self) -> Result<f64> {
        let near = size("the cell size", self.cell_size, 1.0e6)?;
        let far = size(
            "the far cell size",
            self.far_cell_size.unwrap_or(5.0 * near),
            1.0e6,
        )?;
        if far < near {
            return invalid(format!(
                "the far cell size {far} mm must not be below the cell size {near} mm"
            ));
        }
        Ok(far)
    }

    /// The drawn nozzle with the box of air beyond its exit, and the largest cell.
    pub(super) fn with_air(&self, nozzle: Region, wall: &Wall) -> Result<(Region, f64)> {
        let far = self.far_size()?;
        let long = size("the exterior length", self.exterior_length, 1.0e3)? * wall.r_out;
        let high = size("the exterior height", self.exterior_height, 1.0e3)? * wall.r_out;
        if self.exterior_height < 1.5 {
            return invalid(format!(
                "the exterior height must be at least 1.5 exit radii, not {}",
                self.exterior_height
            ));
        }
        let Some(outline) = nozzle.loops.into_iter().next() else {
            return invalid("the drawing has no outline");
        };
        let is_outlet = |s: &Segment| s.patch == "outlet";
        // The outline turned so that the exit comes first.
        let n = outline.len();
        let first = (0..n).find(|&i| {
            outline.get(i).is_some_and(is_outlet)
                && !outline.get((i + n - 1) % n).is_some_and(is_outlet)
        });
        let Some(first) = first else {
            return invalid("the drawing has no exit");
        };
        let mut turned = outline;
        turned.rotate_left(first);
        let exits = turned.iter().take_while(|s| is_outlet(s)).count();
        let mut rest = turned.split_off(exits);
        let ends = (
            turned.first().and_then(|s| s.points.first().copied()),
            turned.last().and_then(|s| s.points.last().copied()),
        );
        let (Some(a), Some(b)) = ends else {
            return invalid("the drawing has no exit");
        };
        let tol = 1.0e-6 * wall.r_out;
        let upright = turned
            .iter()
            .flat_map(|s| &s.points)
            .all(|p| (p[0] - wall.x_out).abs() <= tol);
        let from_lip = a[1] > b[1];
        let (lip, foot) = if from_lip { (a, b) } else { (b, a) };
        if rest.iter().any(is_outlet) || !upright || foot[1].abs() > tol {
            return invalid(
                "the air around a nozzle needs an exit that is one upright line from the axis to the lip",
            );
        }
        // The cells of the throat follow its radius when the wall's are too coarse for it.
        for piece in rest.iter_mut().filter(|s| s.kind == "wall") {
            let narrow = piece
                .points
                .iter()
                .all(|p| p[1] <= wall.r_throat * (1.0 + 1.0e-6));
            if narrow {
                piece.size = Some(self.cell_size.min(wall.r_throat / ACROSS_THROAT));
            }
        }
        let along = if wall.x_out > wall.x_in { 1.0 } else { -1.0 };
        let end = foot[0] + along * long;
        let (top, corner, low) = ([lip[0], high], [end, high], [end, 0.0]);
        let line = |from: P, to: P, patch: &str| Segment {
            points: vec![from, to],
            patch: patch.to_owned(),
            kind: "patch".to_owned(),
            size: Some(far),
        };
        let mut air = growing(lip, top, self.cell_size, far, FAR_FIELD);
        air.push(line(top, corner, FAR_FIELD));
        air.push(line(corner, low, "outlet"));
        air.extend(reversed(growing(foot, low, self.cell_size, far, "axis")));
        let mut whole = if from_lip { air } else { reversed(air) };
        whole.append(&mut rest);
        Ok((Region { loops: vec![whole] }, far))
    }

    /// The conditions, as a Fluent case would give them.
    fn setup(&self, mesh: &RawPolyMesh) -> Result<Setup> {
        let viscous = self.physics == Physics::Rans;
        if viscous {
            size("the viscosity", self.viscosity, 1.0e3)?;
            size("the conductivity", self.conductivity, 1.0e6)?;
        }
        let zone = |name: &str, kind: &str| Zone {
            id: 0,
            kind: kind.to_owned(),
            name: name.to_owned(),
            total_pressure: None,
            pressure: None,
            total_temperature: Some(self.back_temperature),
            viscosity_ratio: Some(VISCOSITY_RATIO),
            turbulent_intensity: None,
            wall: None,
        };
        let mut zones = Vec::new();
        for patch in &mesh.patches {
            zones.push(match (patch.name.as_str(), patch.kind.as_str()) {
                (_, "wedge" | "empty") => continue,
                (name, "wall") => Zone {
                    wall: Some(ZoneWall::default()),
                    ..zone(name, "wall")
                },
                ("inlet", _) => Zone {
                    total_pressure: Some(self.total_pressure),
                    total_temperature: Some(self.total_temperature),
                    ..zone("inlet", "pressure-inlet")
                },
                (FAR_FIELD, _) => Zone {
                    total_pressure: Some(self.back_pressure),
                    ..zone(FAR_FIELD, "pressure-inlet")
                },
                (name, _) => Zone {
                    pressure: Some(self.back_pressure),
                    ..zone(name, "pressure-outlet")
                },
            });
        }
        Ok(Setup {
            axisymmetric: true,
            three_dimensional: false,
            density_based: true,
            energy: true,
            steady: true,
            viscous: if viscous {
                Viscous::SpalartAllmaras
            } else {
                Viscous::Inviscid
            },
            operating_pressure: 0.0,
            gas: Some(Gas {
                name: "gas".to_owned(),
                ideal_gas: true,
                mol_weight: Some(self.mol_weight),
                cp: Some(self.cp),
                viscosity: Some(self.viscosity),
                conductivity: Some(self.conductivity),
            }),
            zones,
        })
    }

    /// The start: the one-dimensional flow inside the nozzle, its jet expanded without loss to the
    /// pressure outside as far as the outlet, and still air around it. `mesh` is in metres.
    fn start_with_air(&self, wall: &Wall, theory: &QuasiOneD, mesh: &RawPolyMesh) -> Start {
        let g = theory.gamma;
        let along = if wall.x_out > wall.x_in { 1.0 } else { -1.0 };
        let mach = mach_of_pressure(self.back_pressure / self.total_pressure, g);
        let supersonic = theory.outlet_mach > 1.0;
        let (jet_p, jet_t, jet_radius) = if supersonic {
            (
                self.back_pressure,
                self.total_temperature / (1.0 + 0.5 * (g - 1.0) * mach * mach),
                wall.r_throat * area_ratio(mach, g).sqrt(),
            )
        } else {
            let t = theory.outlet_temperature;
            (theory.outlet_pressure, t, wall.r_out)
        };
        let jet_mach = if supersonic { mach } else { theory.outlet_mach };
        let jet_speed = jet_mach * (g * theory.gas_constant * jet_t).sqrt();
        let mut start = Start::default();
        let mut nu_tilda = Vec::new();
        for c in cell_centres(mesh) {
            let (x, y) = (c.x * 1.0e3, c.y.hypot(c.z) * 1.0e3);
            let (p, t, axial, radial) = if along * (x - wall.x_out) < 0.0 {
                let s = self.start(wall, theory, x);
                let slope = wall.slope(x, y);
                let axial = along * s.speed / slope.hypot(1.0);
                (s.p, s.t, axial, axial * slope)
            } else if y < jet_radius {
                (jet_p, jet_t, along * jet_speed, 0.0)
            } else {
                (self.back_pressure, self.back_temperature, 0.0, 0.0)
            };
            start.p.push(p);
            start.t.push(t);
            start.axial.push(axial);
            start.radial.push(radial);
            nu_tilda.push(VISCOSITY_RATIO * self.viscosity * theory.gas_constant * t / p);
        }
        start.nu_tilda = (self.physics == Physics::Rans).then_some(nu_tilda);
        start
    }

    /// The files of the case with the air around the nozzle, on `mesh`.
    pub(super) fn files_with_air(
        &self,
        wall: &Wall,
        theory: &QuasiOneD,
        mesh: &RawPolyMesh,
    ) -> Result<Vec<File>> {
        let start = self.start_with_air(wall, theory, mesh);
        let options = FluentOptions {
            wedge_angle: self.wedge_angle,
            iterations: self.iterations,
            order: self.order,
            ..FluentOptions::default()
        };
        let made = fluent::compose(&self.setup(mesh)?, mesh, Some(&start), &options)?;
        let mut files = made.files;
        files.retain(|f| f.path != fluent::RECORD);
        files.push(self.theory_file(theory));
        Ok(files)
    }
}
