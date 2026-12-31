// SPDX-License-Identifier: MIT OR Apache-2.0
//! A tank stirred by blades on a shaft: the section across the middle of the blades, seen from
//! above, or the whole tank in 3D with a disc turbine. Incompressible and steady, laminar at low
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
    /// The rest of the tank, to solve it whole in 3D. `None` is the section.
    pub whole: Option<Whole>,
}

/// What a whole tank has besides its section: a turbine whose blades stand around a disc, below a
/// shaft that comes in from above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Whole {
    /// The depth of the liquid, in metres. Its surface is taken as flat.
    pub liquid_height: f64,
    /// From the bottom of the tank to the middle of the disc.
    pub clearance: f64,
    pub disc_diameter: f64,
    pub disc_thickness: f64,
    pub blade_height: f64,
    /// Along the radius, from its inner end to the tip.
    pub blade_length: f64,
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
        }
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
        let root = tip - size("the blades' length", self.blade_length, tip)?;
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
            blades: 6,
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
            whole: None,
        }
    }
}

/// The rings, the angles and the levels the blocks of a mesh are cut at, and what stands in them.
struct Blocks<'a> {
    radii: Vec<f64>,
    levels: Vec<f64>,
    rings: Vec<Spread>,
    sectors: Vec<Spread>,
    layers: Vec<Spread>,
    /// The wall a block is part of, by sector, ring and layer. `None` is fluid.
    solid: &'a dyn Fn(usize, usize, usize) -> Option<&'static str>,
    /// Whether a block turns with the rotor, by ring and layer.
    turns: &'a dyn Fn(usize, usize) -> bool,
    /// The angle of a cut at a radius.
    angle: &'a dyn Fn(usize, f64) -> f64,
    /// What is inside the first ring, when it does not start at the axis.
    inside: Option<&'static str>,
    /// What is under the first layer and over the last.
    below: &'static str,
    above: &'static str,
    /// What the sectors add up to, in radians, when that is not a whole turn.
    part: Option<f64>,
}

impl Blocks<'_> {
    /// The `blockMeshDict` of the blocks of fluid. `kinds` are the patches there may be.
    fn dict(&self, kinds: &[(&'static str, &'static str)]) -> String {
        let (n_cuts, n_rings, n_layers) = (self.sectors.len(), self.rings.len(), self.layers.len());
        let what = |k: usize, i: usize, j: usize| (self.solid)(k % n_cuts, i, j);
        // The vertices some block has, numbered as they are met.
        let mut numbers = std::collections::HashMap::new();
        let mut points = String::new();
        // After the last sector comes the first, a turn away or what they add up to.
        let angle = |k: usize, r: f64| {
            let past = if k < n_cuts {
                0.0
            } else {
                self.part.unwrap_or(2.0 * PI)
            };
            (self.angle)(k % n_cuts, r) + past
        };
        let mut at = |k: usize, i: usize, j: usize| {
            let r = self.radii.get(i).copied().unwrap_or(0.0);
            // The cuts all meet at the axis, and the last with the first after a whole turn.
            let k = match self.part {
                _ if r <= 0.0 => 0,
                None => k % n_cuts,
                Some(_) => k,
            };
            let next = numbers.len();
            *numbers.entry((k, i, j)).or_insert_with(|| {
                let (a, z) = (angle(k, r), self.levels.get(j).copied().unwrap_or(0.0));
                points.push_str(&format!("    ({} {} {z})\n", r * a.cos(), r * a.sin()));
                next
            })
        };
        let mut blocks = String::new();
        let mut patches: Vec<Vec<String>> = vec![Vec::new(); kinds.len()];
        for (k, sector) in self.sectors.iter().enumerate() {
            for (i, ring) in self.rings.iter().enumerate() {
                for (j, layer) in self.layers.iter().enumerate() {
                    if what(k, i, j).is_some() {
                        continue;
                    }
                    let mut corners = [(0, 0), (1, 0), (1, 1), (0, 1)]
                        .map(|(a, b)| [0, 1].map(|c| at(k + b, i + a, j + c)));
                    let text = |v: [usize; 4]| v.map(|v| v.to_string()).join(" ");
                    let (bottom, top) = (text(corners.map(|c| c[0])), text(corners.map(|c| c[1])));
                    let zone = if (self.turns)(i, j) { ZONE } else { "" };
                    blocks.push_str(&format!(
                        "    hex ({bottom} {top}) {zone} ({} {} {}) simpleGrading ({} {} {})\n",
                        ring.cells,
                        sector.cells,
                        layer.cells,
                        ring.grading,
                        sector.grading,
                        layer.grading
                    ));
                    let [before, after] = SIDES.map(|s| self.part.map(|_| s.0));
                    // The four sides, from the one towards the axis on, each with what is past it.
                    let past = [
                        if i > 0 {
                            what(k, i - 1, j)
                        } else {
                            self.inside
                        },
                        what(k + n_cuts - 1, i, j).or(before.filter(|_| k == 0)),
                        if i + 1 < n_rings {
                            what(k, i + 1, j)
                        } else {
                            Some(TANK)
                        },
                        what(k + 1, i, j).or(after.filter(|_| k + 1 == n_cuts)),
                    ];
                    corners.rotate_right(1);
                    let mut walls = Vec::new();
                    for (n, wall) in past.into_iter().enumerate() {
                        if let (Some(wall), Some(a), Some(b)) =
                            (wall, corners.get(n), corners.get((n + 1) % 4))
                        {
                            walls.push((wall, text([a[0], b[0], b[1], a[1]])));
                        }
                    }
                    let under = if j > 0 {
                        what(k, i, j - 1)
                    } else {
                        Some(self.below)
                    };
                    let over = if j + 1 < n_layers {
                        what(k, i, j + 1)
                    } else {
                        Some(self.above)
                    };
                    walls.extend(under.map(|w| (w, bottom)));
                    walls.extend(over.map(|w| (w, top)));
                    for (wall, face) in walls {
                        let of = kinds.iter().position(|p| p.0 == wall);
                        if let Some(list) = of.and_then(|p| patches.get_mut(p)) {
                            list.push(format!("({face})"));
                        }
                    }
                }
            }
        }
        // The sides that follow a ring, where there is fluid around them.
        let mut arcs = String::new();
        for k in 0..n_cuts {
            for (i, &r) in self.radii.iter().enumerate().filter(|(_, r)| **r > 0.0) {
                let middle = 0.5 * (angle(k, r) + angle(k + 1, r));
                for (j, &z) in self.levels.iter().enumerate() {
                    let fluid = [(i.checked_sub(1), j), (Some(i), j)]
                        .into_iter()
                        .flat_map(|(ring, j)| [(ring, j.checked_sub(1)), (ring, Some(j))])
                        .any(|b| match b {
                            (Some(i), Some(j)) if i < n_rings && j < n_layers => {
                                what(k, i, j).is_none()
                            }
                            _ => false,
                        });
                    if fluid {
                        arcs.push_str(&format!(
                            "    arc {} {} ({} {} {z})\n",
                            at(k, i, j),
                            at(k + 1, i, j),
                            r * middle.cos(),
                            r * middle.sin()
                        ));
                    }
                }
            }
        }
        let mut dict = format!(
            "{}vertices\n(\n{points});\n\nblocks\n(\n{blocks});\n\nedges\n(\n{arcs});\n\nboundary\n(\n",
            header("dictionary", "", "blockMeshDict")
        );
        for ((name, kind), faces) in kinds.iter().zip(&patches) {
            if !faces.is_empty() {
                dict.push_str(&format!(
                    "    {name}\n    {{\n        type {kind};\n        faces ({});\n    }}\n",
                    faces.join(" ")
                ));
            }
        }
        dict.push_str(");\n");
        dict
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

/// The cells along one side of a block: their number and how they are spread.
struct Spread {
    cells: usize,
    grading: String,
}

impl StirredTank {
    /// Sets one number by its name: `tank-diameter`, `rotor-diameter`, `shaft-diameter`, `blades`,
    /// `blade-thickness`, `baffles`, `baffle-width`, `baffle-thickness`, `blade-angle`, `rpm`,
    /// `viscosity`, `density`, `y-plus`, `realizable-k-epsilon` (1 takes that model, 0 k-ω SST),
    /// `cells`, `passage` (1 solves the part of the turn that repeats); `whole` (1 solves the whole tank, with a turbine of the usual proportions) and after
    /// it `liquid-height`, `clearance`, `disc-diameter`, `disc-thickness`, `blade-height`,
    /// `blade-length`.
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
    fn cuts(&self, [tip, inner]: [f64; 2]) -> Result<Vec<Cut>> {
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
        add(
            self.blades,
            self.first_blade(),
            self.blade_thickness,
            tip,
            Part::Blade,
        );
        add(
            self.baffles,
            0.0,
            self.baffle_thickness,
            inner,
            Part::Baffle,
        );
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
                Some(whole) => whole.root(tip, shaft)?,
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
        let mesh = self.mesh([tip, inner, tank], cells)?;

        let omega = self.omega();
        let fast = omega.abs() * tip;
        let field = |class: &str, path: &'static str, dims: &str, internal: &str, wall: &str| {
            let mut text = format!(
                "{}dimensions      {dims};\n\ninternalField   uniform {internal};\n\nboundaryField\n{{\n",
                header(class, "", path.trim_start_matches("0/"))
            );
            for patch in self.walls() {
                text.push_str(&format!("    {patch}\n    {{\n"));
                for line in wall.lines() {
                    text.push_str(&format!("        {line}\n"));
                }
                text.push_str("    }\n");
            }
            if self.passage {
                for (side, _) in SIDES {
                    text.push_str(&format!(
                        "    {side}\n    {{\n        type            cyclic;\n    }}\n"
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
            File {
                path: "constant/MRFProperties",
                text: format!(
                    "{}// The cells that turn with the rotor, and its walls with them: {} rpm.\nrotor\n{{\n    cellZone        {ZONE};\n    active          yes;\n    nonRotatingPatches ();\n    origin          (0 0 0);\n    axis            (0 0 1);\n    omega           {omega};\n}}\n",
                    header("dictionary", "constant", "MRFProperties"),
                    self.rpm
                ),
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
            application: "simpleFoam",
        })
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
    /// tank whose baffles start at `inner`.
    fn mesh(&self, [tip, inner, tank]: [f64; 3], across: usize) -> Result<String> {
        let largest = 2.0 * tank / across as f64;
        let first = self.first(tip, largest)?;
        let cuts = self.cuts([tip, inner])?;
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
        let root = self.whole.map_or(shaft, |w| tip - w.blade_length);
        if bladed {
            radii.insert(0, (shaft, Some(first)));
        }
        if let Some(w) = self.whole {
            for r in [root, 0.5 * w.disc_diameter] {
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
                let half = 0.5 * w.disc_thickness;
                let (disc, blade) = (
                    [w.clearance - half, w.clearance + half],
                    [-0.5, 0.5].map(|s| w.clearance + s * w.blade_height),
                );
                let turning = [
                    blade[0] - w.blade_height.min(0.5 * blade[0]),
                    blade[1] + w.blade_height.min(0.5 * (w.liquid_height - blade[1])),
                ];
                let levels = vec![
                    (0.0, Some(still)),
                    (turning[0], None),
                    (blade[0], Some(fine)),
                    (disc[0], Some(first)),
                    (disc[1], Some(first)),
                    (blade[1], Some(fine)),
                    (turning[1], None),
                    (w.liquid_height, None),
                ];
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
            vec![Spread {
                cells: 1,
                grading: "1".into(),
            }]
        };

        // How far to a side of its middle a cut is at each ring: a blade is as thick at its tip as
        // where it starts, and goes on at the same angle past it, as a baffle does before it.
        let angle = |cut: &Cut, r: f64| {
            let r = match cut.of {
                Part::Blade => r.max(root).min(tip),
                Part::Baffle => r.max(inner),
                Part::Fluid => return cut.middle,
            };
            cut.middle + (cut.aside / r).asin()
        };
        // The cells of a whole tank are as wide as they may be by its wall.
        let wide = if self.whole.is_some() { inner } else { edge };
        let period = 2.0 * PI / self.times() as f64;
        let sectors: Vec<(Spread, Part)> = cuts
            .iter()
            .zip(cuts.iter().cycle().skip(1))
            .map(|(a, b)| {
                let mut turn = angle(b, edge) - angle(a, edge);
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
                Ok((
                    spread(turn, [wall(a), wall(b)], largest / wide, growth)?,
                    part,
                ))
            })
            .collect::<Result<_>>()?;
        let total = [
            rings.iter().map(|r| r.cells).sum::<usize>(),
            sectors.iter().map(|s| s.0.cells).sum(),
            layers.iter().map(|l| l.cells).sum(),
        ]
        .into_iter()
        .fold(1_u64, |n, m| n.saturating_mul(m as u64));
        if total > MAX_CELLS {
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
        let parts: Vec<Part> = sectors.iter().map(|s| s.1).collect();
        let solid = |k: usize, i: usize, j: usize| {
            let (r, z) = (of(&at_radius, i), of(&at_level, j));
            let part = parts.get(k).copied().unwrap_or(Part::Fluid);
            let blade = part == Part::Blade
                && within(r, [root, tip])
                && bands.is_none_or(|(_, blade, _)| within(z, blade));
            // The disc, and the shaft that comes to it from above.
            let hub = self.whole.zip(bands).is_some_and(|(w, (disc, ..))| {
                (within(z, disc) && r < 0.5 * w.disc_diameter) || (z > disc[1] && r < shaft)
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
        let blocks = Blocks {
            radii: radii.iter().map(|r| r.0).collect(),
            levels: levels.iter().map(|l| l.0).collect(),
            rings,
            sectors: sectors.into_iter().map(|s| s.0).collect(),
            layers,
            solid: &solid,
            turns: &turns,
            angle: &|k, r| cuts.get(k).map_or(0.0, |c| angle(c, r)),
            inside: (!whole).then_some(ROTOR),
            below: if whole { TANK } else { SECTION },
            above: if whole { SURFACE } else { SECTION },
            part: self.passage.then_some(period),
        };
        let [first, second] = SIDES;
        Ok(blocks.dict(&[
            (ROTOR, "wall"),
            (TANK, "wall"),
            (BAFFLES, "wall"),
            (SECTION, "empty"),
            (SURFACE, "symmetryPlane"),
            first,
            second,
        ]))
    }
}

/// Spreads cells over `length`: of the size given at the ends that are walls, each cell
/// `growth` times the one before up to `largest`.
fn spread(length: f64, ends: [Option<f64>; 2], largest: f64, growth: f64) -> Result<Spread> {
    // What there is for each end to grow in: half the way when both are walls.
    let room = if ends.iter().all(Option::is_some) {
        0.5 * length
    } else {
        length
    };
    // The cells from a wall until they are as large as they may be: how many, over what length and
    // how many times larger the last is.
    let from_wall = |first: f64| {
        let (mut n, mut size, mut total) = (0_usize, first.min(largest), 0.0);
        let start = size;
        while total < room && n < 1000 {
            total += size;
            n += 1;
            if size * growth > largest {
                break;
            }
            size *= growth;
        }
        let last = start * growth.powi(i32::try_from(n).unwrap_or(1).saturating_sub(1));
        (n, total.min(room), last / start)
    };
    let [near, far] = ends.map(|e| e.map(from_wall));
    let taken: f64 = [near, far].iter().flatten().map(|w| w.1).sum();
    let left = length - taken;
    let mut sections = Vec::new();
    if let Some((n, l, ratio)) = near {
        sections.push((l, n, ratio));
    }
    if left > 0.25 * largest || sections.is_empty() && far.is_none() {
        sections.push((left, (left / largest).ceil().max(1.0) as usize, 1.0));
    } else if let Some(s) = sections.first_mut() {
        s.0 += left.max(0.0);
    }
    if let Some((n, l, ratio)) = far {
        sections.push((l, n, 1.0 / ratio));
    }
    let cells: usize = sections.iter().map(|s| s.1).sum();
    if cells < 2 {
        return Ok(Spread {
            cells: 2,
            grading: "1".into(),
        });
    }
    if cells > 100_000 {
        return Err(CaseError::Invalid(
            "the cells at the walls are too thin for this tank: raise y-plus".into(),
        ));
    }
    let parts: Vec<String> = sections
        .iter()
        .map(|(l, n, ratio)| format!("({} {} {ratio})", l / length, *n as f64 / cells as f64))
        .collect();
    Ok(Spread {
        cells,
        grading: format!("({})", parts.join(" ")),
    })
}
