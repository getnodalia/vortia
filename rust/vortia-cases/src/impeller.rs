// SPDX-License-Identifier: MIT OR Apache-2.0
//! The wheel of a centrifugal fan or pump: blades that curve from an inner circle to an outer one
//! between two discs, alone or in a casing that grows around it as a spiral. Incompressible and
//! steady.
//!
//! The fluid around the blades is solved in a frame that turns with them (`MRFProperties`). Alone,
//! every passage has the same flow and that is what happens. In a casing the blades stay where they
//! are drawn, so the answer is that of this position of them before the tongue.
//!
//! Since every passage of a wheel alone has the same flow, one is enough: from half way to the blade
//! before to half way to the one after, with sides that turn into each other (`cyclic`, `transform
//! rotational`).
//!
//! The floor of the space between the discs is flat and the roof comes down from the height of the
//! entry to that of the exit. A section is one cell high, and what flows slides along both. Whole,
//! there are cells from one to the other, and both turn with the blades and hold the fluid. The
//! fluid comes in along the radius in both, without turning: what a real one loses as it turns from
//! the axis is not counted.

use std::f64::consts::PI;

use vortia_core::Vec3;
use vortia_foamfile::{Entry, RawCellZone, RawPolyMesh, Value};
use vortia_mesh::tri2d::{self, Extrusion, INNER, Layers, Options, Region, Segment, Stack, Turned};

use crate::duct::{Eddies, EddyModel, Relaxation, settings, without_heat};
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::{MAX_CELLS, count, size};

/// Up to this `y⁺` the mesh resolves the wall; above it wall functions stand for the layer.
const RESOLVED: f64 = 5.0;
/// The least `y⁺` the wall functions of the realizable k-ε model hold at.
const WALL_FUNCTIONS: f64 = 30.0;
/// How much each layer grows away from a blade, and from a disc.
const GROWTH: f64 = 1.25;
/// The most layers on a wall.
const MOST_LAYERS: usize = 40;
/// Where the fluid comes in, over the radius the blades start at.
const ENTRY: f64 = 0.5;
/// Where it leaves a wheel without a casing, over the radius of the wheel.
const EXIT: f64 = 1.5;
/// The edge of what turns, over the radius of a wheel without a casing.
const EDGE: f64 = 1.05;
/// Where the tongue of a casing is, in radians from where its spiral ends.
const TONGUE: f64 = 0.45;

/// The patches of the case.
pub const WHEEL: &str = "rotor";
pub const CASING: &str = "casing";
const INLET: &str = "inlet";
const OUTLET: &str = "outlet";
/// The two sides of a flat section, and the floor and the roof the fluid slides along.
const SECTION: &str = "frontAndBack";
const AROUND: &str = "around";
/// The two sides of a passage: the second is ahead when the wheel turns to the left.
const SIDES: [&str; 2] = ["side1", "side2"];
/// The zone of the cells that turn.
const ZONE: &str = "turning";

/// The wheel of a centrifugal fan or pump.
#[derive(Debug, Clone, PartialEq)]
pub struct Impeller {
    /// Of the circle the blades start at, in metres.
    pub inlet_diameter: f64,
    /// Of the wheel, in metres.
    pub outlet_diameter: f64,
    /// Between its discs where the blades start, and at the exit.
    pub inlet_height: f64,
    pub outlet_height: f64,
    pub blades: usize,
    /// The angle of a blade with the circle it crosses, in degrees, at each end. Under 90 it leans
    /// back, away from the sense it turns in; over 90, forward.
    pub inlet_angle: f64,
    pub outlet_angle: f64,
    pub blade_thickness: f64,
    /// Revolutions per minute, to the left seen from above; negative turns to the right, with the
    /// blades and the casing mirrored.
    pub rpm: f64,
    /// What goes through it, in m³/s. With `inlet_pressure`, what it is thought to be: the start
    /// of the calculation, and what a casing is made to fit.
    pub flow: f64,
    /// The total pressure where the fluid comes in, over the pressure where it leaves, in Pa. The
    /// flow is then what the wheel makes of it.
    pub inlet_pressure: Option<f64>,
    /// Kinematic viscosity, in m²/s.
    pub viscosity: f64,
    /// In kg/m³.
    pub density: f64,
    /// The `y⁺` of the first cell.
    pub y_plus: f64,
    pub model: EddyModel,
    /// Cells across the wheel, away from the walls.
    pub cells: usize,
    /// Solves the space between the discs from one to the other, and not a section.
    pub whole: bool,
    /// Solves one of the passages between the blades, which all have the same flow. Not in a casing.
    pub passage: bool,
    /// `None` lets the fluid leave all around.
    pub casing: Option<Casing>,
}

/// A casing that grows around the wheel as a spiral and ends in a straight duct.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Casing {
    /// How far its wall is from the axis where the spiral starts, by the tongue, and where it
    /// ends, in metres.
    pub start: f64,
    pub end: f64,
    /// Its height where it ends: it grows out to there from that of the wheel's exit.
    pub height: f64,
    /// The length of the duct, in metres.
    pub duct: f64,
}

impl Default for Impeller {
    /// The pump wheel of Pedersen, Larsen and Jacobsen (*Journal of Fluids Engineering* 125, 2003)
    /// in water at the flow it was made for.
    fn default() -> Self {
        Self {
            inlet_diameter: 0.077,
            outlet_diameter: 0.19,
            inlet_height: 0.0138,
            outlet_height: 0.0058,
            blades: 6,
            inlet_angle: 19.7,
            outlet_angle: 18.4,
            blade_thickness: 0.003,
            rpm: 725.0,
            flow: 3.06e-3,
            inlet_pressure: None,
            viscosity: 1.0e-6,
            density: 998.0,
            y_plus: 30.0,
            model: EddyModel::KOmegaSst,
            cells: 100,
            whole: false,
            passage: false,
            casing: None,
        }
    }
}

/// The radii of the case, from the entry out, once its sizes are known to fit in each other.
struct Radii {
    entry: f64,
    inner: f64,
    outer: f64,
    /// Of what turns.
    edge: f64,
    exit: f64,
}

impl Impeller {
    /// Sets one number by its name: `inlet-diameter`, `outlet-diameter`, `inlet-height`,
    /// `outlet-height`, `blades`, `inlet-angle`, `outlet-angle`, `blade-thickness`, `rpm`, `flow`,
    /// `inlet-pressure` (its total, over the pressure of the exit; the flow follows from it),
    /// `viscosity`, `density`, `y-plus`, `realizable-k-epsilon` (1 takes that model, 0 k-ω SST),
    /// `cells`, `whole` (1 solves the space between the discs), `passage` (1 solves one of those
    /// between the blades); `casing` (1 puts one that fits
    /// the flow) and after it `casing-start`, `casing-end`, `casing-height`, `duct-length`.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        let before = self.clone();
        match name {
            "inlet-diameter" => self.inlet_diameter = value,
            "outlet-diameter" => self.outlet_diameter = value,
            "inlet-height" => self.inlet_height = value,
            "outlet-height" => self.outlet_height = value,
            "blades" => self.blades = crate::whole(name, value)?,
            "inlet-angle" => self.inlet_angle = value,
            "outlet-angle" => self.outlet_angle = value,
            "blade-thickness" => self.blade_thickness = value,
            "rpm" => self.rpm = value,
            "flow" => self.flow = value,
            "inlet-pressure" => self.inlet_pressure = Some(value),
            "viscosity" => self.viscosity = value,
            "density" => self.density = value,
            "y-plus" => self.y_plus = value,
            "realizable-k-epsilon" => {
                self.model = if value == 0.0 {
                    EddyModel::KOmegaSst
                } else {
                    EddyModel::RealizableKEpsilon
                }
            }
            "cells" => self.cells = crate::whole(name, value)?,
            "whole" => self.whole = value != 0.0,
            "passage" => self.passage = value != 0.0,
            "casing" => self.set_casing(value != 0.0),
            _ => match (&mut self.casing, name) {
                (Some(casing), "casing-start") => casing.start = value,
                (Some(casing), "casing-end") => casing.end = value,
                (Some(casing), "casing-height") => casing.height = value,
                (Some(casing), "duct-length") => casing.duct = value,
                _ => return Err(crate::unknown(name, "a centrifugal fan or pump")),
            },
        }
        self.keep_fitting(&before);
        Ok(())
    }

    /// Puts a casing that fits the flow around the wheel, or takes it away.
    pub fn set_casing(&mut self, casing: bool) {
        if casing != self.casing.is_some() {
            self.casing = casing.then(|| self.fitting());
        }
    }

    /// After a change to the wheel `before`, a casing that fitted that one is made to fit this.
    pub fn keep_fitting(&mut self, before: &Self) {
        if self.casing.is_some() && self.casing == Some(before.fitting()) {
            self.casing = Some(self.fitting());
        }
    }

    /// The casing the fluid goes round in as it left the wheel, with nothing to push it on nor
    /// hold it back: `r c` stays the same, so what crosses its exit is the integral of `r c / r`
    /// over it. A twentieth of the diameter clears the wheel. It ends where that takes at the
    /// height of the wheel, or, when that is farther than 1.65 times its start, there or as near to
    /// it as its height can grow gently enough.
    pub fn fitting(&self) -> Casing {
        let outer = 0.5 * self.outlet_diameter;
        let start = 1.1 * outer;
        let edge = 0.5 * (outer + start);
        let tip = self.tip_speed();
        // Euler's triangle at the exit, with the slip of Wiesner (1967).
        let angle = self.outlet_angle.to_radians();
        let slip = 1.0 - angle.sin().abs().sqrt() / (self.blades.max(1) as f64).powf(0.7);
        let out = self.flow / (2.0 * PI * outer * self.outlet_height);
        // Not `clamp`, which panics when a size makes no sense yet.
        let round = (slip * tip - out / angle.tan())
            .max(0.2 * tip)
            .min(2.0 * tip);
        // What the integral of the height over the radius must be.
        let needed = self.flow / (round * outer);
        let slope = |ratio: f64| {
            let more = needed - self.outlet_height * ratio.ln();
            more.max(0.0) / (start * ratio - start - edge * ratio.ln())
        };
        let mut ratio = (needed / self.outlet_height).exp().clamp(1.25, 1.65);
        while slope(ratio) > 0.5 && ratio < 3.9 {
            ratio += 0.05;
        }
        let (end, slope) = (start * ratio, slope(ratio));
        Casing {
            start: rounded(start),
            end: rounded(end),
            height: rounded(self.outlet_height + slope * (end - edge)),
            duct: rounded(self.outlet_diameter),
        }
    }

    /// The speed of the wheel, in rad/s.
    pub fn omega(&self) -> f64 {
        self.rpm * PI / 30.0
    }

    /// The speed of its edge, in m/s.
    pub fn tip_speed(&self) -> f64 {
        0.5 * self.omega().abs() * self.outlet_diameter
    }

    /// Whether the case has no third dimension: a section of the same height everywhere.
    fn is_flat(&self) -> bool {
        !self.whole
            && self.inlet_height == self.outlet_height
            && (self.casing.as_ref()).is_none_or(|c| c.height == self.outlet_height)
    }

    /// The height of the space between the discs at a radius, and past them.
    fn height(&self, r: f64) -> f64 {
        if let Some(casing) = &self.casing {
            let edge = 0.25 * self.outlet_diameter + 0.5 * casing.start;
            if r > edge {
                let part = ((r - edge) / (casing.end - edge)).min(1.0);
                return self.outlet_height + part * (casing.height - self.outlet_height);
            }
        }
        let (inner, outer) = (0.5 * self.inlet_diameter, 0.5 * self.outlet_diameter);
        let part = ((r - inner) / (outer - inner)).clamp(0.0, 1.0);
        self.inlet_height + part * (self.outlet_height - self.inlet_height)
    }

    fn eddies(&self) -> Eddies {
        if self.y_plus <= RESOLVED {
            Eddies::Resolved
        } else {
            Eddies::WallFunctions
        }
    }

    /// The cosine of the angle of the blades at a radius. A blade is an arc of a circle: along it
    /// `r cos β` goes with `r²`, so it is never flatter than at one of its ends.
    fn cosine(&self, r: f64) -> f64 {
        let (inner, outer) = (0.5 * self.inlet_diameter, 0.5 * self.outlet_diameter);
        let [first, last] = [(inner, self.inlet_angle), (outer, self.outlet_angle)]
            .map(|(r, angle)| r * angle.to_radians().cos());
        let part = (r * r - inner * inner) / (outer * outer - inner * inner);
        (first + part * (last - first)) / r
    }

    fn radii(&self) -> Result<Radii> {
        let invalid = |text: &str| Err(CaseError::Invalid(text.into()));
        let outer = 0.5 * size("the wheel's diameter", self.outlet_diameter, 1.0e3)?;
        let inner = 0.5 * size("the inlet diameter", self.inlet_diameter, 1.0e3)?;
        if inner > 0.95 * outer {
            return invalid("the blades must start inside nine tenths and a half of the wheel");
        }
        for (name, angle) in [
            ("the inlet angle of the blades", self.inlet_angle),
            ("the outlet angle of the blades", self.outlet_angle),
        ] {
            if !(8.0..=172.0).contains(&angle) {
                return Err(CaseError::Invalid(format!(
                    "{name} must be between 8 and 172 degrees, not {angle}"
                )));
            }
        }
        let thickness = size("the blades' thickness", self.blade_thickness, 1.0e3)?;
        count("the blades", self.blades, 2, 100)?;
        if self.passage && self.casing.is_some() {
            return invalid(
                "in a casing no two passages have the same flow: solve the whole wheel, or take the casing away",
            );
        }
        let taken = |r: f64| {
            let sine = (1.0 - self.cosine(r).powi(2)).max(0.0).sqrt();
            thickness * self.blades as f64 / (sine * 2.0 * PI * r)
        };
        if taken(inner) > 0.6 || taken(outer) > 0.6 || thickness > 0.2 * (outer - inner) {
            return invalid(
                "the blades leave too little room for the fluid: use fewer or thinner ones",
            );
        }
        let (edge, exit) = match &self.casing {
            None => (EDGE * outer, EXIT * outer),
            Some(casing) => {
                let start = size("the start of the casing", casing.start, 1.0e3)?;
                let end = size("the end of the casing", casing.end, 1.0e3)?;
                let height = size("the height of the casing", casing.height, 1.0e3)?;
                size("the length of the duct", casing.duct, 1.0e4)?;
                if start < 1.03 * outer {
                    return invalid(
                        "the casing must leave some room around the wheel: a thirtieth of its radius at least",
                    );
                }
                if end < 1.15 * start || end > 4.0 * start {
                    return invalid(
                        "the casing must end farther out than it starts: between 1.15 and 4 times as far",
                    );
                }
                if height < 0.999 * self.outlet_height || height - self.outlet_height > end - outer
                {
                    return invalid(
                        "the casing must be at least as high as the exit of the wheel, and rise less than it grows",
                    );
                }
                (0.5 * (outer + start), end)
            }
        };
        Ok(Radii {
            entry: ENTRY * inner,
            inner,
            outer,
            edge,
            exit,
        })
    }

    /// How far a blade leans back, in radians, over the last `dr` before a radius: the integral of
    /// `cot β / r`, by Simpson's rule.
    fn lean(&self, r: f64, dr: f64) -> f64 {
        let [a, m, b] = [r - dr, r - 0.5 * dr, r].map(|r| {
            let c = self.cosine(r);
            c / (1.0 - c * c).max(1.0e-4).sqrt() / r
        });
        dr * (a + 4.0 * m + b) / 6.0
    }

    /// The outline of the blade whose inner end is at the angle `from`, cut every `step`: its nose
    /// is round and its tail is cut square.
    fn blade(&self, radii: &Radii, from: f64, step: f64) -> Vec<[f64; 2]> {
        let half = 0.5 * self.blade_thickness;
        let cosine = self.cosine(radii.outer);
        let sine = (1.0 - cosine * cosine).max(0.0).sqrt();
        // The nose touches the inner circle, and the farther corner of the tail the outer one.
        let start = radii.inner + half;
        let end = (radii.outer.powi(2) - (half * sine).powi(2))
            .max(0.0)
            .sqrt()
            - half * cosine.abs();
        let long = (end - start) / sine.clamp(0.1, 1.0);
        let pieces = ((long / step).ceil() as usize).clamp(8, 4000);
        let mut angle = from;
        let mut middle = Vec::with_capacity(pieces + 1);
        let dr = (end - start) / pieces as f64;
        for i in 0..=pieces {
            let r = start + dr * i as f64;
            if i > 0 {
                angle -= self.lean(r, dr);
            }
            // The direction of the blade at this radius, outwards.
            let c = self.cosine(r);
            let s = (1.0 - c * c).max(0.0).sqrt();
            let (sin, cos) = angle.sin_cos();
            let along = [s * cos + c * sin, s * sin - c * cos];
            middle.push(([r * cos, r * sin], along));
        }
        let aside = |(p, d): &([f64; 2], [f64; 2]), by: f64| [p[0] + by * d[1], p[1] - by * d[0]];
        let mut outline: Vec<[f64; 2]> = middle.iter().map(|m| aside(m, half)).collect();
        outline.extend(middle.iter().rev().map(|m| aside(m, -half)));
        if let Some((p, d)) = middle.first() {
            let steps = ((PI * half / step).ceil() as usize).clamp(6, 60);
            for i in 1..steps {
                let (s, c) = (PI * i as f64 / steps as f64).sin_cos();
                // From the side on the right, seen along the blade, round the back to the left.
                outline.push([
                    p[0] - half * (c * d[1] + s * d[0]),
                    p[1] + half * (c * d[0] - s * d[1]),
                ]);
            }
        }
        outline
    }

    /// One passage: the space around the first blade, half a turn between two of them to each side.
    /// Its sides go along with the blades, and straight out before and past them.
    fn one_passage(&self, radii: &Radii, step: f64) -> Region {
        let half = PI / self.blades as f64;
        let at = |r: f64, angle: f64| {
            let (s, c) = angle.sin_cos();
            [r * c, r * s]
        };
        let pieces = (((radii.outer - radii.inner) / (0.5 * step)).ceil() as usize).clamp(16, 4000);
        let dr = (radii.outer - radii.inner) / pieces as f64;
        let mut line = vec![(radii.entry, 0.0)];
        let mut angle = 0.0;
        for i in 0..=pieces {
            let r = radii.inner + dr * i as f64;
            if i > 0 {
                angle -= self.lean(r, dr);
            }
            line.push((r, angle));
        }
        line.extend([(radii.edge, angle), (radii.exit, angle)]);
        let side =
            |by: f64| -> Vec<[f64; 2]> { line.iter().map(|&(r, a)| at(r, a + by)).collect() };
        let arc = |r: f64, middle: f64| -> Vec<[f64; 2]> {
            let n = ((2.0 * half * r / step).ceil() as usize).max(48_usize.div_ceil(self.blades));
            let part = |i: usize| 2.0 * i as f64 / n as f64 - 1.0;
            (0..=n).map(|i| at(r, middle + half * part(i))).collect()
        };
        let back = |mut points: Vec<[f64; 2]>| {
            points.reverse();
            points
        };
        let [first, second] = SIDES;
        let mut blade = self.blade(radii, 0.0, step);
        blade.extend(blade.first().copied());
        Region {
            loops: vec![
                vec![
                    segment(side(-half), first, "cyclic"),
                    segment(arc(radii.exit, angle), OUTLET, "patch"),
                    segment(back(side(half)), second, "cyclic"),
                    segment(back(arc(radii.entry, 0.0)), INLET, "patch"),
                ],
                vec![segment(arc(radii.edge, angle), ZONE, INNER)],
                vec![segment(blade, WHEEL, "wall")],
            ],
        }
    }

    /// How many times what is solved goes into the wheel.
    pub fn times(&self) -> usize {
        if self.passage { self.blades } else { 1 }
    }

    /// The region between the entry and the exit, the wheel turning to the left.
    fn region(&self, radii: &Radii, step: f64) -> Region {
        if self.passage {
            return self.one_passage(radii, step);
        }
        let circle = |r: f64, name: &str, kind: &str| {
            let n = ((2.0 * PI * r / step).ceil() as usize).max(48);
            let at = |i: usize| {
                let (s, c) = (2.0 * PI * (i % n) as f64 / n as f64).sin_cos();
                [r * c, r * s]
            };
            vec![segment((0..=n).map(at).collect(), name, kind)]
        };
        let mut loops = vec![match &self.casing {
            None => circle(radii.exit, OUTLET, "patch"),
            Some(casing) => casing.outline(step),
        }];
        loops.push(circle(radii.entry, INLET, "patch"));
        loops.push(circle(radii.edge, ZONE, INNER));
        for i in 0..self.blades {
            let mut outline = self.blade(radii, 2.0 * PI * i as f64 / self.blades as f64, step);
            outline.extend(outline.first().copied());
            loops.push(vec![segment(outline, WHEEL, "wall")]);
        }
        Region { loops }
    }

    /// The thickness of the first layer on a wall, and how many make up `room` at the same growth
    /// or get to cells of `largest`.
    fn layers(&self, room: f64, largest: f64) -> Result<(f64, usize)> {
        // The friction of a plate as long as the wheel is wide, at the speed the fluid goes over
        // the blades with.
        let long = self.outlet_diameter;
        let crossing = self.flow / (PI * long * self.outlet_height);
        let speed = (crossing / self.outlet_angle.to_radians().sin()).max(0.3 * self.tip_speed());
        let y = size("y-plus", self.y_plus, 1.0e4)?;
        let reynolds = (speed * long / self.viscosity).max(1.0e3);
        let first = crate::airfoil::first_height(y, reynolds, long).min(0.5 * largest);
        let (mut n, mut height, mut total) = (1, first, first);
        while height * GROWTH < largest && total + height * GROWTH < room {
            height *= GROWTH;
            total += height;
            n += 1;
        }
        Ok((first, n.min(MOST_LAYERS)))
    }

    /// Where the layers between the two discs start and end, over its height.
    fn levels(&self, largest: f64) -> Result<Vec<f64>> {
        let half = 0.5 * self.outlet_height;
        let (first, n) = self.layers(half, largest)?;
        let mut levels = vec![0.0];
        let mut z = 0.0;
        let mut height = first;
        for _ in 0..n {
            z += height;
            height *= GROWTH;
            levels.push(z);
        }
        // Equal cells in what is left, and all of them stretched to end in the middle.
        let last = height / GROWTH;
        while z + 0.5 * last < half && levels.len() < 1000 {
            z += last;
            levels.push(z);
        }
        let mut whole: Vec<f64> = levels.iter().map(|l| 0.5 * l / z).collect();
        whole.extend(levels.iter().rev().skip(1).map(|l| 1.0 - 0.5 * l / z));
        Ok(whole)
    }

    fn mesh(&self, radii: &Radii) -> Result<RawPolyMesh> {
        let across = count("the cells across the wheel", self.cells, 40, 4000)?;
        let step = self.outlet_diameter / across as f64;
        // Between two blades by their inner ends.
        let gap = 2.0 * PI * radii.inner / self.blades as f64 * self.inlet_angle.to_radians().sin()
            - self.blade_thickness;
        let (first, layers) = self.layers(
            (0.3 * gap).min(0.6 * (radii.edge - radii.outer)),
            0.8 * step,
        )?;
        let mut options = Options::new(
            step,
            Extrusion::Planar {
                thickness: self.outlet_height,
            },
        );
        options.max_size = 2.5 * step;
        options.max_cells = MAX_CELLS as usize;
        options.layers = Some(Layers {
            first,
            growth: GROWTH,
            count: layers,
        });
        options.turned = self.passage.then(|| Turned {
            patches: SIDES.map(str::to_owned),
            angle: 2.0 * PI / self.blades as f64,
        });
        let mesh_error = |e: vortia_mesh::MeshError| CaseError::Mesh(e.to_string());
        let region = self.region(radii, step);
        let mut raw = if self.is_flat() {
            tri2d::mesh(&region, &options).map_err(mesh_error)?
        } else {
            let levels = if self.whole {
                self.levels(step)?
            } else {
                vec![0.0, 1.0]
            };
            let sliding = (AROUND, "symmetry");
            let stack = Stack {
                levels: &levels,
                height: &|p| self.height(p[0].hypot(p[1])),
                patches: &match (self.whole, &self.casing) {
                    (false, _) => [sliding, sliding],
                    (true, None) => [(WHEEL, "wall"), sliding],
                    (true, Some(_)) => [(WHEEL, "wall"), (CASING, "wall")],
                },
                of: &|p| usize::from(p[0].hypot(p[1]) > radii.outer),
            };
            tri2d::stack(&region, &options, &stack).map_err(mesh_error)?
        };
        if self.rpm < 0.0 {
            // The mirror image: the faces are gone round the other way.
            for p in &mut raw.points {
                p.y = -p.y;
            }
            for w in 0..raw.faces.offsets.len().saturating_sub(1) {
                if let (Some(&a), Some(&b)) =
                    (raw.faces.offsets.get(w), raw.faces.offsets.get(w + 1))
                    && let Some(face) = raw.faces.points.get_mut(a..b)
                {
                    face.reverse();
                }
            }
        }
        let [first, second] = SIDES;
        for patch in &mut raw.patches {
            let other = match patch.name.as_str() {
                name if name == first => second,
                name if name == second => first,
                _ => continue,
            };
            let vector = |v: [i64; 3]| Value::List(v.map(Value::Label).to_vec());
            for (key, value) in [
                ("neighbourPatch", Value::Word(other.to_owned())),
                ("transform", Value::Word("rotational".to_owned())),
                ("rotationAxis", vector([0, 0, 1])),
                ("rotationCentre", vector([0, 0, 0])),
            ] {
                patch.dict.set(key, Entry::Values(vec![value]));
            }
        }
        raw.cell_zones = vec![RawCellZone {
            name: ZONE.to_owned(),
            cells: inside(&raw, radii.edge),
        }];
        Ok(raw)
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let density = size("the density", self.density, 1.0e5)?;
        let flow = size("the flow", self.flow, 1.0e6)?;
        if let Some(p) = self.inlet_pressure
            && !(p.is_finite() && p.abs() <= 1.0e9)
        {
            return Err(CaseError::Invalid(format!(
                "the total pressure at the inlet must be a number of pascals under 1e9, not {p}"
            )));
        }
        size("the speed of the wheel", self.rpm.abs(), 1.0e7)?;
        size("the inlet height", self.inlet_height, 1.0e3)?;
        size("the outlet height", self.outlet_height, 1.0e3)?;
        if self.model == EddyModel::RealizableKEpsilon && self.y_plus < WALL_FUNCTIONS {
            return Err(CaseError::Invalid(
                "the realizable k-epsilon model needs wall functions: ask for a y-plus of 30 or more".into(),
            ));
        }
        let radii = self.radii()?;
        let raw = self.mesh(&radii)?;
        let come_in = flow / (2.0 * PI * radii.entry * self.height(radii.entry));

        // Eddies of a twentieth of the speed the fluid comes in with and a tenth of the height.
        let k = 1.5 * (0.05 * come_in).powi(2);
        let omega = k.sqrt() / (0.09_f64.powf(0.25) * 0.1 * self.height(radii.entry));
        let epsilon = 0.09 * k * omega;
        let given = |v: &str| format!("type            fixedValue;\nvalue           {v};");
        let leaving = |v: f64| {
            format!(
                "type            inletOutlet;\ninletValue      uniform {v};\nvalue           uniform {v};"
            )
        };
        let wall =
            |kind: &str, v: f64| format!("type            {kind};\nvalue           uniform {v};");
        let zero = "type            zeroGradient;".to_owned();
        let calculated = wall("calculated", 0.0);
        let (second, second_start, second_wall, dims) = match self.model {
            EddyModel::KOmegaSst => ("0/omega", omega, "omegaWallFunction", "[0 0 -1 0 0 0 0]"),
            EddyModel::RealizableKEpsilon => (
                "0/epsilon",
                epsilon,
                "epsilonWallFunction",
                "[0 2 -3 0 0 0 0]",
            ),
        };
        let k_wall = if self.eddies() == Eddies::Resolved {
            given("uniform 1e-12")
        } else {
            wall("kqRWallFunction", k)
        };
        let coming_in = towards_the_axis(&raw, flow / self.times() as f64)?;
        let (inlet_u, inlet_p) = match self.inlet_pressure {
            None => (given(&coming_in), zero.clone()),
            Some(p) => (
                format!("type            pressureInletVelocity;\nvalue           {coming_in};"),
                format!(
                    "type            totalPressure;\np0              uniform {0};\nvalue           uniform {0};",
                    p / density
                ),
            ),
        };
        // What comes back into the duct, when it does, comes straight and from still fluid. All
        // around a wheel the fluid leaves turning, and its pressure is given as it is.
        let (outlet_u, outlet_p) = if self.casing.is_some() {
            (
                "type            pressureInletOutletVelocity;\nvalue           uniform (0 0 0);".to_owned(),
                "type            totalPressure;\np0              uniform 0;\nvalue           uniform 0;".to_owned(),
            )
        } else {
            (zero.clone(), given("uniform 0"))
        };
        let mut files = vec![
            self.field(
                "0/U",
                "[0 1 -1 0 0 0 0]",
                "(0 0 0)",
                [&inlet_u, &outlet_u, &given("uniform (0 0 0)")],
            ),
            self.field("0/p", "[0 2 -2 0 0 0 0]", "0", [&inlet_p, &outlet_p, &zero]),
            self.field(
                "0/k",
                "[0 2 -2 0 0 0 0]",
                &k.to_string(),
                [&given(&format!("uniform {k}")), &leaving(k), &k_wall],
            ),
            self.field(
                second,
                dims,
                &second_start.to_string(),
                [
                    &given(&format!("uniform {second_start}")),
                    &leaving(second_start),
                    &wall(second_wall, second_start),
                ],
            ),
            self.field(
                "0/nut",
                "[0 2 -1 0 0 0 0]",
                &(k / omega).to_string(),
                [&calculated, &calculated, &wall("nutkWallFunction", 0.0)],
            ),
            File {
                path: "constant/MRFProperties",
                text: format!(
                    "{}// The cells that turn with the wheel, and its walls with them: {} rpm.\nwheel\n{{\n    cellZone        {ZONE};\n    active          yes;\n    nonRotatingPatches ({});\n    origin          (0 0 0);\n    axis            (0 0 1);\n    omega           {};\n}}\n",
                    header("dictionary", "constant", "MRFProperties"),
                    self.rpm,
                    if self.casing.is_some() { CASING } else { "" },
                    self.omega()
                ),
            },
        ];
        // Past the tongue the flow turns on itself when little goes through, and at 0.9 it grows
        // without limit.
        let relax = Relaxation {
            pressure: 1.0,
            velocity: if self.casing.is_some() { 0.7 } else { 0.9 },
            eddies: 0.8,
            steep_mesh: false,
        };
        // Behind the blades some cells are never still, long after the torque is.
        let level = "    // Ends when the torque no longer moves by more than this part.\n    forcesControl\n    {\n        change          0.01;\n        swinging        yes;\n        iterations      300;\n    }\n";
        let fluid = settings((self.eddies(), self.model), (nu, 1.0, 1.0), &relax, level);
        files.extend(fluid.into_iter().map(|f| without_heat(f, density)));
        let record = crate::unsteady::force_record(
            crate::FORCE_RECORD,
            &[WHEEL.to_owned()],
            ((1.0, 0.0), self.tip_speed()),
            radii.outer,
            2.0 * PI * radii.outer * self.outlet_height,
        );
        if let Some(control) = files.iter_mut().find(|f| f.path == "system/controlDict") {
            control
                .text
                .push_str(&format!("\nfunctions\n{{\n{record}}}\n"));
        }
        Ok(FileSet {
            files,
            block_mesh_dict: String::new(),
            raw_mesh: Some(raw),
            solid_mesh: None,
            application: "simpleFoam",
        })
    }

    /// One field: what it starts as, and its conditions where the fluid comes in, where it leaves
    /// and on the walls.
    fn field(
        &self,
        path: &'static str,
        dims: &str,
        start: &str,
        [inlet, outlet, wall]: [&str; 3],
    ) -> File {
        let class = if path == "0/U" {
            "volVectorField"
        } else {
            "volScalarField"
        };
        let mut patches = vec![(INLET, inlet), (OUTLET, outlet), (WHEEL, wall)];
        if self.passage {
            patches.extend(SIDES.map(|side| (side, "type            cyclic;")));
        }
        if self.casing.is_some() {
            patches.push((CASING, wall));
        }
        if self.is_flat() {
            patches.push((SECTION, "type            empty;"));
        } else if !self.whole || self.casing.is_none() {
            patches.push((AROUND, "type            symmetry;"));
        }
        let mut text = format!(
            "{}dimensions      {dims};\n\ninternalField   uniform {start};\n\nboundaryField\n{{\n",
            header(class, "", path.trim_start_matches("0/"))
        );
        for (patch, condition) in patches {
            let condition = condition.replace('\n', "\n        ");
            text.push_str(&format!(
                "    {patch}\n    {{\n        {condition}\n    }}\n"
            ));
        }
        text.push_str("}\n");
        File { path, text }
    }
}

impl Casing {
    /// Its outline, the wheel turning to the left: up the outer wall of the duct, back down the
    /// inner one to the tongue, and round the spiral.
    fn outline(&self, step: f64) -> Vec<Segment> {
        let growth = (self.end / self.start).ln() / (2.0 * PI);
        let at = |angle: f64| {
            let r = self.start * (growth * angle).exp();
            [r * angle.cos(), r * angle.sin()]
        };
        let [x, y] = at(TONGUE);
        // The tongue is as thick as the clearance is wide by the start of the spiral, or less.
        let half = 0.015 * self.start;
        let wall = x + 2.0 * half;
        let mut walls = vec![[wall, self.duct.max(2.0 * y)], [wall, y]];
        for i in 1..8 {
            let (s, c) = (PI * f64::from(i) / 8.0).sin_cos();
            walls.push([x + half + half * c, y - half * s]);
        }
        let turn = 2.0 * PI - TONGUE;
        let n = ((turn * self.end / step).ceil() as usize).max(48);
        walls.extend((0..=n).map(|i| at(TONGUE + turn * i as f64 / n as f64)));
        let top = self.duct.max(2.0 * y);
        walls.push([self.end, top]);
        vec![
            segment(walls, CASING, "wall"),
            segment(vec![[self.end, top], [wall, top]], OUTLET, "patch"),
        ]
    }
}

/// With four figures, as someone would write it down.
fn rounded(x: f64) -> f64 {
    format!("{x:.3e}").parse().unwrap_or(x)
}

fn segment(points: Vec<[f64; 2]>, patch: &str, kind: &str) -> Segment {
    Segment {
        points,
        patch: patch.to_owned(),
        kind: kind.to_owned(),
        size: None,
    }
}

/// The cells whose points are all within a circle about the axis, which none of them crosses.
fn inside(raw: &RawPolyMesh, radius: f64) -> Vec<usize> {
    let cells = raw.owner.iter().max().map_or(0, |c| c + 1);
    let mut within = vec![true; cells];
    let sides = raw.owner.iter().map(|&c| Some(c));
    let others = (raw.neighbour.iter().map(|&c| Some(c))).chain(std::iter::repeat(None));
    for (f, (owner, other)) in sides.zip(others).enumerate() {
        let out = |p: &usize| {
            raw.points
                .get(*p)
                .is_some_and(|p| p.x.hypot(p.y) > radius * (1.0 + 1.0e-6))
        };
        if raw.faces.face(f).iter().any(out) {
            for c in [owner, other].into_iter().flatten() {
                if let Some(w) = within.get_mut(c) {
                    *w = false;
                }
            }
        }
    }
    (within.iter().enumerate())
        .filter(|(_, w)| **w)
        .map(|(c, _)| c)
        .collect()
}

/// The velocity on the faces of the inlet that takes `flow` in, straight through each of them.
fn towards_the_axis(raw: &RawPolyMesh, flow: f64) -> Result<String> {
    let bad = || CaseError::Invalid("the inlet has no faces".into());
    let patch = (raw.patches.iter())
        .find(|p| p.name == INLET)
        .ok_or_else(bad)?;
    let mut faces = Vec::with_capacity(patch.n_faces);
    for f in patch.start_face..patch.start_face + patch.n_faces {
        let points: Vec<Vec3> = (raw.faces.face(f).iter())
            .filter_map(|&p| raw.points.get(p).copied())
            .collect();
        let [a, b, c, d] = points.as_slice() else {
            return Err(bad());
        };
        faces.push((*c - *a).cross(*d - *b) * 0.5);
    }
    let area: f64 = faces.iter().map(|a| a.norm()).sum();
    if area <= 0.0 {
        return Err(bad());
    }
    let mut out = format!("nonuniform List<vector> {}\n(\n", faces.len());
    for a in faces {
        // The faces look out of the mesh, towards the axis.
        let u = a * (-flow / (area * a.norm().max(f64::MIN_POSITIVE)));
        out.push_str(&format!("({} {} 0)\n", u.x + 0.0, u.y + 0.0));
    }
    out.push(')');
    Ok(out)
}
