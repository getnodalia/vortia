// SPDX-License-Identifier: MIT OR Apache-2.0
//! What it takes to turn a rotor: the torque on the walls of each zone that turns and the power
//! that is, with the torque on the walls that stand still beside them.
//!
//! In a closed vessel with a steady flow both torques are the same: what the rotor gives to the
//! fluid, the vessel takes from it. How far they are from each other says how much of the answer
//! is still to come, or is lost in the mesh.

use std::f64::consts::PI;

use vortia_core::Vec3;
use vortia_fields::Turn;
use vortia_foamfile::{Dictionary, Entry, FoamFile, Value};
use vortia_mesh::PatchKind;

use crate::case::{Case, FieldValues};
use crate::error::{PostError, Result};
use crate::forces::{ForceReference, ForceReport};
use crate::history::History;
use crate::section::area_and_centre;

/// The torque about the axis on one wall, split into its two parts.
#[derive(Debug, Clone, PartialEq)]
pub struct WallTorque {
    pub patch: String,
    /// In the sense the rotor turns.
    pub pressure: f64,
    pub friction: f64,
}

impl WallTorque {
    pub fn total(&self) -> f64 {
        self.pressure + self.friction
    }
}

/// What the mean of a torque is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    Iterations(usize),
    /// A whole turn of the rotor, of a run that is followed in time.
    Turn,
}

/// The torque of the rotor over the last part of a run that recorded it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swinging {
    pub mean: f64,
    pub least: f64,
    pub most: f64,
    pub over: Over,
}

/// What the fluid that goes through a rotor takes from it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Through {
    /// In m³/s; for a metre along the axis in a 2D case.
    pub flow: f64,
    /// The total pressure it leaves with over the one it came in with, both means over what goes
    /// through and divided by the density, in m²/s².
    pub rise: f64,
}

impl Through {
    /// The height it could climb with that, in metres.
    pub fn head(&self) -> f64 {
        self.rise / GRAVITY
    }
}

/// Which way a rotor in a closed vessel pushes what is about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Away from the axis.
    Outwards,
    /// Along the axis: down and up in a case whose axis is `z`.
    Down,
    Up,
    /// Along an axis that is not upright.
    Along,
}

/// What leaves the cylinder the blades sweep by the side most of it does, less what comes back
/// through that side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pumped {
    /// In m³/s.
    pub flow: f64,
    pub way: Way,
}

/// How far past the blades' edges what they push is counted, over their diameter.
const PAST: f64 = 0.01;
/// The blades are the walls that get to this part of the radius.
const BLADES: f64 = 0.9;

const GRAVITY: f64 = 9.806_65;
/// How many iterations a mean is taken over, and how few there may be.
const LAST: usize = 500;
const FEWEST: usize = 100;
/// A torque that moves by less than this part stands still.
const STILL: f64 = 2.0e-3;

/// Whether what a solver writes one after the other are moments, not iterations.
fn in_time(application: Option<&str>) -> bool {
    matches!(application, Some("pimpleFoam" | "icoFoam"))
}

/// The walls that turn as one: those of a zone, or those with a turn of their own.
struct Rotor {
    name: String,
    turn: Turn,
    walls: Vec<String>,
}

impl Rotor {
    fn has(&self, wall: &str) -> bool {
        self.walls.iter().any(|w| w == wall)
    }
}

/// A rotor, and the torques about its axis.
///
/// In a 2D case torque and power are those of a metre along the axis. In an incompressible case
/// without a density they are divided by it.
#[derive(Debug, Clone, PartialEq)]
pub struct RotorReport {
    pub zone: String,
    /// In rad/s, never negative: torques are told in the sense it turns.
    pub speed: f64,
    /// Twice the farthest a turning wall reaches from the axis.
    pub diameter: f64,
    /// How long what turns is along the axis, when the case is not 2D.
    pub height: Option<f64>,
    pub density: Option<f64>,
    pub viscosity: Option<f64>,
    /// Whether torque and power are still to be multiplied by the density.
    pub per_unit_density: bool,
    /// How many times the mesh goes into the circle, when it is one passage of the wheel. All the
    /// figures are those of the whole wheel.
    pub passages: usize,
    /// What the fluid does to the walls that turn, and to those that do not.
    pub turning: Vec<WallTorque>,
    pub still: Vec<WallTorque>,
    /// Whether nothing comes in nor goes out.
    pub closed: bool,
    /// The torque of the laminar flow between two cylinders, when the case is that one.
    pub exact: Option<f64>,
    /// When the torque still swung at the end of the run: the walls above are of one moment of it.
    pub swinging: Option<Swinging>,
    /// Of the only rotor of an incompressible flow that comes in and goes out.
    pub through: Option<Through>,
    /// Of a rotor in a closed vessel in 3D.
    pub pumped: Option<Pumped>,
}

impl RotorReport {
    /// The flow number of an impeller: what it pushes over `N D³`.
    pub fn flow_number(&self) -> Option<f64> {
        let size = self.speed / (2.0 * PI) * self.diameter.powi(3);
        self.pumped.filter(|_| size > 0.0).map(|p| p.flow / size)
    }

    /// The power the fluid takes: negative when it gives it.
    pub fn taken(&self) -> Option<f64> {
        let density = match self.density {
            _ if self.per_unit_density => 1.0,
            density => density?,
        };
        self.through.map(|t| density * t.flow * t.rise)
    }

    /// The part of the power of the shaft the fluid leaves with, or in a turbine the part of what
    /// the fluid loses that gets to the shaft. `None` when both lose.
    pub fn efficiency(&self) -> Option<f64> {
        let (taken, power) = (self.taken()?, self.power());
        if taken > 0.0 && power > 0.0 {
            Some(taken / power)
        } else if taken < 0.0 && power < 0.0 {
            Some(power / taken)
        } else {
            None
        }
    }

    /// What the shaft must give to keep it turning: negative when the flow drives the rotor. The
    /// mean of it when it swings.
    pub fn torque(&self) -> f64 {
        self.swinging.map_or(self.moment(), |s| s.mean)
    }

    /// The same as the fields of this time have it.
    fn moment(&self) -> f64 {
        -self.turning.iter().map(WallTorque::total).sum::<f64>()
    }

    /// What the walls that stand still take, in the sense the rotor turns.
    pub fn held(&self) -> f64 {
        self.still.iter().map(WallTorque::total).sum()
    }

    pub fn power(&self) -> f64 {
        self.torque() * self.speed
    }

    pub fn is_two_dimensional(&self) -> bool {
        self.height.is_none()
    }

    /// Turns a second by the diameter squared, over the viscosity.
    pub fn reynolds(&self) -> Option<f64> {
        let nu = self.viscosity.filter(|nu| *nu > 0.0)?;
        Some(self.speed / (2.0 * PI) * self.diameter.powi(2) / nu)
    }

    /// The power over `ρ N³ D⁵`, or over `ρ N³ D⁴` for that of a metre. Not for a gas, whose
    /// density is not one.
    pub fn power_number(&self) -> Option<f64> {
        let density = match self.density {
            _ if self.per_unit_density => 1.0,
            density => density?,
        };
        let n = self.speed / (2.0 * PI);
        let size = self
            .diameter
            .powi(if self.is_two_dimensional() { 4 } else { 5 });
        Some(self.power() / (density * n.powi(3) * size))
    }

    /// How far the two torques are from each other, over that of the rotor. Only a closed vessel
    /// has to keep them the same.
    pub fn imbalance(&self) -> Option<f64> {
        let torque = self.moment();
        (self.closed && !self.still.is_empty() && torque != 0.0)
            .then(|| (self.held() - torque) / torque)
    }

    /// One row per wall.
    pub fn csv(&self) -> String {
        let mut out = String::from("zone,wall,turns,pressure torque,friction torque,torque\n");
        for (walls, turns) in [(&self.turning, "yes"), (&self.still, "no")] {
            for w in walls {
                out.push_str(&format!(
                    "{},{},{turns},{},{},{}\n",
                    crate::report::csv_text(&self.zone),
                    crate::report::csv_text(&w.patch),
                    w.pressure,
                    w.friction,
                    w.total()
                ));
            }
        }
        out
    }
}

impl Case {
    /// The rotors of the case at `time`, one for each zone that turns and one for the walls that
    /// share a turn of their own; none if it has none. The
    /// density is the one given, or `rho` in the properties of an incompressible fluid.
    pub fn rotors(&self, time: &str, density: Option<f64>) -> Result<Vec<RotorReport>> {
        if density.is_some_and(|rho| !(rho.is_finite() && rho > 0.0)) {
            return Err(PostError::Invalid(
                "the density must be a positive number".into(),
            ));
        }
        let rotors = self.turning_walls(time)?;
        rotors
            .iter()
            .map(|r| self.rotor(time, r, &rotors, density))
            .collect()
    }

    /// How the first rotor of the case turns.
    pub(crate) fn turn_of_rotor(&self, time: &str) -> Result<Option<Turn>> {
        Ok(self.turning_walls(time)?.first().map(|r| r.turn))
    }

    fn turning_walls(&self, time: &str) -> Result<Vec<Rotor>> {
        let mesh = self.mesh();
        let mut rotors: Vec<Rotor> = Vec::new();
        for zone in self.turning(time)? {
            let inside = |f: usize| {
                let cell = mesh.owner().get(f);
                cell.is_some_and(|c| zone.cells.binary_search(c).is_ok())
            };
            let moves = (mesh.patches().iter()).filter(|p| zone.turns(p) && p.faces().any(inside));
            rotors.push(Rotor {
                walls: moves.map(|p| p.name.clone()).collect(),
                name: zone.name,
                turn: zone.turn,
            });
        }
        for (patch, turn) in self.walls_that_turn(time)? {
            if rotors.iter().any(|r| r.has(&patch.name)) {
                continue;
            }
            match rotors.iter_mut().find(|r| r.turn == turn) {
                Some(rotor) => rotor.walls.push(patch.name.clone()),
                None => rotors.push(Rotor {
                    name: patch.name.clone(),
                    turn,
                    walls: vec![patch.name.clone()],
                }),
            }
        }
        rotors.retain(|r| r.turn.omega.norm() > 0.0);
        Ok(rotors)
    }

    fn rotor(
        &self,
        time: &str,
        rotor: &Rotor,
        rotors: &[Rotor],
        density: Option<f64>,
    ) -> Result<RotorReport> {
        let Turn { origin, omega } = rotor.turn;
        let speed = omega.norm();
        let axis = omega * (1.0 / speed);
        let mesh = self.mesh();
        let fluid = self.incompressible();
        let density = density.or(fluid.and_then(|f| f.1));
        let viscosity = fluid.map(|f| f.0);
        let reference = ForceReference {
            // What the coefficients of a gas ask for and nothing here uses.
            density: Some(density.unwrap_or(1.0)),
            centre: origin,
            ..ForceReference::default()
        };
        let (mut turning, mut still) = (Vec::new(), Vec::new());
        // The least and the most the two kinds of wall are away from the axis, and along it.
        let (mut near, mut far) = ([f64::MAX; 2], [0.0_f64; 2]);
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        let mut reached = Vec::new();
        for patch in mesh.patches() {
            if patch.kind != PatchKind::Wall || patch.size == 0 {
                continue;
            }
            let turns = rotor.has(&patch.name);
            // Another rotor takes its own.
            if !turns && rotors.iter().any(|r| r.has(&patch.name)) {
                continue;
            }
            let of: ForceReport =
                self.forces(time, std::slice::from_ref(&patch.name), &reference)?;
            let walls = if turns { &mut turning } else { &mut still };
            walls.push(WallTorque {
                patch: patch.name.clone(),
                pressure: of.pressure_moment.dot(axis),
                friction: of.viscous_moment.dot(axis),
            });
            for at in patch.faces().flat_map(|f| mesh.face_points(f)) {
                let arm: Vec3 = at - origin;
                let along = arm.dot(axis);
                let away = (arm - axis * along).norm();
                let k = usize::from(!turns);
                if let (Some(n), Some(f)) = (near.get_mut(k), far.get_mut(k)) {
                    *n = n.min(away);
                    *f = f.max(away);
                }
                if turns {
                    low = low.min(along);
                    high = high.max(along);
                    reached.push((away, along));
                }
            }
        }
        if turning.is_empty() {
            return Err(PostError::Invalid(format!(
                "no wall turns with the zone '{}'",
                rotor.name
            )));
        }
        let long = high - low;
        let flat = mesh.patches().iter().any(|p| p.kind == PatchKind::Empty);
        if flat && long > 0.0 {
            for wall in turning.iter_mut().chain(&mut still) {
                wall.pressure /= long;
                wall.friction /= long;
            }
        }
        // A passage stands for all of them.
        let passages =
            (mesh.passages(self.geometry())).map_err(|e| PostError::Invalid(e.to_string()))?;
        for wall in turning.iter_mut().chain(&mut still) {
            wall.pressure *= passages as f64;
            wall.friction *= passages as f64;
        }
        let closed = !mesh
            .patches()
            .iter()
            .any(|p| p.size > 0 && p.kind == PatchKind::Patch);
        // Two cylinders, one in the other, and nothing else.
        let round = |k: usize| match (near.get(k), far.get(k)) {
            (Some(&n), Some(&f)) if f > 0.0 && f - n < 1e-4 * f => Some(f),
            _ => None,
        };
        let laminar = self
            .field_names(time)?
            .iter()
            .all(|n| n != "nut" && n != "k");
        let exact = match (round(0), round(1), viscosity) {
            (Some(a), Some(b), Some(nu)) if flat && laminar && closed && b > a => {
                let (a, b) = (a * a, b * b);
                Some(4.0 * PI * nu * density.unwrap_or(1.0) * speed * a * b / (b - a))
            }
            _ => None,
        };
        let mut report = RotorReport {
            zone: rotor.name.clone(),
            speed,
            diameter: 2.0 * far.first().copied().unwrap_or(0.0),
            height: (!flat).then_some(long),
            density,
            viscosity,
            per_unit_density: fluid.is_some() && density.is_none(),
            passages,
            turning,
            still,
            closed,
            exact,
            swinging: None,
            through: None,
            pumped: None,
        };
        if closed && !flat {
            let blades =
                (reached.iter()).filter(|(away, _)| *away > 0.5 * BLADES * report.diameter);
            let ends = blades.fold([f64::MAX, f64::MIN], |[l, h], (_, along)| {
                [l.min(*along), h.max(*along)]
            });
            report.pumped = self.pumped(time, (origin, axis), ends, 0.5 * report.diameter);
            if let Some(pumped) = &mut report.pumped {
                pumped.flow *= passages as f64;
            }
        }
        if !closed && rotors.len() == 1 {
            report.through = self.through(time, passages as f64 / if flat { long } else { 1.0 });
        }
        report.swinging = self.swinging(time, (origin, axis), &report);
        Ok(report)
    }

    /// What blades that sweep the cylinder of this `radius` between two `ends` of the axis push out
    /// of it, and by which side: through its ends as the planes past them have it, and what is
    /// left through its round side, for no more can come in than goes out.
    fn pumped(
        &self,
        time: &str,
        (origin, axis): (Vec3, Vec3),
        ends: [f64; 2],
        radius: f64,
    ) -> Option<Pumped> {
        let Ok(FieldValues::Vector(u)) = self.field(time, "U") else {
            return None;
        };
        let out = |end: f64, normal: Vec3| -> Option<f64> {
            let at = origin + axis * end + normal * (PAST * 2.0 * radius);
            let (mut flow, mut met) = (0.0, false);
            for cut in self.slice(at, normal).ok()? {
                let Some((area, centre)) = area_and_centre(&cut.points) else {
                    continue;
                };
                if (centre - at).norm() < radius {
                    flow += u.get(cut.cell)?.dot(normal) * area;
                    met = true;
                }
            }
            (met && flow.is_finite()).then_some(flow)
        };
        let [low, high] = ends;
        let (back, ahead) = (out(low, axis * -1.0)?, out(high, axis)?);
        let way = |forward: bool| {
            let up = if forward { axis.z } else { -axis.z };
            match up {
                up if up > 0.999 => Way::Up,
                up if up < -0.999 => Way::Down,
                _ => Way::Along,
            }
        };
        [
            (back, way(false)),
            (ahead, way(true)),
            (-back - ahead, Way::Outwards),
        ]
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(flow, _)| *flow > 0.0)
        .map(|(flow, way)| Pumped { flow, way })
    }

    /// What goes through the case, times `scale`, and how much its total pressure rises.
    fn through(&self, time: &str, scale: f64) -> Option<Through> {
        let openings = self.openings(time).ok()?.openings;
        let side = |inwards: bool| {
            let (mut flow, mut carried) = (0.0, 0.0);
            for o in openings.iter().filter(|o| (o.flux < 0.0) == inwards) {
                flow += o.flux.abs();
                carried += o.flux.abs() * o.total_pressure?;
            }
            (flow > 0.0).then_some((flow, carried / flow))
        };
        let ((flow, before), (_, after)) = (side(true)?, side(false)?);
        let through = Through {
            flow: flow * scale,
            rise: after - before,
        };
        (through.flow.is_finite() && through.rise.is_finite()).then_some(through)
    }

    /// The last iterations of the torque, when a `forceCoeffs` recorded that of the same walls up
    /// to `time` and it did not stand still.
    fn swinging(
        &self,
        time: &str,
        (origin, axis): (Vec3, Vec3),
        report: &RotorReport,
    ) -> Option<Swinging> {
        let control = FoamFile::open(self.path().join("system/controlDict")).ok()?;
        let control = control.dictionary().ok()?.1;
        let mut walls: Vec<&str> = report.turning.iter().map(|w| w.patch.as_str()).collect();
        walls.sort_unstable();
        let triple = |v: &Value| match v.as_list()? {
            [x, y, z] => Some(Vec3::new(x.as_scalar()?, y.as_scalar()?, z.as_scalar()?)),
            _ => None,
        };
        let same = |d: &Dictionary| {
            let mut patches: Vec<&str> = d
                .value("patches")?
                .as_list()?
                .iter()
                .filter_map(Value::as_word)
                .collect();
            patches.sort_unstable();
            let about = d.value("CofR").and_then(triple)? - origin;
            let pitch = d.value("pitchAxis").and_then(triple)?;
            let away = (about - axis * about.dot(axis)).norm();
            let along = pitch.dot(axis).abs() / pitch.norm().max(f64::MIN_POSITIVE);
            (d.word("type") == Some("forceCoeffs")
                && patches == walls
                && away < 1e-6 * report.diameter
                && along > 0.999_999)
                .then_some(())
        };
        let (name, _) = control
            .dict("functions")?
            .entries()
            .find(|(_, e)| matches!(e, Entry::Dict(d) if same(d).is_some()))?;
        let record = History::read(self.path(), name).ok()?;
        let column = record.columns.iter().position(|c| c == "CmPitch")?;
        let seen = record.values.get(column)?;
        let ends = time.parse::<f64>().ok()?;
        let last = *seen.last().filter(|v| **v != 0.0)?;
        if record
            .times
            .last()
            .is_none_or(|t| (t - ends).abs() > 1e-9 * ends)
        {
            return None;
        }
        // The first half of a short run is still finding its way.
        let (n, over) = if in_time(control.word("application")) {
            let since = ends - 2.0 * PI / report.speed;
            // The first turn of all is still finding its way.
            let early = record.times.partition_point(|t| *t <= since * (1.0 + 1e-9));
            (
                seen.len().checked_sub(early).filter(|_| since > 0.0)?,
                Over::Turn,
            )
        } else {
            let n = LAST.min(seen.len() / 2);
            (n, Over::Iterations(n))
        };
        let least = if over == Over::Turn { 1 } else { FEWEST };
        let window = seen.get(seen.len() - n..).filter(|_| n >= least)?;
        // The torque goes with the coefficient, whatever that is over.
        let scale = report.moment() / last;
        let (mut least, mut most, mut sum) = (f64::MAX, f64::MIN, 0.0);
        for v in window.iter().map(|v| v * scale) {
            least = least.min(v);
            most = most.max(v);
            sum += v;
        }
        let mean = sum / n as f64;
        // What is still settling goes past its mean once: the last of it is the answer.
        let sides = window.iter().map(|v| v * scale > mean);
        let turns = sides.clone().zip(sides.skip(1)).filter(|(a, b)| a != b);
        (most - least > STILL * mean.abs() && turns.count() > 1).then_some(Swinging {
            mean,
            least,
            most,
            over,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rotor_and_its_fluid_share_what_the_shaft_gives() {
        let rotor = |moment: f64, rise: f64, density, per_unit_density| RotorReport {
            zone: "wheel".to_owned(),
            speed: 10.0,
            diameter: 0.2,
            height: Some(0.01),
            density,
            viscosity: None,
            per_unit_density,
            passages: 1,
            // What the fluid does to the walls: against the turn when they push it.
            turning: vec![WallTorque {
                patch: "rotor".to_owned(),
                pressure: -moment,
                friction: 0.0,
            }],
            still: vec![],
            closed: false,
            exact: None,
            swinging: None,
            through: Some(Through { flow: 0.01, rise }),
            pumped: None,
        };
        let part = |r: RotorReport| r.efficiency();
        let near = |a: Option<f64>, b: f64| (a.unwrap() - b).abs() < 1.0e-12;
        // A pump: 100 W at the shaft, 80 to the fluid.
        let pump = rotor(10.0, 8.0, Some(1000.0), false);
        assert!((pump.taken().unwrap() - 80.0).abs() < 1.0e-9);
        assert!((pump.through.unwrap().head() - 8.0 / GRAVITY).abs() < 1.0e-12);
        assert!(near(part(pump), 0.8));
        // The same over the density, and one whose density nobody knows.
        assert!(near(part(rotor(0.01, 8.0, None, true)), 0.8));
        assert_eq!(part(rotor(10.0, 8.0, None, false)), None);
        // A turbine: the fluid gives 100 W, 90 get to the shaft.
        assert!(near(part(rotor(-9.0, -10.0, Some(1000.0), false)), 0.9));
        // A brake, that the shaft turns and the fluid loses too.
        assert_eq!(part(rotor(10.0, -8.0, Some(1000.0), false)), None);
    }
}
