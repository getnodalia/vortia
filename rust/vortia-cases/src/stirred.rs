// SPDX-License-Identifier: MIT OR Apache-2.0
//! A tank stirred by blades on a shaft, seen from above: the section across the middle of the
//! blades. Incompressible and steady, laminar at low Reynolds numbers and with the realizable k-ε
//! model above.
//!
//! The fluid around the blades is solved in a frame that turns with them (`MRFProperties`), so
//! that the flow is steady although the blades turn. The blades stay where they are drawn: with
//! baffles on the tank's wall the answer is that of this position of the ones before the others.
//! Without blades the rotor is a plain cylinder, and without baffles the flow between it and the
//! tank is known exactly, which is what there is to compare with.
//!
//! Being a section, there is no flow above nor below the blades: they push it around and outwards,
//! and what a real impeller draws in from both sides is not there. The torque is that of each metre
//! of blade, and not a figure to compare with the power numbers of whole impellers.
//!
//! The mesh is made of rings about the shaft, all cut at the same angles: at the sides of the
//! blades and of the baffles. The blocks inside a blade or a baffle are left out.

use std::f64::consts::PI;

use crate::duct::{Eddies, EddyModel, Relaxation, settings};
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
/// How much each cell grows away from a wall.
const GROWTH: f64 = 1.2;
/// The widest a block may be, in radians.
const WIDEST: f64 = 0.55 * PI;

/// The patches of the case.
pub const ROTOR: &str = "rotor";
pub const TANK: &str = "tank";
pub const BAFFLES: &str = "baffles";
/// The record of the forces on the walls that stand still.
const STILL_RECORD: &str = "forcesStill";
/// The zone of the cells that turn.
const ZONE: &str = "turning";

/// A tank with a rotor in the middle.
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
            cells: 120,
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

/// The cells along one side of a block: their number and how they are spread.
struct Spread {
    cells: usize,
    grading: String,
}

impl StirredTank {
    /// Sets one number by its name: `tank-diameter`, `rotor-diameter`, `shaft-diameter`, `blades`,
    /// `blade-thickness`, `baffles`, `baffle-width`, `baffle-thickness`, `blade-angle`, `rpm`,
    /// `viscosity`, `density`, `y-plus`, `realizable-k-epsilon` (1 takes that model, 0 k-ω SST),
    /// `cells`.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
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
            _ => return Err(crate::unknown(name, "a stirred tank")),
        }
        Ok(())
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

    /// The first blade's angle in radians.
    fn first_blade(&self) -> f64 {
        match self.blade_angle {
            Some(degrees) => degrees.to_radians(),
            // The blades and the baffles are apart by whole steps of a turn over the least common
            // multiple of how many there are, so half a step is the middle.
            None if self.blades > 0 && self.baffles > 0 => {
                let (mut a, mut b) = (self.blades, self.baffles);
                while b > 0 {
                    (a, b) = (b, a % b);
                }
                PI / (self.blades / a * self.baffles) as f64
            }
            None => 0.0,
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

    /// The angles the rings are cut at, in order around the turn from the first.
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
        for (i, &(middle, half, wide, of)) in parts.iter().enumerate() {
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
        let mut radii = vec![tip];
        if self.blades > 0 {
            let shaft = 0.5 * size("the shaft's diameter", self.shaft_diameter, 1.0e3)?;
            let thickness = size("the blades' thickness", self.blade_thickness, 1.0e3)?;
            if shaft > 0.9 * tip {
                return Err(CaseError::Invalid(
                    "the shaft must be thinner than nine tenths of the rotor".into(),
                ));
            }
            // They must not touch each other where they start.
            if thickness * self.blades as f64 > 0.8 * 2.0 * PI * shaft || thickness > shaft {
                return Err(CaseError::Invalid(
                    "the blades do not fit around the shaft: use fewer or thinner ones, or a wider shaft"
                        .into(),
                ));
            }
            radii.insert(0, shaft);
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
        let edge = 0.5 * (tip + inner);
        radii.push(edge);
        radii.push(inner);
        if self.baffles > 0 {
            radii.push(tank);
        }
        let cells = count("the cells across the tank", self.cells, 24, 4000)?;
        let mesh = self.mesh(&radii, [tip, inner], cells)?;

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
            text.push_str("    frontAndBack\n    {\n        type            empty;\n    }\n}\n");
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
            velocity: 0.9,
            eddies: 0.8,
            steep_mesh: false,
        };
        // Nothing fixes the pressure of a flow with no way out.
        // The torque is there long before the last cell is still, and behind the blades of a fast
        // rotor some never are: it swings about its mean.
        let ends = if self.is_laminar() {
            "change          0.001;"
        } else {
            "change          0.01;\n        swinging        yes;"
        };
        let level = format!(
            "    pRefCell        0;\n    pRefValue       0;\n    // Ends when the torque no longer moves by more than this part.\n    forcesControl\n    {{\n        {ends}\n        iterations      500;\n    }}\n"
        );
        let fluid = settings((self.eddies(), self.model), (nu, 1.0, 1.0), &relax, &level);
        files.extend(fluid.into_iter().map(|f| self.without_heat(f, density)));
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

    /// One of the files of a flow with heat, without it, and with the density in its place.
    fn without_heat(&self, file: File, density: f64) -> File {
        let mut text = String::new();
        for line in file.text.lines() {
            match line.split_whitespace().next() {
                Some("div(phi,T)" | "T" | "Pr" | "Prt") => {}
                Some("rhoCp") => {
                    text.push_str(&format!("rho             {density};\n"));
                }
                _ => {
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
        File { text, ..file }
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

    fn mesh(&self, radii: &[f64], [tip, inner]: [f64; 2], across: usize) -> Result<String> {
        let (blades, baffles) = (self.blades > 0, self.baffles > 0);
        let tank = radii.last().copied().unwrap_or(inner);
        let largest = 2.0 * tank / across as f64;
        let first = self.first(tip, largest)?;
        let cuts = self.cuts([tip, inner])?;
        let (n_cuts, n_radii) = (cuts.len(), radii.len());
        // How far to a side of its middle a cut is at each ring: a blade is as thick at its tip as
        // where it starts, and goes on at the same angle past it, as a baffle does before it.
        let angle = |cut: &Cut, r: f64| {
            let r = match cut.of {
                Part::Blade => r.min(tip),
                Part::Baffle => r.max(inner),
                Part::Fluid => return cut.middle,
            };
            cut.middle + (cut.aside / r).asin()
        };

        // Which rings end in a wall, on the inside and on the outside.
        let rings: Vec<Spread> = radii
            .windows(2)
            .enumerate()
            .map(|(i, r)| {
                let (from, to) = (r.first().copied(), r.last().copied());
                let (from, to) = (from.unwrap_or(0.0), to.unwrap_or(0.0));
                let at_tip = from <= tip;
                let at_wall = i + 2 == n_radii || (baffles && i + 3 == n_radii);
                let ends = [at_tip, at_wall || (blades && i == 0)];
                spread(to - from, ends.map(|wall| wall.then_some(first)), largest)
            })
            .collect::<Result<_>>()?;
        let edge = 0.5 * (tip + inner);
        let sectors: Vec<(Spread, Part)> = (0..n_cuts)
            .map(|k| {
                let (Some(a), Some(b)) = (cuts.get(k), cuts.get((k + 1) % n_cuts)) else {
                    return Err(CaseError::Mesh("the rings have no cuts".into()));
                };
                let mut turn = angle(b, edge) - angle(a, edge);
                if turn <= 0.0 {
                    turn += 2.0 * PI;
                }
                // The size a cell has at the wall it is by, seen from the shaft.
                let wall = |cut: &Cut| match cut.of {
                    Part::Blade => Some(first / tip),
                    Part::Baffle => Some(first / inner),
                    Part::Fluid => None,
                };
                let inside = a.of == b.of && a.of != Part::Fluid && a.middle == b.middle;
                let part = if inside && a.aside < 0.0 {
                    a.of
                } else {
                    Part::Fluid
                };
                Ok((spread(turn, [wall(a), wall(b)], largest / edge)?, part))
            })
            .collect::<Result<_>>()?;
        let total: usize = rings.iter().map(|r| r.cells).sum::<usize>()
            * sectors.iter().map(|s| s.0.cells).sum::<usize>();
        if total as u64 > MAX_CELLS {
            return Err(CaseError::Invalid(format!(
                "{total} cells is more than the {MAX_CELLS} a new case may have"
            )));
        }

        let depth = 0.1 * 2.0 * tip;
        let mut dict = format!("{}vertices\n(\n", header("dictionary", "", "blockMeshDict"));
        for z in [0.0, depth] {
            for cut in &cuts {
                for &r in radii {
                    let a = angle(cut, r);
                    dict.push_str(&format!("    ({} {} {z})\n", r * a.cos(), r * a.sin()));
                }
            }
        }
        let layer = n_cuts * n_radii;
        let at = |cut: usize, ring: usize| (cut % n_cuts) * n_radii + ring;
        let side = |a: usize, b: usize| format!("({a} {b} {} {})", b + layer, a + layer);
        let (mut blocks, mut arcs) = (String::new(), String::new());
        let (mut rotor, mut wall, mut plates) = (Vec::new(), Vec::new(), Vec::new());
        let mut flat = Vec::new();
        for (k, (sector, part)) in sectors.iter().enumerate() {
            for (i, ring) in rings.iter().enumerate() {
                let solid = match part {
                    Part::Blade => i == 0,
                    Part::Baffle => i + 1 == rings.len(),
                    Part::Fluid => false,
                };
                let (near, far) = (
                    side(at(k, i), at(k + 1, i)),
                    side(at(k, i + 1), at(k + 1, i + 1)),
                );
                if solid {
                    let sides = [
                        side(at(k, i), at(k, i + 1)),
                        side(at(k + 1, i), at(k + 1, i + 1)),
                    ];
                    let (of, end) = if *part == Part::Blade {
                        (&mut rotor, far)
                    } else {
                        (&mut plates, near)
                    };
                    of.extend(sides);
                    of.push(end);
                    continue;
                }
                if i == 0 {
                    rotor.push(near);
                }
                if i + 1 == rings.len() {
                    wall.push(far);
                }
                let corners = |z: usize| {
                    [at(k, i), at(k, i + 1), at(k + 1, i + 1), at(k + 1, i)]
                        .map(|v| (v + z).to_string())
                        .join(" ")
                };
                let (bottom, top) = (corners(0), corners(layer));
                // The turning cells end between the tips and what stands still.
                let zone = if radii.get(i + 1).is_some_and(|&r| r <= edge) {
                    ZONE
                } else {
                    ""
                };
                blocks.push_str(&format!(
                    "    hex ({bottom} {top}) {zone} ({} {} 1) simpleGrading ({} {} 1)\n",
                    ring.cells, sector.cells, ring.grading, sector.grading
                ));
                flat.push(format!("({bottom}) ({top})"));
            }
            let (Some(a), Some(b)) = (cuts.get(k), cuts.get((k + 1) % n_cuts)) else {
                continue;
            };
            for (i, &r) in radii.iter().enumerate() {
                // The side of a solid has no block to curve.
                if (*part == Part::Blade && i == 0) || (*part == Part::Baffle && i + 1 == n_radii) {
                    continue;
                }
                let (from, mut to) = (angle(a, r), angle(b, r));
                if to <= from {
                    to += 2.0 * PI;
                }
                let middle = 0.5 * (from + to);
                for (z, height) in [(0, 0.0), (layer, depth)] {
                    arcs.push_str(&format!(
                        "    arc {} {} ({} {} {height})\n",
                        at(k, i) + z,
                        at(k + 1, i) + z,
                        r * middle.cos(),
                        r * middle.sin()
                    ));
                }
            }
        }
        dict.push_str(&format!(
            ");\n\nblocks\n(\n{blocks});\n\nedges\n(\n{arcs});\n\nboundary\n(\n"
        ));
        for (name, kind, faces) in [
            (ROTOR, "wall", rotor),
            (TANK, "wall", wall),
            (BAFFLES, "wall", plates),
            ("frontAndBack", "empty", flat),
        ] {
            if !faces.is_empty() {
                dict.push_str(&format!(
                    "    {name}\n    {{\n        type {kind};\n        faces ({});\n    }}\n",
                    faces.join(" ")
                ));
            }
        }
        dict.push_str(");\n");
        Ok(dict)
    }
}

/// Spreads cells over `length`: of the size given at the ends that are walls, growing from them up
/// to `largest`.
fn spread(length: f64, ends: [Option<f64>; 2], largest: f64) -> Result<Spread> {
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
            if size * GROWTH > largest {
                break;
            }
            size *= GROWTH;
        }
        let last = start * GROWTH.powi(i32::try_from(n).unwrap_or(1).saturating_sub(1));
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
