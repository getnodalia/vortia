//! A body of revolution drawn as its half section, run as compressible flow of a perfect gas:
//! a rocket nozzle, a de Laval nozzle, a round duct.
//!
//! The drawing is a closed outline whose edges are named `inlet`, `outlet` (or `exit`), `axis`
//! (on `y = 0`) and anything else for a wall. It is meshed as a thin wedge about the `x` axis and
//! run by the engine's density-based solver (`vortiaCentralFoam`, local time steps) from the total
//! pressure and total temperature of the gas entering to the static pressure outside. The walls
//! slip: the gas is inviscid.
//!
//! An explicit solver cannot start a nozzle at rest against a pressure ratio in the hundreds, so
//! the fields start from the quasi-one-dimensional isentropic solution of the drawn wall: subsonic
//! up to the throat and supersonic after it when the outside pressure is low enough to choke the
//! nozzle, subsonic all the way when it is not. That start is an estimate the solver replaces. The
//! same numbers are written to `quasi1d.json` so the solved case can be checked against them.

use std::fmt::Write as _;

use vortia_core::Vec3;
use vortia_foamfile::RawPolyMesh;
use vortia_mesh::tri2d::{self, Extrusion, Options, Region, Segment};
use vortia_sketch::Sketch;

use crate::drawn::Physics;
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::fluent::SpaceOrder;
use crate::{MAX_CELLS, size};

mod air;

/// The universal gas constant, in J/(kmol K).
const GAS_CONSTANT: f64 = 8314.462618;

/// A drawn half section and the gas that flows through it. Lengths are in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Revolved {
    pub sketch: Sketch,
    /// The size of the triangles.
    pub cell_size: f64,
    /// The wedge's opening, in degrees (0.01 to 5).
    pub wedge_angle: f64,
    /// Total (stagnation) pressure of the gas entering, in Pa, absolute.
    pub total_pressure: f64,
    /// Total temperature of the gas entering, in K.
    pub total_temperature: f64,
    /// Static pressure outside the outlet, in Pa, absolute.
    pub back_pressure: f64,
    /// Temperature of whatever the outlet draws back in, in K.
    pub back_temperature: f64,
    /// Molecular weight of the gas, in kg/kmol.
    pub mol_weight: f64,
    /// Specific heat at constant pressure, in J/(kg K).
    pub cp: f64,
    /// How many iterations the run takes at most.
    pub iterations: usize,
    /// Whether the air the nozzle discharges into is meshed too, from the plane of the exit on.
    pub exterior: bool,
    /// How far the air reaches downstream of the exit and from the axis, in exit radii.
    pub exterior_length: f64,
    pub exterior_height: f64,
    /// The size of the triangles far from the walls with the air meshed, five times `cell_size`
    /// when it is not given.
    pub far_cell_size: Option<f64>,
    /// `Potential` is the gas without friction; `Rans`, Spalart-Allmaras with wall functions, needs
    /// the air around the nozzle.
    pub physics: Physics,
    /// How the flow is carried to the faces.
    pub order: SpaceOrder,
    /// Viscosity (Pa s) and conductivity (W/(m K)) of the gas with friction.
    pub viscosity: f64,
    pub conductivity: f64,
}

impl Default for Revolved {
    fn default() -> Self {
        Self {
            sketch: Sketch::default(),
            cell_size: 5.0,
            wedge_angle: 5.0,
            total_pressure: 1.0e6,
            total_temperature: 300.0,
            back_pressure: 101_325.0,
            back_temperature: 300.0,
            mol_weight: 28.966,
            cp: 1006.43,
            iterations: 20_000,
            exterior: false,
            exterior_length: 20.0,
            exterior_height: 12.0,
            far_cell_size: None,
            physics: Physics::Potential,
            order: SpaceOrder::Second,
            viscosity: 1.7894e-5,
            conductivity: 0.0242,
        }
    }
}

/// What the quasi-one-dimensional theory says of the drawn nozzle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuasiOneD {
    /// Ratio of specific heats.
    pub gamma: f64,
    /// Specific gas constant, in J/(kg K).
    pub gas_constant: f64,
    /// Radius of the throat and of the outlet, in metres.
    pub throat_radius: f64,
    pub outlet_radius: f64,
    /// Whether the outside pressure is low enough for the throat to be sonic.
    pub choked: bool,
    /// Where the outside pressure holds a normal shock inside the divergent: the section of the
    /// shock over the throat's. `None` when the divergent has none.
    pub shock_area_ratio: Option<f64>,
    /// Mach number, static pressure and static temperature at the outlet (supersonic when choked
    /// with no shock inside).
    pub outlet_mach: f64,
    pub outlet_pressure: f64,
    pub outlet_temperature: f64,
    /// Mass flow of the whole nozzle, in kg/s.
    pub mass_flow: f64,
}

/// `A/A*` of isentropic flow at Mach number `m`.
pub(crate) fn area_ratio(m: f64, g: f64) -> f64 {
    let t = (2.0 / (g + 1.0)) * (1.0 + 0.5 * (g - 1.0) * m * m);
    t.powf((g + 1.0) / (2.0 * (g - 1.0))) / m
}

/// The Mach number at which `A/A*` is `ratio` (at least 1), on the supersonic or the subsonic
/// branch.
fn mach_at(ratio: f64, g: f64, supersonic: bool) -> f64 {
    if ratio <= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = if supersonic {
        (1.0, 100.0)
    } else {
        (1.0e-9, 1.0)
    };
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        // The ratio grows away from Mach 1 on both branches.
        if (area_ratio(mid, g) > ratio) == supersonic {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    0.5 * (lo + hi)
}

/// The Mach number at which the static over the total pressure is `ratio`.
pub(crate) fn mach_of_pressure(ratio: f64, g: f64) -> f64 {
    let t = ratio.powf(-(g - 1.0) / g) - 1.0;
    (2.0 * t.max(0.0) / (g - 1.0)).sqrt()
}

/// The total pressure behind a normal shock over the one ahead of it, whose Mach number is `m`.
fn shock_loss(m: f64, g: f64) -> f64 {
    let m2 = m * m;
    let density = (g + 1.0) * m2 / ((g - 1.0) * m2 + 2.0);
    let pressure = (2.0 * g * m2 - (g - 1.0)) / (g + 1.0);
    density.powf(g / (g - 1.0)) * pressure.powf(-1.0 / (g - 1.0))
}

/// The Mach number and the pressure over the inlet's total one at the outlet of a choked nozzle of
/// area ratio `outlet` with a normal shock where the section is `shock` times the throat's.
pub(crate) fn outlet_behind_shock(shock: f64, outlet: f64, g: f64) -> (f64, f64) {
    let loss = shock_loss(mach_at(shock, g, true), g);
    // The sonic area grows as the total pressure falls.
    let m = mach_at(outlet * loss, g, false);
    let p = loss * (1.0 + 0.5 * (g - 1.0) * m * m).powf(-g / (g - 1.0));
    (m, p)
}

/// Where the shock stands for the outlet to be at `pressure` over the total one; `None` when the
/// pressure is too low to push it inside.
fn shock_section(outlet: f64, pressure: f64, g: f64) -> Option<f64> {
    if outlet_behind_shock(outlet, outlet, g).1 >= pressure {
        return None;
    }
    let (mut lo, mut hi) = (1.0, outlet);
    for _ in 0..100 {
        let mid = 0.5 * (lo + hi);
        // The further down the shock, the lower the pressure it leaves.
        if outlet_behind_shock(mid, outlet, g).1 > pressure {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

/// The drawn wall as the radius along the axis, in millimetres.
struct Wall {
    /// The wall's straight pieces, each from the smaller `x` to the larger.
    pieces: Vec<[(f64, f64); 2]>,
    /// Where the gas enters and leaves.
    x_in: f64,
    x_out: f64,
    /// The narrowest point of the wall: where along the axis, and its radius.
    x_throat: f64,
    r_throat: f64,
    r_out: f64,
    /// The largest radius of the drawing: what a station the wall does not cover is given.
    r_max: f64,
}

impl Wall {
    /// The radius of the wall at `x`: the lowest wall above the axis there.
    fn radius(&self, x: f64) -> f64 {
        let mut best: Option<f64> = None;
        for &[a, b] in &self.pieces {
            if x < a.0 || x > b.0 {
                continue;
            }
            let r = if b.0 > a.0 {
                a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0)
            } else {
                a.1.min(b.1)
            };
            best = Some(best.map_or(r, |q: f64| q.min(r)));
        }
        best.unwrap_or(self.r_max)
    }

    /// The slope of the flow at `x` and `y` from the axis: the wall's at the wall and none on the
    /// axis.
    fn slope(&self, x: f64, y: f64) -> f64 {
        let radius = self.radius(x);
        let dx = 1.0e-4 * (self.x_out - self.x_in).abs();
        let slope = (self.radius(x + dx) - self.radius(x - dx)) / (2.0 * dx);
        if radius > 0.0 && slope.is_finite() {
            (slope * (y / radius).min(1.0)).clamp(-2.0, 2.0)
        } else {
            0.0
        }
    }

    /// Whether `x` is past the throat, going from the inlet to the outlet.
    fn after_throat(&self, x: f64) -> bool {
        (x - self.x_throat) * (self.x_out - self.x_in) > 0.0
    }
}

/// The state of the gas at one place of the start.
#[derive(Clone, Copy)]
struct State {
    p: f64,
    t: f64,
    /// Speed along the nozzle, in m/s.
    speed: f64,
}

impl Revolved {
    /// Sets one number by its name (`cell-size`, `wedge-angle`, `total-pressure`,
    /// `total-temperature`, `back-pressure`, `back-temperature`, `mol-weight`, `cp`, `iterations`).
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        match name {
            "cell-size" => self.cell_size = value,
            "wedge-angle" => self.wedge_angle = value,
            "total-pressure" => self.total_pressure = value,
            "total-temperature" => self.total_temperature = value,
            "back-pressure" => self.back_pressure = value,
            "back-temperature" => self.back_temperature = value,
            "mol-weight" => self.mol_weight = value,
            "cp" => self.cp = value,
            "iterations" => self.iterations = crate::whole(name, value)?,
            "exterior-length" => self.exterior_length = value,
            "exterior-height" => self.exterior_height = value,
            "far-cell-size" => self.far_cell_size = Some(value),
            "viscosity" => self.viscosity = value,
            "conductivity" => self.conductivity = value,
            _ => return Err(crate::unknown(name, "an axisymmetric region")),
        }
        Ok(())
    }

    /// Sets one word by its name: `exterior=yes|no`, `physics=potential|rans` or
    /// `order=first|second`. False when `name` is none of them.
    pub fn set_word(&mut self, name: &str, word: &str) -> Result<bool> {
        let bad = |of: &str| {
            Err(CaseError::Invalid(format!(
                "{name} '{word}' is not one of {of}"
            )))
        };
        match name {
            "exterior" => match word {
                "yes" => self.exterior = true,
                "no" => self.exterior = false,
                _ => return bad("yes, no"),
            },
            "physics" => match Physics::from_word(word) {
                Some(p @ (Physics::Potential | Physics::Rans)) => self.physics = p,
                _ => return bad("potential, rans"),
            },
            "order" => match SpaceOrder::from_word(word) {
                Some(order) => self.order = order,
                None => return bad("first, second"),
            },
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether a sketch is the half section of a body of revolution: it has an edge named `axis`.
    pub fn is_axisymmetric(sketch: &Sketch) -> bool {
        sketch
            .loops(5.0)
            .is_ok_and(|loops| loops.iter().flatten().any(|e| e.patch == "axis"))
    }

    /// The gas: `(gamma, R)`.
    fn gas(&self) -> Result<(f64, f64)> {
        let weight = size("the molecular weight", self.mol_weight, 1.0e4)?;
        let cp = size("the specific heat", self.cp, 1.0e6)?;
        let r = GAS_CONSTANT / weight;
        if cp <= r * 1.01 {
            return Err(CaseError::Invalid(format!(
                "the specific heat {cp} J/(kg K) must be above the gas constant {r:.1} J/(kg K) of a gas of molecular weight {weight}"
            )));
        }
        Ok((cp / (cp - r), r))
    }

    /// The region to mesh and the wall read from it.
    fn region(&self) -> Result<(Region, Wall)> {
        let invalid = |m: &str| CaseError::Invalid(m.to_owned());
        let h = size("the cell size", self.cell_size, 1.0e6)?;
        let loops = self
            .sketch
            .loops_for(crate::drawn::CURVE_STEP, h)
            .map_err(|e| CaseError::Invalid(e.to_string()))?;
        let [outline] = loops.as_slice() else {
            return Err(invalid(
                "an axisymmetric region is one closed outline: this drawing has bodies inside it",
            ));
        };
        let role = |name: &str| match name {
            "inlet" => 0,
            "outlet" | "exit" => 1,
            "axis" => 2,
            _ => 3,
        };
        let points_of = |which: usize| {
            outline
                .iter()
                .filter(move |e| role(&e.patch) == which)
                .flat_map(|e| e.points.iter().copied())
        };
        let extent = outline
            .iter()
            .flat_map(|e| e.points.iter())
            .fold(0.0_f64, |m, p| m.max(p.0.abs()).max(p.1.abs()));
        let tol = 1.0e-9 * extent.max(1.0);
        if points_of(2).next().is_none() {
            return Err(invalid(
                "an axisymmetric region needs an edge named 'axis' on y = 0",
            ));
        }
        if points_of(2).any(|p| p.1.abs() > tol) {
            return Err(invalid(
                "the edge named 'axis' must lie on y = 0: move the drawing so its axis is the x axis",
            ));
        }
        if outline
            .iter()
            .flat_map(|e| e.points.iter())
            .any(|p| p.1 < -tol)
        {
            return Err(invalid(
                "an axisymmetric region is drawn above its axis: no point may have a negative y",
            ));
        }
        let mean_x = |which: usize| -> Option<f64> {
            let (sum, n) = points_of(which).fold((0.0, 0usize), |(s, n), p| (s + p.0, n + 1));
            (n > 0).then_some(sum / n as f64)
        };
        let (Some(x_in), Some(x_out)) = (mean_x(0), mean_x(1)) else {
            return Err(invalid(
                "an axisymmetric region needs an edge named 'inlet' and one named 'outlet' (or 'exit')",
            ));
        };
        if (x_out - x_in).abs() <= tol {
            return Err(invalid(
                "the inlet and the outlet are at the same place along the axis",
            ));
        }
        let mut pieces = Vec::new();
        for e in outline.iter().filter(|e| role(&e.patch) == 3) {
            for w in e.points.windows(2) {
                if let [a, b] = *w {
                    pieces.push(if a.0 <= b.0 { [a, b] } else { [b, a] });
                }
            }
        }
        if pieces.is_empty() {
            return Err(invalid("an axisymmetric region needs a wall"));
        }
        let r_max = outline
            .iter()
            .flat_map(|e| e.points.iter())
            .fold(0.0_f64, |m, p| m.max(p.1));
        let r_out = points_of(1).fold(0.0_f64, |m, p| m.max(p.1));
        let mut wall = Wall {
            pieces,
            x_in,
            x_out,
            x_throat: x_in,
            r_throat: f64::INFINITY,
            r_out,
            r_max,
        };
        // The throat: the narrowest wall vertex between the inlet and the outlet, the middle of it
        // when it is a straight length.
        let (lo, hi) = (x_in.min(x_out), x_in.max(x_out));
        let mut stations: Vec<f64> = wall
            .pieces
            .iter()
            .flatten()
            .map(|p| p.0)
            .filter(|x| (lo..=hi).contains(x))
            .collect();
        stations.push(x_in);
        stations.push(x_out);
        let (mut sum, mut n) = (0.0, 0usize);
        for &x in &stations {
            let r = wall.radius(x);
            if r < wall.r_throat - tol {
                wall.r_throat = r;
                (sum, n) = (x, 1);
            } else if (r - wall.r_throat).abs() <= tol {
                sum += x;
                n += 1;
            }
        }
        if n == 0 || wall.r_throat.is_nan() || wall.r_throat <= tol {
            return Err(invalid(
                "the wall closes the duct: its radius falls to zero",
            ));
        }
        wall.x_throat = sum / n as f64;
        let region = Region {
            loops: vec![
                outline
                    .iter()
                    .map(|e| Segment {
                        points: e.points.iter().map(|p| [p.0, p.1.max(0.0)]).collect(),
                        patch: match role(&e.patch) {
                            1 => "outlet".to_owned(),
                            _ => e.patch.clone(),
                        },
                        kind: if role(&e.patch) == 3 { "wall" } else { "patch" }.to_owned(),
                        size: None,
                    })
                    .collect(),
            ],
        };
        Ok((region, wall))
    }

    /// The quasi-one-dimensional theory of the drawn nozzle at these conditions.
    pub fn quasi_one_d(&self) -> Result<QuasiOneD> {
        let (_, wall) = self.region()?;
        self.theory(&wall)
    }

    fn theory(&self, wall: &Wall) -> Result<QuasiOneD> {
        let (g, r) = self.gas()?;
        let p0 = size("the total pressure", self.total_pressure, 1.0e10)?;
        let t0 = size("the total temperature", self.total_temperature, 1.0e5)?;
        let pb = size("the back pressure", self.back_pressure, 1.0e10)?;
        size("the back temperature", self.back_temperature, 1.0e5)?;
        if pb >= p0 {
            return Err(CaseError::Invalid(format!(
                "the back pressure {pb} Pa must be below the total pressure {p0} Pa for the gas to flow"
            )));
        }
        let ratio = (wall.r_out / wall.r_throat).powi(2).max(1.0);
        let static_over_total = |m: f64| (1.0 + 0.5 * (g - 1.0) * m * m).powf(-g / (g - 1.0));
        // Above this back pressure the throat stays subsonic.
        let choking = p0 * static_over_total(mach_at(ratio, g, false));
        let choked = pb < choking;
        let shock = choked.then(|| shock_section(ratio, pb / p0, g)).flatten();
        let (m_out, throat_mach) = if let Some(section) = shock {
            (outlet_behind_shock(section, ratio, g).0, 1.0)
        } else if choked {
            (mach_at(ratio, g, true), 1.0)
        } else {
            let m = mach_of_pressure(pb / p0, g);
            // The throat of a subsonic nozzle: the area of its sonic throat is smaller.
            let sonic = ratio / area_ratio(m.max(1.0e-9), g);
            (m, mach_at(1.0 / sonic.min(1.0), g, false))
        };
        let throat_area = std::f64::consts::PI * (wall.r_throat * 1.0e-3).powi(2);
        let t_throat = t0 / (1.0 + 0.5 * (g - 1.0) * throat_mach * throat_mach);
        let p_throat = p0 * static_over_total(throat_mach);
        let mass_flow =
            p_throat / (r * t_throat) * throat_mach * (g * r * t_throat).sqrt() * throat_area;
        Ok(QuasiOneD {
            gamma: g,
            gas_constant: r,
            throat_radius: wall.r_throat * 1.0e-3,
            outlet_radius: wall.r_out * 1.0e-3,
            choked,
            shock_area_ratio: shock,
            outlet_mach: m_out,
            outlet_pressure: match shock {
                Some(_) => pb,
                None => p0 * static_over_total(m_out),
            },
            outlet_temperature: t0 / (1.0 + 0.5 * (g - 1.0) * m_out * m_out),
            mass_flow,
        })
    }

    /// The start at `x` (millimetres): isentropic flow through the section the wall leaves there,
    /// with the normal shock the back pressure holds in the divergent. Started without it the
    /// outlet is supersonic, and a supersonic outlet never learns what the pressure outside is.
    fn start(&self, wall: &Wall, theory: &QuasiOneD, x: f64) -> State {
        let g = theory.gamma;
        // The area of the sonic throat: the drawn one when choked, a smaller one when not.
        let sonic = if theory.choked {
            wall.r_throat.powi(2)
        } else {
            wall.r_out.powi(2) / area_ratio(theory.outlet_mach.max(1.0e-9), g)
        };
        let ratio = wall.radius(x).powi(2) / sonic;
        let past_throat = theory.choked && wall.after_throat(x);
        let loss = theory
            .shock_area_ratio
            .filter(|&section| past_throat && ratio > section)
            .map(|section| shock_loss(mach_at(section, g, true), g));
        let m = match loss {
            Some(loss) => mach_at(ratio * loss, g, false),
            None => mach_at(ratio, g, past_throat),
        };
        let t = self.total_temperature / (1.0 + 0.5 * (g - 1.0) * m * m);
        State {
            p: loss.unwrap_or(1.0)
                * self.total_pressure
                * (t / self.total_temperature).powf(g / (g - 1.0)),
            t,
            speed: m * (g * theory.gas_constant * t).sqrt(),
        }
    }

    /// The theory the solved case is checked against.
    fn theory_file(&self, theory: &QuasiOneD) -> File {
        File {
            path: "quasi1d.json",
            text: format!(
                "{{\n  \"gamma\": {},\n  \"gasConstant\": {},\n  \"throatRadius\": {},\n  \"outletRadius\": {},\n  \"choked\": {},\n  \"shockAreaRatio\": {},\n  \"outletMach\": {},\n  \"outletPressure\": {},\n  \"outletTemperature\": {},\n  \"massFlow\": {},\n  \"wedgeMassFlow\": {}\n}}\n",
                theory.gamma,
                theory.gas_constant,
                theory.throat_radius,
                theory.outlet_radius,
                theory.choked,
                theory
                    .shock_area_ratio
                    .map_or_else(|| "null".to_owned(), |a| a.to_string()),
                theory.outlet_mach,
                theory.outlet_pressure,
                theory.outlet_temperature,
                theory.mass_flow,
                theory.mass_flow * self.wedge_angle / 360.0
            ),
        }
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let h = size("the cell size", self.cell_size, 1.0e6)?;
        if self.iterations == 0 || self.iterations > 10_000_000 {
            return Err(CaseError::Invalid(format!(
                "the iterations must be between 1 and 10000000, not {}",
                self.iterations
            )));
        }
        if self.physics == Physics::Rans && !self.exterior {
            return Err(CaseError::Invalid(
                "a nozzle with friction needs the air around it: add exterior=yes".to_owned(),
            ));
        }
        let (mut region, wall) = self.region()?;
        let theory = self.theory(&wall)?;
        let mut largest = None;
        if self.exterior {
            let (whole, far) = self.with_air(region, &wall)?;
            (region, largest) = (whole, Some(far));
        }
        let mut options = Options::new(
            h,
            Extrusion::Wedge {
                degrees: self.wedge_angle,
            },
        );
        options.max_cells = MAX_CELLS as usize;
        if let Some(far) = largest {
            options.max_size = far;
            options.grading = air::GROWTH;
        }
        let mut raw = tri2d::mesh(&region, &options).map_err(|e| CaseError::Mesh(e.to_string()))?;
        for p in &mut raw.points {
            *p = Vec3::new(p.x * 1e-3, p.y * 1e-3, p.z * 1e-3);
        }

        if self.exterior {
            return Ok(FileSet {
                files: self.files_with_air(&wall, &theory, &raw)?,
                block_mesh_dict: String::new(),
                raw_mesh: Some(raw),
                solid_mesh: None,
                application: "vortiaCentralFoam",
            });
        }

        // Upwind goes with the flux that keeps the edge of a wall layer, as in `fluent::compose`.
        let (flux, limiter) = match self.order {
            SpaceOrder::First => ("HLLC", "upwind"),
            SpaceOrder::Second => ("Kurganov", "Minmod"),
        };

        // The start, cell by cell.
        let centres = cell_centres(&raw);
        let towards_outlet = if wall.x_out > wall.x_in { 1.0 } else { -1.0 };
        let (mut p, mut t, mut u) = (String::new(), String::new(), String::new());
        for c in &centres {
            let (x, y) = (c.x * 1.0e3, c.y.hypot(c.z) * 1.0e3);
            let s = self.start(&wall, &theory, x);
            let slope = wall.slope(x, y);
            let along = towards_outlet * s.speed / slope.hypot(1.0);
            let _ = writeln!(p, "{}", s.p);
            let _ = writeln!(t, "{}", s.t);
            let _ = writeln!(u, "({} {} 0)", along, along * slope * towards_outlet);
        }
        let n = centres.len();
        let (g, r) = (theory.gamma, theory.gas_constant);
        let (p0, t0) = (self.total_pressure, self.total_temperature);
        let (pb, tb) = (self.back_pressure, self.back_temperature);

        let field = |class: &str,
                     name: &str,
                     dims: &str,
                     kind: &str,
                     values: &str,
                     body: &dyn Fn(&str, &str) -> String| {
            let mut s = header(class, "", name);
            let _ = write!(
                s,
                "dimensions      {dims};\n\ninternalField   nonuniform List<{kind}> {n}\n(\n{values});\n\nboundaryField\n{{\n"
            );
            for patch in &raw.patches {
                let text = match patch.kind.as_str() {
                    "wedge" => "type            wedge;".to_owned(),
                    "empty" => "type            empty;".to_owned(),
                    kind => body(&patch.name, kind),
                };
                let _ = write!(s, "    {}\n    {{\n", patch.name);
                for line in text.lines() {
                    let _ = writeln!(s, "        {line}");
                }
                s.push_str("    }\n");
            }
            s.push_str("}\n");
            s
        };
        let zero = "type            zeroGradient;".to_owned();
        let files = vec![
            File {
                path: "0/p",
                text: field(
                    "volScalarField",
                    "p",
                    "[1 -1 -2 0 0 0 0]",
                    "scalar",
                    &p,
                    &|name, _| match name {
                        "inlet" => format!(
                            "type            totalPressure;\np0              uniform {p0};\nU               U;\nphi             phi;\nrho             rho;\npsi             thermo:psi;\ngamma           {g};\nvalue           uniform {p0};"
                        ),
                        "outlet" => pressure_outlet(pb, g, r),
                        _ => zero.clone(),
                    },
                ),
            },
            File {
                path: "0/T",
                text: field(
                    "volScalarField",
                    "T",
                    "[0 0 0 1 0 0 0]",
                    "scalar",
                    &t,
                    &|name, _| {
                        let total = |kind: &str, value: f64| {
                            format!(
                                "type            {kind};\nT0              uniform {value};\nU               U;\nphi             phi;\npsi             thermo:psi;\ngamma           {g};\nvalue           uniform {value};"
                            )
                        };
                        match name {
                            "inlet" => total("totalTemperature", t0),
                            "outlet" => total("inletOutletTotalTemperature", tb),
                            _ => zero.clone(),
                        }
                    },
                ),
            },
            File {
                path: "0/U",
                text: field(
                    "volVectorField",
                    "U",
                    "[0 1 -1 0 0 0 0]",
                    "vector",
                    &u,
                    &|name, kind| {
                        match (name, kind) {
                    ("outlet", _) => crate::fluent::outlet_velocity(tb, pb, g, r),
                    ("inlet", _) => "type            pressureInletOutletVelocity;\nvalue           uniform (0 0 0);".to_owned(),
                    (_, "wall") => "type            slip;".to_owned(),
                    _ => zero.clone(),
                }
                    },
                ),
            },
            File {
                path: "constant/thermophysicalProperties",
                text: format!(
                    "{}thermoType\n{{\n    type            hePsiThermo;\n    mixture         pureMixture;\n    transport       const;\n    thermo          hConst;\n    equationOfState perfectGas;\n    specie          specie;\n    energy          sensibleInternalEnergy;\n}}\n\nmixture\n{{\n    specie\n    {{\n        molWeight       {};\n    }}\n    thermodynamics\n    {{\n        Cp              {};\n        Hf              0;\n    }}\n    transport\n    {{\n        mu              0;\n        Pr              1;\n    }}\n}}\n",
                    header("dictionary", "constant", "thermophysicalProperties"),
                    self.mol_weight,
                    self.cp
                ),
            },
            File {
                path: "constant/turbulenceProperties",
                text: format!(
                    "{}simulationType  laminar;\n",
                    header("dictionary", "constant", "turbulenceProperties")
                ),
            },
            File {
                path: "system/fvSchemes",
                text: format!(
                    "{}fluxScheme      {flux};\n\nddtSchemes\n{{\n    default         localEuler;\n}}\n\ngradSchemes\n{{\n    default         cellLimited Gauss linear 1;\n}}\n\ndivSchemes\n{{\n    default         none;\n    div(tauMC)      Gauss linear;\n}}\n\nlaplacianSchemes\n{{\n    default         Gauss linear limited 0.5;\n}}\n\ninterpolationSchemes\n{{\n    default         linear;\n    reconstruct(rho) {limiter};\n    reconstruct(U)  {limiter};\n    reconstruct(T)  {limiter};\n}}\n\nsnGradSchemes\n{{\n    default         limited 0.5;\n}}\n",
                    header("dictionary", "system", "fvSchemes"),
                ),
            },
            File {
                path: "system/fvSolution",
                text: format!(
                    "{}solvers\n{{\n    \"(rho|rhoU|rhoE)\"\n    {{\n        solver          diagonal;\n    }}\n    \"(U|e)\"\n    {{\n        solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-9;\n        relTol          0;\n    }}\n}}\n",
                    header("dictionary", "system", "fvSolution")
                ),
            },
            File {
                path: "system/controlDict",
                text: format!(
                    "{}application     vortiaCentralFoam;\nstartFrom       startTime;\nstartTime       0;\nendTime         {end};\ndeltaT          1;\nwriteControl    timeStep;\nwriteInterval   {end};\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  9;\nwriteCompression off;\ntimeFormat      general;\ntimePrecision   9;\nmaxCo           2;\nimplicit        yes;\nfreezeLimiters  2000;\nmaxDeltaT       0.001;\nrDeltaTSmoothingCoeff 0.5;\nmaxDiffusionCo  0.1;\nnoSwirl         true;\n",
                    header("dictionary", "system", "controlDict"),
                    end = self.iterations
                ),
            },
            self.theory_file(&theory),
        ];
        Ok(FileSet {
            files,
            block_mesh_dict: String::new(),
            raw_mesh: Some(raw),
            solid_mesh: None,
            application: "vortiaCentralFoam",
        })
    }
}

/// The engine's pressure outlet: the pressure outside, except where the gas leaves above the speed
/// of sound and fast enough for a normal shock to hold that pressure back. The text is the one
/// `vortia-solvers` knows by its name.
pub(crate) fn pressure_outlet(p: f64, gamma: f64, r: f64) -> String {
    format!(
        "type            codedMixed;\nname            shockAwarePressureOutlet;\nrefValue        uniform {p:?};\nrefGradient     uniform 0;\nvalueFraction   uniform 1;\nvalue           uniform {p:?};\ncode\n#{{\n const auto& u = patch().lookupPatchField<volVectorField>(\"U\");\n const auto& t = patch().lookupPatchField<volScalarField>(\"T\");\n const vectorField n(patch().nf());\n const scalarField pi(this->patchInternalField());\n const scalar gamma = {gamma:?}, gasR = {r:?}, pFar = {p:?};\n this->refGrad() = 0;\n forAll(this->valueFraction(),i)\n {{\n  const scalar un = u[i]&n[i];\n  const scalar m2 = sqr(un)/(gamma*gasR*max(t[i],scalar(1)));\n  this->refValue()[i] = un < 0 ? pFar*pow(1+0.5*(gamma-1)*m2,-gamma/(gamma-1)) : pFar;\n  const scalar shocked = pi[i]*(1+2*gamma/(gamma+1)*(m2-1));\n  this->valueFraction()[i] = (un > 0 && m2 >= 1 && shocked >= pFar) ? 0 : 1;\n }}\n#}};"
    )
}

/// The middle of each cell: the mean of the middles of its faces.
pub(crate) fn cell_centres(raw: &RawPolyMesh) -> Vec<Vec3> {
    let cells = raw
        .owner
        .iter()
        .chain(&raw.neighbour)
        .max()
        .map_or(0, |i| i.saturating_add(1));
    let mut sum = vec![(0.0_f64, 0.0_f64, 0.0_f64, 0usize); cells];
    for (f, &owner) in raw.owner.iter().enumerate() {
        let face = raw.faces.face(f);
        if face.is_empty() {
            continue;
        }
        let (mut x, mut y, mut z) = (0.0, 0.0, 0.0);
        for &i in face {
            let p = raw
                .points
                .get(i)
                .copied()
                .unwrap_or(Vec3::new(0.0, 0.0, 0.0));
            x += p.x;
            y += p.y;
            z += p.z;
        }
        let k = face.len() as f64;
        for cell in [Some(owner), raw.neighbour.get(f).copied()]
            .into_iter()
            .flatten()
        {
            if let Some(s) = sum.get_mut(cell) {
                s.0 += x / k;
                s.1 += y / k;
                s.2 += z / k;
                s.3 += 1;
            }
        }
    }
    sum.into_iter()
        .map(|(x, y, z, n)| {
            let n = n.max(1) as f64;
            Vec3::new(x / n, y / n, z / n)
        })
        .collect()
}

#[cfg(test)]
mod theory_tests {
    use super::{
        area_ratio, mach_at, mach_of_pressure, outlet_behind_shock, shock_loss, shock_section,
    };

    #[test]
    fn the_area_ratio_and_its_inverse_agree_with_the_tables_for_air() {
        // NACA Report 1135, gamma = 1.4: A/A* at Mach 2 is 1.6875 and at Mach 0.5 is 1.33984.
        assert!((area_ratio(2.0, 1.4) - 1.6875).abs() < 1e-9);
        assert!((area_ratio(0.5, 1.4) - 1.339_843_75).abs() < 1e-9);
        assert!((mach_at(1.6875, 1.4, true) - 2.0).abs() < 1e-9);
        assert!((mach_at(1.339_843_75, 1.4, false) - 0.5).abs() < 1e-9);
        assert_eq!(mach_at(0.9, 1.4, true), 1.0);
        // p/p0 at Mach 2 is 0.1278.
        assert!((mach_of_pressure(0.127_804_525, 1.4) - 2.0).abs() < 1e-6);
    }

    #[test]
    fn the_shock_agrees_with_the_tables_for_air_and_stands_where_the_pressure_puts_it() {
        // NACA Report 1135, gamma = 1.4: p02/p01 across a normal shock at Mach 2 is 0.7209.
        assert!((shock_loss(2.0, 1.4) - 0.7209).abs() < 1e-4);
        assert!((shock_loss(1.0, 1.4) - 1.0).abs() < 1e-12);
        for section in [1.2, 2.0, 2.9] {
            let (_, p) = outlet_behind_shock(section, 3.0, 1.4);
            let found = shock_section(3.0, p, 1.4).unwrap();
            assert!((found - section).abs() < 1e-9, "{found} {section}");
        }
        // Below the pressure behind a shock at the outlet the divergent has none.
        let (_, at_outlet) = outlet_behind_shock(3.0, 3.0, 1.4);
        assert_eq!(shock_section(3.0, 0.99 * at_outlet, 1.4), None);
    }
}
