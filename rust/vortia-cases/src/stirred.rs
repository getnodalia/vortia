// SPDX-License-Identifier: MIT OR Apache-2.0
//! A tank stirred by blades on a shaft: the section across the middle of the blades, seen from
//! above, or the whole tank in 3D with a disc turbine or one of pitched blades. Incompressible and steady, laminar at low
//! Reynolds numbers and with the realizable k-ε model above.
//!
//! The fluid around the blades is solved in a frame that turns with them (`MRFProperties`), so
//! that the flow is steady although the blades turn. The blades stay where they are drawn: with
//! baffles on the tank's wall the answer is that of this position of the ones before the others.
//! Without blades the rotor is a plain cylinder, and without baffles the flow between it and the
//! tank is known exactly, which is what there is to compare with.
//!
//! In a section there is no flow above nor below the blades: they push it around and outwards,
//! and what a real impeller draws in from both sides is not there. The torque is that of each metre
//! of blade, and not a figure to compare with the power numbers of whole impellers. That of the
//! whole tank is.
//!
//! The mesh is made of rings about the shaft, all cut at the same angles: at the sides of the
//! blades and of the baffles. The blocks inside a blade, a baffle, the disc or the shaft are left
//! out. The rings of a whole tank start at the axis, where the cells are prisms.
//!
//! With six blades and four baffles the second half of the tank is the first one turned: the part
//! that repeats is enough, with sides that turn into each other (`cyclic`, `transform rotational`).

use std::f64::consts::PI;

use crate::duct::{BARELY_RELAXED, Eddies, EddyModel, Relaxation, settings, without_heat};
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::rings::{Blocks, Drawing, Spread, spread};
use crate::{MAX_CELLS, count, size};

/// The Reynolds number `N D² / ν` up to which the flow is taken as laminar. A stirred tank leaves
/// the laminar regime somewhere between 10 and a few hundreds, little by little.
const LAMINAR: f64 = 300.0;
/// Up to this `y⁺` the mesh resolves the wall; above it wall functions stand for the layer.
const RESOLVED: f64 = 5.0;
/// The least `y⁺` the wall functions of the realizable k-ε model hold at.
const WALL_FUNCTIONS: f64 = 30.0;
/// How much each cell grows away from a wall, in a section and in a whole tank.
const GROWTH: f64 = 1.2;
const WHOLE_GROWTH: f64 = 1.3;
/// How much slower the fluid goes by the walls that stand still in a whole tank than by the tips.
const SLOWER: f64 = 2.5;
/// The cells across a new case has: a section, and a whole tank, that ends in some minutes.
const SECTION_CELLS: usize = 120;
const WHOLE_CELLS: usize = 40;
/// The first cell by the blades of a whole tank in laminar flow, over their height.
const AT_EDGES: f64 = 0.04;
/// How many turns the blades are followed for, unless told otherwise, and how many times the
/// fields are written in them: those of a section, and those of a whole tank.
const REVOLUTIONS: f64 = 20.0;
const WRITES: [f64; 2] = [60.0, 24.0];
/// The least the blades of a turbine may be pitched, in degrees: the cells lean as they do.
const FLATTEST: f64 = 30.0;
/// How much they are pitched unless told otherwise, and how many blades each turbine has then.
const PITCH: f64 = 45.0;
const PITCHED_BLADES: usize = 4;
const DISC_BLADES: usize = 6;
/// How far from the middle of a hub a pitched blade may reach, over the hub's radius.
const ON_HUB: f64 = 0.8;
/// The widest a block may be, in radians.
const WIDEST: f64 = 0.55 * PI;

/// The patches of the case.
pub const ROTOR: &str = "rotor";
pub const TANK: &str = "tank";
pub const BAFFLES: &str = "baffles";
/// The two sides of a section, and the surface of a whole tank.
const SECTION: &str = "frontAndBack";
const SURFACE: &str = "surface";
/// The two sides of the part that repeats.
const SIDES: [(&str, &str); 2] = [
    (
        "side1",
        "cyclic;\n        neighbourPatch side2;\n        transform rotational;\n        rotationAxis (0 0 1);\n        rotationCentre (0 0 0)",
    ),
    (
        "side2",
        "cyclic;\n        neighbourPatch side1;\n        transform rotational;\n        rotationAxis (0 0 1);\n        rotationCentre (0 0 0)",
    ),
];
/// The two sides of the seam a rotor that moves slides along.
const SEAM: [(&str, &str); 2] = [
    ("rotorSide", "cyclicAMI;\n        neighbourPatch tankSide"),
    ("tankSide", "cyclicAMI;\n        neighbourPatch rotorSide"),
];
/// The record of the forces on the walls that stand still.
const STILL_RECORD: &str = "forcesStill";
/// The zone of the cells that turn.
const ZONE: &str = "turning";

/// A tank with a rotor in its axis.
#[derive(Debug, Clone, PartialEq)]
pub struct StirredTank {
    /// The inner diameter of the tank, in metres.
    pub tank_diameter: f64,
    /// From the tip of one blade to that of the opposite one, in metres. Without blades, the
    /// diameter of the cylinder that turns.
    pub rotor_diameter: f64,
    /// The diameter of the shaft or the hub the blades start from, in metres.
    pub shaft_diameter: f64,
    /// How many blades; none is a plain cylinder.
    pub blades: usize,
    pub blade_thickness: f64,
    /// How many plates stand on the wall of the tank; may be none.
    pub baffles: usize,
    /// How far a baffle reaches in from the wall, in metres.
    pub baffle_width: f64,
    pub baffle_thickness: f64,
    /// Where the first blade is, in degrees from the first baffle. `None` puts it as far from
    /// them as it can be.
    pub blade_angle: Option<f64>,
    /// Revolutions per minute, to the left seen from above; negative turns to the right.
    pub rpm: f64,
    /// Kinematic viscosity, in m²/s.
    pub viscosity: f64,
    /// In kg/m³.
    pub density: f64,
    /// The `y⁺` of the first cell when the flow is turbulent.
    pub y_plus: f64,
    /// The model of the eddies when the flow is turbulent.
    pub model: EddyModel,
    /// Cells across the tank, away from the walls.
    pub cells: usize,
    /// Solves only the part of the turn that repeats, when blades and baffles have one.
    pub passage: bool,
    /// Follows the blades in time as they go past the baffles. `None` is the steady flow with the
    /// blades where they are drawn.
    pub moving: Option<Moving>,
    /// The rest of the tank, to solve it whole in 3D. `None` is the section.
    pub whole: Option<Whole>,
}

/// How long the blades are followed, and how closely.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moving {
    pub revolutions: f64,
    /// How many faces of the seam they turn in each step.
    pub faces: usize,
}

impl Default for Moving {
    fn default() -> Self {
        Self {
            revolutions: REVOLUTIONS,
            faces: 1,
        }
    }
}

/// What a whole tank has besides its section: a turbine below a shaft that comes in from above,
/// whose blades stand around a disc, or on the shaft when they are pitched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Whole {
    /// The depth of the liquid, in metres. Its surface is taken as flat.
    pub liquid_height: f64,
    /// From the bottom of the tank to the middle of the blades.
    pub clearance: f64,
    pub disc_diameter: f64,
    pub disc_thickness: f64,
    /// From one long edge of a blade to the other, along the blade.
    pub blade_height: f64,
    /// Along the radius, from its inner end to the tip.
    pub blade_length: f64,
    /// The angle of the blades with the horizontal, in degrees: positive pushes the liquid down
    /// whichever way the rotor turns, negative up, and 90 stands straight. Pitched blades go from
    /// the shaft to the tips, with no disc. `None` is the disc turbine.
    pub pitch: Option<f64>,
}

impl Whole {
    /// The usual proportions of a Rushton turbine: a tank as deep as it is wide, the turbine at a
    /// third of its depth, and a blade of a quarter by a fifth of the turbine on a disc of three
    /// quarters of it.
    pub fn standard(tank_diameter: f64, rotor_diameter: f64, thickness: f64) -> Self {
        Self {
            liquid_height: tank_diameter,
            clearance: tank_diameter / 3.0,
            disc_diameter: 0.75 * rotor_diameter,
            disc_thickness: thickness,
            blade_height: rotor_diameter / 5.0,
            blade_length: rotor_diameter / 4.0,
            pitch: None,
        }
    }

    /// Half of what a blade takes of the height, and of the way around at its edges.
    fn reach(&self) -> [f64; 2] {
        let (sin, cos) = self.pitch.unwrap_or(90.0).to_radians().sin_cos();
        // Nothing is left of the cosine of a right angle but its rounding.
        let cos = if cos.abs() < 1.0e-12 { 0.0 } else { cos };
        [sin.abs(), cos.abs()].map(|part| 0.5 * self.blade_height * part)
    }

    /// The radius the blades start at, on a turbine that reaches to `tip` about a shaft.
    fn starts(&self, tip: f64, shaft: f64) -> f64 {
        match self.pitch {
            Some(_) => shaft,
            None => tip - self.blade_length,
        }
    }

    /// Checks that the pitched blades fit in the liquid and on the shaft.
    fn pitched(&self, pitch: f64, shaft: f64, thickness: f64, blades: usize) -> Result<()> {
        let invalid = |text: String| Err(CaseError::Invalid(text));
        if !(FLATTEST..=90.0).contains(&pitch.abs()) {
            return invalid(format!(
                "the blades may be pitched between {FLATTEST} and 90 degrees from the horizontal, or as much below zero to push upwards"
            ));
        }
        let depth = size("the liquid's depth", self.liquid_height, 1.0e3)?;
        let clearance = size(
            "the turbine's height over the bottom",
            self.clearance,
            depth,
        )?;
        let height = size("the blades' height", self.blade_height, depth)?;
        let [up, around] = self.reach();
        if 2.0 * up < 2.0 * thickness {
            return invalid("the blades must be twice as high as they are thick, or more".into());
        }
        if clearance - up < 0.1 * height || depth - clearance < 1.2 * up {
            return invalid(
                "the turbine must be inside the liquid, clear of its surface and of the bottom"
                    .into(),
            );
        }
        // Each side of a blade seen from the shaft, at the blade's edge.
        let side = 0.5 * thickness * 0.5 * height / up;
        let [near, far] = [around - side, around + side].map(|s| s / shaft);
        if far > ON_HUB {
            return invalid(format!(
                "blades this high and this pitched need a shaft, or a hub, {} m wide at least where they stand",
                (2.0e4 * shaft * far / ON_HUB).ceil() / 1.0e4
            ));
        }
        if (far.asin() - near.asin()) * blades as f64 > 0.8 * 2.0 * PI {
            return invalid(
                "the blades do not fit around the shaft: use fewer or thinner ones, or a wider shaft"
                    .into(),
            );
        }
        Ok(())
    }

    /// The radius the blades start at, on a turbine that reaches to `tip` about a shaft, once its
    /// parts are known to fit in each other and in the liquid.
    fn root(&self, tip: f64, shaft: f64) -> Result<f64> {
        let depth = size("the liquid's depth", self.liquid_height, 1.0e3)?;
        let clearance = size(
            "the turbine's height over the bottom",
            self.clearance,
            depth,
        )?;
        let disc = 0.5 * size("the disc's diameter", self.disc_diameter, 2.0 * tip)?;
        let thickness = size("the disc's thickness", self.disc_thickness, 1.0e3)?;
        let height = size("the blades' height", self.blade_height, depth)?;
        size("the blades' length", self.blade_length, tip)?;
        let root = self.starts(tip, shaft);
        // Room for two cells at least between one edge and the next.
        let gap = 0.02 * tip;
        let invalid = |text: &str| Err(CaseError::Invalid(text.into()));
        if height < 2.0 * thickness {
            return invalid("the blades must be twice as high as the disc is thick, or more");
        }
        if clearance - 0.5 * height < 0.1 * height || depth - clearance < 0.6 * height {
            return invalid(
                "the turbine must be inside the liquid, clear of its surface and of the bottom",
            );
        }
        if root < shaft + gap {
            return invalid("the blades of a turbine start away from its shaft: make them shorter");
        }
        if disc < root + gap || disc > tip - gap {
            return invalid(
                "the disc must end between the two ends of the blades, which stand on it",
            );
        }
        Ok(root)
    }
}

impl Default for StirredTank {
    /// Water in a tank of 300 mm with four baffles, stirred at 120 rpm by six blades of a third of
    /// its diameter: the usual proportions.
    fn default() -> Self {
        Self {
            tank_diameter: 0.3,
            rotor_diameter: 0.1,
            shaft_diameter: 0.025,
            blades: DISC_BLADES,
            blade_thickness: 0.002,
            baffles: 4,
            baffle_width: 0.03,
            baffle_thickness: 0.003,
            blade_angle: None,
            rpm: 120.0,
            viscosity: 1.0e-6,
            density: 998.0,
            y_plus: 30.0,
            model: EddyModel::RealizableKEpsilon,
            cells: SECTION_CELLS,
            passage: false,
            moving: None,
            whole: None,
        }
    }
}

/// One of the angles the rings are cut at.
#[derive(Debug, Clone, Copy)]
struct Cut {
    /// The angle of the middle of the blade or baffle.
    middle: f64,
    /// Half its thickness, before the middle or after it; nothing for a cut that is of neither.
    aside: f64,
    of: Part,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Blade,
    Baffle,
    Fluid,
}

impl StirredTank {
    /// Sets one number by its name: `tank-diameter`, `rotor-diameter`, `shaft-diameter`, `blades`,
    /// `blade-thickness`, `baffles`, `baffle-width`, `baffle-thickness`, `blade-angle`, `rpm`,
    /// `viscosity`, `density`, `y-plus`, `realizable-k-epsilon` (1 takes that model, 0 k-ω SST),
    /// `cells`, `passage` (1 solves the part of the turn that repeats),
    /// `moving` (1 follows the blades in time), `revolutions` and `faces-per-step`, which ask for it too; `whole` (1 solves the whole tank, with a turbine of the usual proportions) and after
    /// it `liquid-height`, `clearance`, `disc-diameter`, `disc-thickness`, `blade-height`,
    /// `blade-length`, or `blade-pitch` in degrees, which leaves the disc out.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        let before = self.clone();
        match name {
            "tank-diameter" => self.tank_diameter = value,
            "rotor-diameter" => self.rotor_diameter = value,
            "shaft-diameter" => self.shaft_diameter = value,
            "blades" => self.blades = crate::whole(name, value)?,
            "blade-thickness" => self.blade_thickness = value,
            "baffles" => self.baffles = crate::whole(name, value)?,
            "baffle-width" => self.baffle_width = value,
            "baffle-thickness" => self.baffle_thickness = value,
            "blade-angle" => self.blade_angle = Some(value),
            "rpm" => self.rpm = value,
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
            "passage" => self.passage = value != 0.0,
            "moving" => self.moving = (value != 0.0).then(|| self.moving.unwrap_or_default()),
            "revolutions" => self.moving.get_or_insert_default().revolutions = value,
            "faces-per-step" => {
                self.moving.get_or_insert_default().faces = crate::whole(name, value)?;
            }
            "whole" => self.set_whole(value != 0.0),
            _ => {
                let Some(whole) = &mut self.whole else {
                    return Err(crate::unknown(name, "a stirred tank"));
                };
                match name {
                    "liquid-height" => whole.liquid_height = value,
                    "clearance" => whole.clearance = value,
                    "disc-diameter" => whole.disc_diameter = value,
                    "disc-thickness" => whole.disc_thickness = value,
                    "blade-height" => whole.blade_height = value,
                    "blade-pitch" => whole.pitch = Some(value),
                    "blade-length" => whole.blade_length = value,
                    _ => return Err(crate::unknown(name, "a stirred tank")),
                }
            }
        }
        self.keep_proportions(&before);
        Ok(())
    }

    /// Solves the whole tank, with a turbine of the usual proportions, or its section. The cells
    /// across go to what each is made with by default.
    pub fn set_whole(&mut self, whole: bool) {
        if whole != self.whole.is_some() {
            self.whole = whole.then(|| self.usual());
            self.cells = if whole { WHOLE_CELLS } else { SECTION_CELLS };
        }
    }

    /// Whether it is a whole tank whose blades are pitched.
    pub fn is_pitched(&self) -> bool {
        self.whole.is_some_and(|w| w.pitch.is_some())
    }

    /// Changes the turbine of a whole tank for one of pitched blades, at 45 degrees and pushing
    /// down, or for the one with a disc. Blades that were as many as each has by default go on
    /// being so.
    pub fn set_pitched(&mut self, pitched: bool) {
        let Some(whole) = self.whole.as_mut().filter(|w| w.pitch.is_some() != pitched) else {
            return;
        };
        whole.pitch = pitched.then_some(PITCH);
        let [from, to] = if pitched {
            [DISC_BLADES, PITCHED_BLADES]
        } else {
            [PITCHED_BLADES, DISC_BLADES]
        };
        if self.blades == from {
            self.blades = to;
        }
    }

    fn usual(&self) -> Whole {
        Whole::standard(
            self.tank_diameter,
            self.rotor_diameter,
            self.blade_thickness,
        )
    }

    /// After a change to a tank that was `before`, what still had its usual size takes that of the
    /// new one.
    pub fn keep_proportions(&mut self, before: &Self) {
        let (old, new) = (before.usual(), self.usual());
        let Some(whole) = &mut self.whole else {
            return;
        };
        for (value, old, new) in [
            (
                &mut whole.liquid_height,
                old.liquid_height,
                new.liquid_height,
            ),
            (&mut whole.clearance, old.clearance, new.clearance),
            (
                &mut whole.disc_diameter,
                old.disc_diameter,
                new.disc_diameter,
            ),
            (
                &mut whole.disc_thickness,
                old.disc_thickness,
                new.disc_thickness,
            ),
            (&mut whole.blade_height, old.blade_height, new.blade_height),
            (&mut whole.blade_length, old.blade_length, new.blade_length),
        ] {
            if *value == old {
                *value = new;
            }
        }
    }

    /// The speed of the rotor, in rad/s.
    pub fn omega(&self) -> f64 {
        self.rpm * PI / 30.0
    }

    /// The Reynolds number of a stirred tank: turns a second by the rotor's diameter squared,
    /// over the viscosity.
    pub fn reynolds(&self) -> f64 {
        self.rpm.abs() / 60.0 * self.rotor_diameter.powi(2) / self.viscosity
    }

    pub fn is_laminar(&self) -> bool {
        self.reynolds() < LAMINAR
    }

    /// How much of each iteration's change the velocity takes. In a slow whole tank what the rotor
    /// does reaches the walls by friction alone, which relaxation holds back; a faster one needs it.
    fn relaxation(&self) -> f64 {
        if self.whole.is_some() {
            (1.0 - self.reynolds() / 1400.0).clamp(0.9, 0.99)
        } else {
            0.9
        }
    }

    /// The first blade's angle in radians.
    fn first_blade(&self) -> f64 {
        match self.blade_angle {
            Some(degrees) => degrees.to_radians(),
            // The blades and the baffles are apart by whole steps of a turn over the least common
            // multiple of how many there are, so half a step is the middle.
            None if self.blades > 0 && self.baffles > 0 => {
                PI / (self.blades / self.repeats() * self.baffles) as f64
            }
            None => 0.0,
        }
    }

    /// How many times the same blades and baffles come in a turn: 0 when it has neither.
    pub fn repeats(&self) -> usize {
        let (mut a, mut b) = (self.blades, self.baffles);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        a
    }

    /// How many times what is solved goes into the tank.
    pub fn times(&self) -> usize {
        if self.passage {
            self.repeats().max(1)
        } else {
            1
        }
    }

    fn eddies(&self) -> Eddies {
        if self.is_laminar() {
            Eddies::None
        } else if self.y_plus <= RESOLVED {
            Eddies::Resolved
        } else {
            Eddies::WallFunctions
        }
    }

    /// The angles the rings are cut at, in order around what is solved of the turn.
    fn cuts(&self, [tip, inner]: [f64; 2], [blades, baffles]: [usize; 2]) -> Result<Vec<Cut>> {
        let turn = 2.0 * PI;
        let mut parts: Vec<(f64, f64, f64, Part)> = Vec::new();
        let mut add = |n: usize, first: f64, thickness: f64, radius: f64, of: Part| {
            for i in 0..n {
                let middle = (first + turn * i as f64 / n as f64).rem_euclid(turn);
                parts.push((
                    middle,
                    0.5 * thickness,
                    (0.5 * thickness / radius).asin(),
                    of,
                ));
            }
        };
        // A pitched blade is as thick across it, and takes more of the way around.
        let pitched = self.whole.map(|w| 0.5 * w.blade_height / w.reach()[0]);
        add(
            blades,
            self.first_blade(),
            self.blade_thickness * pitched.unwrap_or(1.0),
            tip,
            Part::Blade,
        );
        add(baffles, 0.0, self.baffle_thickness, inner, Part::Baffle);
        if parts.is_empty() {
            parts.push((0.0, 0.0, 0.0, Part::Fluid));
        }
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cuts = Vec::new();
        let solved = parts.len() / self.times();
        for (i, &(middle, half, wide, of)) in parts.iter().enumerate().take(solved) {
            if of == Part::Fluid {
                cuts.push(Cut {
                    middle,
                    aside: 0.0,
                    of,
                });
            } else {
                cuts.push(Cut {
                    middle,
                    aside: -half,
                    of,
                });
                cuts.push(Cut {
                    middle,
                    aside: half,
                    of,
                });
            }
            let next = parts.get(i + 1).or(parts.first()).copied();
            let (to, next_wide) = next.map_or((0.0, 0.0), |n| (n.0, n.2));
            let to = if i + 1 == parts.len() { to + turn } else { to };
            let open = to - next_wide - (middle + wide);
            if open < 0.02 {
                return Err(CaseError::Invalid(
                    "a blade and a baffle are at the same angle, or there is no room between two \
                     of them: change the blade angle, or use fewer or thinner ones"
                        .into(),
                ));
            }
            let pieces = (open / WIDEST).ceil().max(1.0) as usize;
            for k in 1..pieces {
                cuts.push(Cut {
                    middle: middle + wide + open * k as f64 / pieces as f64,
                    aside: 0.0,
                    of: Part::Fluid,
                });
            }
        }
        Ok(cuts)
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let tank = 0.5 * size("the tank's diameter", self.tank_diameter, 1.0e3)?;
        let tip = 0.5 * size("the rotor's diameter", self.rotor_diameter, 1.0e3)?;
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let density = size("the density", self.density, 1.0e5)?;
        size("the speed of the rotor", self.rpm.abs(), 1.0e7)?;
        count("the blades", self.blades, 0, 24)?;
        count("the baffles", self.baffles, 0, 24)?;
        if self.blades == 1 || self.baffles == 1 {
            return Err(CaseError::Invalid(
                "there may be no blades or two at least, and the same goes for the baffles".into(),
            ));
        }
        if self.passage && self.repeats() < 2 {
            return Err(CaseError::Invalid(if self.repeats() == 0 {
                "without blades nor baffles no part of the tank repeats: solve all of it".into()
            } else {
                format!(
                    "{} blades and {} baffles do not repeat in a turn: solve the whole tank, or change one of them",
                    self.blades, self.baffles
                )
            }));
        }
        if self.passage && self.moving.is_some() {
            return Err(CaseError::Invalid(
                "blades that move past the baffles need the whole turn: leave passage out".into(),
            ));
        }
        if self.blade_angle.is_some_and(|a| !a.is_finite()) {
            return Err(CaseError::Invalid(
                "the blade angle must be a number".into(),
            ));
        }
        if !self.is_laminar()
            && self.model == EddyModel::RealizableKEpsilon
            && self.y_plus < WALL_FUNCTIONS
        {
            return Err(CaseError::Invalid(
                "the realizable k-epsilon model needs wall functions: ask for a y-plus of 30 or more".into(),
            ));
        }
        if self.blades > 0 || self.whole.is_some() {
            let shaft = 0.5 * size("the shaft's diameter", self.shaft_diameter, 1.0e3)?;
            if shaft > 0.9 * tip {
                return Err(CaseError::Invalid(
                    "the shaft must be thinner than nine tenths of the rotor".into(),
                ));
            }
            let thickness = size("the blades' thickness", self.blade_thickness, 1.0e3)?;
            let root = match &self.whole {
                None => shaft,
                Some(whole) => match whole.pitch {
                    None => whole.root(tip, shaft)?,
                    Some(pitch) => {
                        whole.pitched(pitch, shaft, thickness, self.blades)?;
                        shaft
                    }
                },
            };
            // They must not touch each other where they start.
            if thickness * self.blades as f64 > 0.8 * 2.0 * PI * root || thickness > root {
                return Err(CaseError::Invalid(
                    "the blades do not fit around the shaft: use fewer or thinner ones, or a wider shaft"
                        .into(),
                ));
            }
        }
        if self.whole.is_some() && self.blades == 0 {
            return Err(CaseError::Invalid(
                "a whole tank needs a turbine with two blades or more".into(),
            ));
        }
        let mut inner = tank;
        if self.baffles > 0 {
            let width = size("the baffles' width", self.baffle_width, 1.0e3)?;
            size("the baffles' thickness", self.baffle_thickness, 0.2 * tank)?;
            inner = tank - width;
        }
        if inner < 1.05 * tip {
            return Err(CaseError::Invalid(
                "the rotor must leave some room to the baffles, or to the tank's wall: a twentieth of its radius at least"
                    .into(),
            ));
        }
        let cells = count("the cells across the tank", self.cells, 24, 4000)?;
        let (mesh, around) = self.mesh([tip, inner, tank], cells)?;

        let omega = self.omega();
        let fast = omega.abs() * tip;
        let field = |class: &str, path: &'static str, dims: &str, internal: &str, wall: &str| {
            let mut text = format!(
                "{}dimensions      {dims};\n\ninternalField   uniform {internal};\n\nboundaryField\n{{\n",
                header(class, "", path.trim_start_matches("0/"))
            );
            for patch in self.walls() {
                text.push_str(&format!("    {patch}\n    {{\n"));
                let goes = patch == ROTOR && path == "0/U" && self.moving.is_some();
                for line in if goes { GOES } else { wall }.lines() {
                    text.push_str(&format!("        {line}\n"));
                }
                text.push_str("    }\n");
            }
            let joined = [
                (self.passage, SIDES, "cyclic"),
                (self.moving.is_some(), SEAM, "cyclicAMI"),
            ];
            for (_, sides, kind) in joined.iter().filter(|j| j.0) {
                for (side, _) in sides {
                    text.push_str(&format!(
                        "    {side}\n    {{\n        type            {kind};\n    }}\n"
                    ));
                }
            }
            let (rest, kind) = match self.whole {
                None => (SECTION, "empty"),
                Some(_) => (SURFACE, "symmetryPlane"),
            };
            text.push_str(&format!(
                "    {rest}\n    {{\n        type            {kind};\n    }}\n}}\n"
            ));
            File { path, text }
        };
        const GOES: &str = "type            movingWallVelocity;\nvalue           uniform (0 0 0);";
        let still = "type            fixedValue;\nvalue           uniform (0 0 0);";
        let mut files = vec![
            File {
                path: "system/blockMeshDict",
                text: mesh.clone(),
            },
            field(
                "volVectorField",
                "0/U",
                "[0 1 -1 0 0 0 0]",
                "(0 0 0)",
                still,
            ),
            field(
                "volScalarField",
                "0/p",
                "[0 2 -2 0 0 0 0]",
                "0",
                "type            zeroGradient;",
            ),
            if self.moving.is_some() {
                File {
                    path: "constant/dynamicMeshDict",
                    text: format!(
                        "{}// The cells that turn with the rotor, past those of the tank: {} rpm.\ndynamicFvMesh   dynamicMotionSolverFvMesh;\nmotionSolver    solidBody;\n\nsolidBodyCoeffs\n{{\n    cellZone        {ZONE};\n    solidBodyMotionFunction rotatingMotion;\n    rotatingMotionCoeffs\n    {{\n        origin          (0 0 0);\n        axis            (0 0 1);\n        omega           {omega};\n    }}\n}}\n",
                        header("dictionary", "constant", "dynamicMeshDict"),
                        self.rpm
                    ),
                }
            } else {
                File {
                    path: "constant/MRFProperties",
                    text: format!(
                        "{}// The cells that turn with the rotor, and its walls with them: {} rpm.\nrotor\n{{\n    cellZone        {ZONE};\n    active          yes;\n    nonRotatingPatches ();\n    origin          (0 0 0);\n    axis            (0 0 1);\n    omega           {omega};\n}}\n",
                        header("dictionary", "constant", "MRFProperties"),
                        self.rpm
                    ),
                }
            },
        ];
        if self.eddies() != Eddies::None {
            // Eddies of a tenth of the speed of the tips and a tenth of the rotor.
            let k = 1.5 * (0.05 * fast).powi(2);
            let omega = k.sqrt() / (0.09_f64.powf(0.25) * 0.1 * 2.0 * tip);
            let epsilon = 0.09 * k * omega;
            let k_wall = if self.eddies() == Eddies::Resolved {
                "type            fixedValue;\nvalue           uniform 1e-12;".to_owned()
            } else {
                format!("type            kqRWallFunction;\nvalue           uniform {k};")
            };
            files.extend([
                field(
                    "volScalarField",
                    "0/k",
                    "[0 2 -2 0 0 0 0]",
                    &k.to_string(),
                    &k_wall,
                ),
                match self.model {
                    EddyModel::KOmegaSst => field(
                        "volScalarField",
                        "0/omega",
                        "[0 0 -1 0 0 0 0]",
                        &omega.to_string(),
                        &format!("type            omegaWallFunction;\nvalue           uniform {omega};"),
                    ),
                    EddyModel::RealizableKEpsilon => field(
                        "volScalarField",
                        "0/epsilon",
                        "[0 2 -3 0 0 0 0]",
                        &epsilon.to_string(),
                        &format!("type            epsilonWallFunction;\nvalue           uniform {epsilon};"),
                    ),
                },
                field(
                    "volScalarField",
                    "0/nut",
                    "[0 2 -1 0 0 0 0]",
                    &(k / omega).to_string(),
                    "type            nutkWallFunction;\nvalue           uniform 0;",
                ),
            ]);
        }
        let relax = Relaxation {
            pressure: 1.0,
            velocity: self.relaxation(),
            eddies: 0.8,
            steep_mesh: false,
        };
        // Nothing fixes the pressure of a flow with no way out.
        // The torque is there long before the last cell is still, and behind the blades of a fast
        // rotor some never are: it swings about its mean.
        let settled = if relax.velocity > BARELY_RELAXED {
            100
        } else {
            500
        };
        let ends = if self.is_laminar() {
            "change          0.001;"
        } else {
            "change          0.01;\n        swinging        yes;"
        };
        let level = format!(
            "    pRefCell        0;\n    pRefValue       0;\n    // Ends when the torque no longer moves by more than this part.\n    forcesControl\n    {{\n        {ends}\n        iterations      {settled};\n    }}\n"
        );
        let fluid = settings((self.eddies(), self.model), (nu, 1.0, 1.0), &relax, &level);
        files.extend(fluid.into_iter().map(|f| without_heat(f, density)));
        if let Some(moving) = &self.moving {
            self.follow(moving, around, &mut files)?;
        }
        // Their moment coefficients follow the torque of the rotor, and what the rest takes of it.
        let still: Vec<String> = self
            .walls()
            .into_iter()
            .filter(|w| *w != ROTOR)
            .map(str::to_owned)
            .collect();
        let record: String = [
            (crate::FORCE_RECORD, vec![ROTOR.to_owned()]),
            (STILL_RECORD, still),
        ]
        .iter()
        .map(|(name, walls)| {
            let area = 2.0 * tip * 0.2 * tip;
            crate::unsteady::force_record(name, walls, ((1.0, 0.0), fast), tip, area)
        })
        .collect();
        if let Some(control) = files.iter_mut().find(|f| f.path == "system/controlDict") {
            control
                .text
                .push_str(&format!("\nfunctions\n{{\n{record}}}\n"));
        }
        Ok(FileSet {
            files,
            block_mesh_dict: mesh,
            raw_mesh: None,
            solid_mesh: None,
            application: if self.moving.is_some() {
                "pimpleFoam"
            } else {
                "simpleFoam"
            },
        })
    }

    /// Turns the settings of the steady flow into those of one followed in time, where every step
    /// turns the rotor a whole number of the `around` faces of the seam.
    fn follow(&self, moving: &Moving, around: usize, files: &mut [File]) -> Result<()> {
        let turns = size("the revolutions", moving.revolutions, 1.0e5)?;
        let pitch = around / self.blades.max(1);
        count(
            "the faces the rotor turns in a step",
            moving.faces,
            1,
            pitch,
        )?;
        // Seen one after the other, the times that are written must show the blades turning: either
        // there are several in a pitch, or the blades go on some whole pitches and a sixth more.
        let all = turns * around as f64;
        let writes = if self.whole.is_some() {
            WRITES[1]
        } else {
            WRITES[0]
        };
        let (between, pitch) = (all / writes, pitch as f64);
        let between = if between <= 0.5 * pitch {
            between
        } else {
            (between / pitch - 1.0 / 6.0).ceil() * pitch + pitch / 6.0
        };
        let every = (between / moving.faces as f64).ceil().max(1.0);
        let steps = (all / (moving.faces as f64 * every)).ceil().max(1.0) * every;
        let step = 60.0 / self.rpm.abs() * moving.faces as f64 / around as f64;
        for f in files {
            match f.path {
                "system/controlDict" => {
                    f.text = format!(
                        "{}application     pimpleFoam;\nstartFrom       latestTime;\nstartTime       0;\nstopAt          endTime;\nendTime         {};\n// Every step turns the rotor {} of the {around} faces around it: it must be a whole number.\ndeltaT          {step};\nwriteControl    timeStep;\nwriteInterval   {every};\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  10;\ntimeFormat      general;\ntimePrecision   10;\nrunTimeModifiable true;\n",
                        header("dictionary", "system", "controlDict"),
                        steps * step,
                        moving.faces,
                    );
                }
                "system/fvSchemes" => f.text = crate::unsteady::schemes(&f.text),
                "system/fvSolution" => {
                    let carried = match (self.eddies(), self.model) {
                        (Eddies::None, _) => "",
                        (_, EddyModel::KOmegaSst) => "k|omega",
                        (_, EddyModel::RealizableKEpsilon) => "k|epsilon",
                    };
                    // By the shaft the cells are far thinner than a step is long.
                    let level = "    pRefCell        0;\n    pRefValue       0;\n    consistent      yes;\n";
                    f.text = crate::unsteady::solution(carried, 2, level);
                    // Where friction rules, one pass leaves the torque 4 % high when a step turns
                    // the blades two faces, and 1 % with two passes.
                    if self.is_laminar() && moving.faces > 1 {
                        f.text = f.text.replace("nOuterCorrectors 1;", "nOuterCorrectors 2;");
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The walls of the case.
    fn walls(&self) -> Vec<&'static str> {
        let mut walls = vec![ROTOR, TANK];
        if self.baffles > 0 {
            walls.push(BAFFLES);
        }
        walls
    }

    /// The least size of a cell at the walls: what `y⁺` asks for, or what a laminar layer does.
    fn first(&self, tip: f64, largest: f64) -> Result<f64> {
        if self.is_laminar() {
            let layer = 2.0 * tip / self.reynolds().max(1.0).sqrt();
            return Ok((0.1 * layer).min(0.25 * largest).max(0.02 * largest));
        }
        // The friction of a plate as long as the rotor is wide, at the speed of its tips.
        let speed = self.omega().abs() * tip;
        let y = size("y-plus", self.y_plus, 1.0e4)?;
        let height = crate::airfoil::first_height(
            y,
            (speed * 2.0 * tip / self.viscosity).max(1.0e3),
            2.0 * tip,
        );
        Ok(height.min(largest))
    }

    /// The mesh of the section, or of the whole tank, around a rotor that reaches to `tip` in a
    /// tank whose baffles start at `inner`, and how many faces the seam has once around when the
    /// rotor slides.
    fn mesh(&self, [tip, inner, tank]: [f64; 3], across: usize) -> Result<(String, usize)> {
        let largest = 2.0 * tank / across as f64;
        let first = self.first(tip, largest)?;
        let (growth, first, still) = match self.whole {
            None => (GROWTH, first, first),
            // The torque of slow blades is made at their edges.
            Some(w) if self.is_laminar() => {
                (WHOLE_GROWTH, first.min(AT_EDGES * w.blade_height), first)
            }
            Some(_) => (WHOLE_GROWTH, first, (SLOWER * first).min(largest)),
        };
        // The turning cells end between the tips and what stands still.
        let edge = 0.5 * (tip + inner);
        let bladed = self.blades > 0;
        // Where the thin edges of the blades and the disc are, that ask for less than a wall does.
        let fine = match self.whole {
            Some(w) if !self.is_laminar() => first.max(0.1 * w.blade_height).min(largest),
            _ => first,
        };
        // The radii the rings are cut at, and the size of a cell at each when it is not free.
        let mut radii = vec![(tip, Some(first)), (edge, None), (inner, None)];
        if self.baffles > 0 {
            radii.push((tank, None));
        }
        for wall in radii.iter_mut().filter(|r| r.0 >= inner) {
            wall.1 = Some(still);
        }
        let shaft = 0.5 * self.shaft_diameter;
        // Where a blade starts: on the shaft, or along the disc.
        let root = self.whole.map_or(shaft, |w| w.starts(tip, shaft));
        if bladed {
            radii.insert(0, (shaft, Some(first)));
        }
        if let Some(w) = self.whole {
            let disc = w.pitch.is_none().then_some(0.5 * w.disc_diameter);
            for r in [root].into_iter().chain(disc) {
                if radii.iter().all(|(at, _)| (at - r).abs() > 1e-6 * tip) {
                    radii.push((r, Some(fine)));
                }
            }
            radii.push((0.0, None));
            radii.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        // And the same for the levels: those of the turning cells, the blades and the disc.
        let depth = 0.1 * 2.0 * tip;
        let (levels, bands) = match self.whole {
            None => (vec![(0.0, None), (depth, None)], None),
            Some(w) => {
                let up = w.reach()[0];
                let blade = [w.clearance - up, w.clearance + up];
                let disc = match w.pitch {
                    None => [-0.5, 0.5].map(|s| w.clearance + s * w.disc_thickness),
                    // The hub is as high as the blades.
                    Some(_) => blade,
                };
                let turning = [
                    blade[0] - w.blade_height.min(0.5 * blade[0]),
                    blade[1] + w.blade_height.min(0.5 * (w.liquid_height - blade[1])),
                ];
                let mut levels = vec![
                    (0.0, Some(still)),
                    (turning[0], None),
                    (blade[0], Some(fine)),
                ];
                if w.pitch.is_none() {
                    levels.extend(disc.map(|z| (z, Some(first))));
                }
                levels.extend([
                    (blade[1], Some(fine)),
                    (turning[1], None),
                    (w.liquid_height, None),
                ]);
                (levels, Some((disc, blade, turning)))
            }
        };
        let spreads = |along: &[(f64, Option<f64>)]| -> Result<Vec<Spread>> {
            along
                .iter()
                .zip(along.iter().skip(1))
                .map(|(a, b)| spread(b.0 - a.0, [a.1, b.1], largest, growth))
                .collect()
        };
        let rings = spreads(&radii)?;
        let layers = if self.whole.is_some() {
            spreads(&levels)?
        } else {
            vec![Spread::even(1)]
        };

        // How far to a side of its middle a cut is at each ring: a blade is as thick at its tip as
        // where it starts, and goes on at the same angle past it, as a baffle does before it.
        // Where the blades are pitched their two sides lean, and every other cut with them, all the
        // way to the bottom and to the surface. Past the tips they all come back to stand straight.
        let lean = |z: f64| {
            self.whole.map_or(0.0, |w| {
                let [up, around] = w.reach();
                let way = w.pitch.unwrap_or(1.0).signum() * self.rpm.signum();
                way * around * ((z - w.clearance) / up).clamp(-1.0, 1.0)
            })
        };
        let angle = |cut: &Cut, r: f64, z: f64| {
            let leans = if r > 0.0 && r <= tip { lean(z) } else { 0.0 };
            let (r, aside) = match cut.of {
                Part::Blade => (r.max(root).min(tip), cut.aside),
                Part::Baffle => {
                    let straight = (cut.aside / r.max(inner)).asin();
                    return cut.middle + straight + (leans / r.max(root)).asin();
                }
                Part::Fluid => (r.max(root), 0.0),
            };
            cut.middle + ((aside + leans) / r).asin()
        };
        // The cells of a whole tank are as wide as they may be by its wall.
        let wide = if self.whole.is_some() { inner } else { edge };
        let period = 2.0 * PI / self.times() as f64;
        let sectors = |cuts: &[Cut]| -> Result<Vec<(Spread, Part)>> {
            cuts.iter()
                .zip(cuts.iter().cycle().skip(1))
                .map(|(a, b)| {
                    let mut turn = angle(b, edge, 0.0) - angle(a, edge, 0.0);
                    if turn <= 0.0 {
                        turn += period;
                    }
                    // The size a cell has at the wall it is by, seen from the shaft.
                    let wall = |cut: &Cut| match cut.of {
                        Part::Blade => Some(first / tip),
                        Part::Baffle => Some(still / inner),
                        Part::Fluid => None,
                    };
                    let inside = a.of == b.of && a.of != Part::Fluid && a.middle == b.middle;
                    let part = if inside && a.aside < 0.0 {
                        a.of
                    } else {
                        Part::Fluid
                    };
                    let cells = spread(turn, [wall(a), wall(b)], largest / wide, growth)?;
                    Ok((cells, part))
                })
                .collect()
        };
        // The rings of the rotor and those of the tank, cut at the same angles, or each at its own
        // when one slides along the other.
        let edge_at = radii.iter().position(|r| r.0 == edge).unwrap_or(0);
        let mut halves = Vec::new();
        let mut around = 0;
        if self.moving.is_some() {
            for (parts, rings) in [
                ([self.blades, 0], 0..edge_at),
                ([0, self.baffles], edge_at..rings.len()),
            ] {
                let cuts = self.cuts([tip, inner], parts)?;
                halves.push(Half::new(sectors(&cuts)?, cuts, rings));
            }
            let times = [self.blades.max(1), self.baffles.max(1)];
            around = self.around(&halves, times);
            for (half, times) in halves.iter_mut().zip(times) {
                half.slide(around, times);
            }
        } else {
            let cuts = self.cuts([tip, inner], [self.blades, self.baffles])?;
            halves.push(Half::new(sectors(&cuts)?, cuts, 0..rings.len()));
        }
        let per_layer: usize = (halves.iter())
            .map(|h| {
                let along: usize = rings
                    .get(h.rings.clone())
                    .unwrap_or_default()
                    .iter()
                    .map(Spread::cells)
                    .sum();
                along.saturating_mul(h.sectors.iter().map(Spread::cells).sum())
            })
            .sum();
        let total = per_layer.saturating_mul(layers.iter().map(Spread::cells).sum());
        if total as u64 > MAX_CELLS {
            return Err(CaseError::Invalid(format!(
                "{total} cells is more than the {MAX_CELLS} a new case may have"
            )));
        }

        let middles = |along: &[(f64, Option<f64>)]| -> Vec<f64> {
            let next = along.iter().skip(1);
            along
                .iter()
                .zip(next)
                .map(|(a, b)| 0.5 * (a.0 + b.0))
                .collect()
        };
        let (at_radius, at_level) = (middles(&radii), middles(&levels));
        let of = |list: &[f64], n: usize| list.get(n).copied().unwrap_or(0.0);
        let within = |z: f64, [low, high]: [f64; 2]| z > low && z < high;
        let solid = |part: Part, i: usize, j: usize| {
            let (r, z) = (of(&at_radius, i), of(&at_level, j));
            let blade = part == Part::Blade
                && within(r, [root, tip])
                && bands.is_none_or(|(_, blade, _)| within(z, blade));
            // The disc or the hub, and the shaft that comes to it from above.
            let hub = self.whole.zip(bands).is_some_and(|(w, (disc, ..))| {
                let wide = w.pitch.map_or(0.5 * w.disc_diameter, |_| shaft);
                (within(z, disc) && r < wide) || (z > disc[1] && r < shaft)
            });
            if blade || hub {
                Some(ROTOR)
            } else if part == Part::Baffle && r > inner {
                Some(BAFFLES)
            } else {
                None
            }
        };
        let turns = |i: usize, j: usize| {
            let (r, z) = (of(&at_radius, i), of(&at_level, j));
            bands.map_or(r < edge, |(.., turning)| {
                // The shaft turns up to the surface, and the cells around it with it.
                (within(z, turning) && r < edge) || (z > turning[1] && i <= 1)
            })
        };
        let whole = self.whole.is_some();
        let (radii, levels): (Vec<f64>, Vec<f64>) = (
            radii.iter().map(|r| r.0).collect(),
            levels.iter().map(|l| l.0).collect(),
        );
        let mut drawing = Drawing::default();
        for (n, half) in halves.iter().enumerate() {
            let from = half.rings.start;
            let zone = |i: usize, j: usize| {
                let turns = match self.moving {
                    Some(_) => n == 0,
                    None => turns(i, j),
                };
                if turns { ZONE } else { "" }
            };
            let [turning, still] = SEAM.map(|s| s.0);
            Blocks {
                radii: radii.get(from..=half.rings.end).unwrap_or_default(),
                levels: &levels,
                rings: rings.get(half.rings.clone()).unwrap_or_default(),
                sectors: &half.sectors,
                layers: &layers,
                even: half.even.as_ref().map(|_| edge_at - from),
                solid: &|k, i, j| {
                    solid(
                        half.parts.get(k).copied().unwrap_or(Part::Fluid),
                        from + i,
                        j,
                    )
                },
                zone: &zone,
                angle: &|k, r, z| match &half.even {
                    Some(at) if r == edge => at.get(k).copied().unwrap_or(0.0),
                    _ => half.cuts.get(k).map_or(0.0, |c| angle(c, r, z)),
                },
                inside: match n {
                    0 => (!whole).then_some(ROTOR),
                    _ => Some(still),
                },
                outside: if half.rings.end == rings.len() {
                    TANK
                } else {
                    turning
                },
                below: if whole { TANK } else { SECTION },
                above: if whole { SURFACE } else { SECTION },
                part: self.passage.then(|| (period, SIDES.map(|s| s.0))),
            }
            .draw(&mut drawing);
        }
        let [first, second] = SIDES;
        let [turning, stays] = SEAM;
        let dict = drawing.dict(&[
            (ROTOR, "wall"),
            (TANK, "wall"),
            (BAFFLES, "wall"),
            (SECTION, "empty"),
            (SURFACE, "symmetryPlane"),
            first,
            second,
            turning,
            stays,
        ]);
        Ok((dict, around))
    }

    /// How many faces the seam between the rotor and the tank has once around: enough for the
    /// cells of both, and as many past every blade as past every baffle.
    fn around(&self, halves: &[Half], times: [usize; 2]) -> usize {
        let needs =
            |(half, times): (&Half, usize)| half.per_part(times).iter().sum::<usize>() * times;
        let most = halves.iter().zip(times).map(needs).max().unwrap_or(1);
        let [blades, baffles] = times;
        // Twice, for a blade to be half way between two baffles.
        let apart = 2 * blades * baffles / self.repeats().max(1);
        most.div_ceil(apart) * apart
    }
}

/// The rings about the shaft that share their cuts: all of them, or those of the rotor or of the
/// tank when one slides along the other.
struct Half {
    cuts: Vec<Cut>,
    sectors: Vec<Spread>,
    parts: Vec<Part>,
    rings: std::ops::Range<usize>,
    /// Where each cut is along the seam, whose faces are all as wide.
    even: Option<Vec<f64>>,
}

impl Half {
    fn new(sectors: Vec<(Spread, Part)>, cuts: Vec<Cut>, rings: std::ops::Range<usize>) -> Self {
        let (sectors, parts) = sectors.into_iter().unzip();
        Self {
            cuts,
            sectors,
            parts,
            rings,
            even: None,
        }
    }

    /// Gives it `around` cells once around, the same in each of the `times` that its blades or
    /// baffles come, for it to slide.
    fn slide(&mut self, around: usize, times: usize) {
        let mut cells = self.per_part(times);
        let free: Vec<usize> = (0..cells.len())
            .filter(|&n| self.parts.get(n) == Some(&Part::Fluid))
            .collect();
        let more = (around / times).saturating_sub(cells.iter().sum());
        for (i, &n) in free.iter().enumerate() {
            if let Some(cells) = cells.get_mut(n) {
                *cells += more / free.len() + usize::from(i < more % free.len());
            }
        }
        let step = 2.0 * PI / around as f64;
        // The middle of a blade or of a baffle is on a face's edge, or by it.
        let first = self.cuts.first().map_or(0.0, |c| c.middle);
        let thick = if self.parts.first() == Some(&Part::Fluid) {
            0
        } else {
            cells.first().copied().unwrap_or(0)
        };
        let mut at = (first / step).round() - (thick / 2) as f64;
        let mut even = Vec::new();
        for (sector, &n) in self.sectors.iter_mut().zip(cells.iter().cycle()) {
            even.push(at * step);
            at += n as f64;
            *sector = sector.clone().with(n);
        }
        self.even = Some(even);
    }

    /// The cells each sector of one of `times` equal parts of a turn needs: an even number the
    /// one that is a blade or a baffle.
    fn per_part(&self, times: usize) -> Vec<usize> {
        let each = (self.sectors.len() / times).max(1);
        let mut cells = vec![0; each];
        for (n, (sector, part)) in self.sectors.iter().zip(&self.parts).enumerate() {
            let needs = match part {
                Part::Fluid => sector.cells(),
                _ => sector.cells().next_multiple_of(2),
            };
            if let Some(cells) = cells.get_mut(n % each) {
                *cells = needs.max(*cells);
            }
        }
        cells
    }
}
