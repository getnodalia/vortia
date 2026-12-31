// SPDX-License-Identifier: MIT OR Apache-2.0
//! Flow across a bank of tubes, far from its first rows: a heat exchanger's bundle, a boiler's or
//! a radiator's. Incompressible and steady, laminar at low Reynolds numbers and k-ω SST above.
//!
//! Deep in a bank every row sees the same flow, so what is solved is one period of it: what leaves
//! on the right comes in on the left. No inlet is given but the mean speed, held by a
//! `meanVelocityForce`, and the pressure gradient that takes is a result. The temperature repeats
//! in shape but goes on rising, which `constant/periodicHeat` accounts for.
//!
//! A flow that is followed in time ([`TubeBank::in_time`]) sheds eddies that swing from side to side,
//! so there is no plane of symmetry in it: the period then has the whole of the space between two
//! tubes of a row, which repeats itself upwards too, and two rows, because with one every tube
//! would have to do the same at once and none does. What is read are means over time.
//!
//! In a steady one, by symmetry, it is enough to solve from the middle of a tube to half a pitch
//! above. Around each half tube there are three blocks, one towards each of the sides of its share
//! of the space. In a staggered bank the next tube is the same upside down, and the line between
//! the two leans so as to cross that from one tube to the other squarely.

use crate::duct::{Eddies, EddyModel, Relaxation, settings};
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::unsteady::{control, force_record, schemes, solution};
use crate::{MAX_CELLS, count, size};

/// The Reynolds number, on the speed between the tubes and their diameter, up to which the flow is
/// taken as laminar. Up to there k-ω SST gives the same; past it a laminar flow does not settle.
const LAMINAR: f64 = 300.0;
/// Up to this `y⁺` the mesh resolves the wall; above it wall functions stand for the layer.
const RESOLVED: f64 = 5.0;
/// The closest the centres of two tubes may be, in diameters.
const CLOSEST: f64 = 1.1;
/// The least a tube may have between it and the edge of its share of the space, in diameters.
const LEAST_GAP: f64 = 0.02;

/// How long a bank is followed unless it is told, in times that the flow between the tubes takes
/// to go one diameter.
const DURATION: f64 = 100.0;
/// The share of the run that is left out of the means, for the swinging to grow.
pub const TUBE_BANK_START: f64 = 0.4;
/// How fast the flow starts across the bank, to one side in one row and to the other in the next, in
/// mean speeds. One that starts the same on both sides of the tubes takes most of the run to swing.
const ASIDE: f64 = 0.3;
/// How many times the fields of a run in time are written.
const WRITES: f64 = 40.0;
/// How many times each step finds the pressure. The lines of the mesh cross the slanted ones between
/// two tubes far from squarely, and with two of them a flow that is steady swung by itself.
const CORRECTIONS: usize = 4;
/// The name of the record that averages the flow.
const AVERAGES: &str = "averages";

/// How a bank is followed in time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InTime {
    /// How much time is simulated, in seconds; `None` takes 100 times what the flow between the
    /// tubes takes to go one diameter.
    pub duration: Option<f64>,
    /// The Courant number the time step keeps to.
    pub courant: f64,
}

impl Default for InTime {
    fn default() -> Self {
        Self {
            duration: None,
            courant: 2.0,
        }
    }
}

/// How the rows of tubes follow each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TubeArrangement {
    /// Each row is moved half a pitch across from the one before.
    Staggered,
    /// Each tube is straight behind the one before.
    InLine,
}

/// What the tubes do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TubeWall {
    /// They are held at a temperature, in K.
    Temperature(f64),
    /// They give this heat flux to the fluid, in W/m² (negative cools).
    HeatFlux(f64),
}

/// One period of a bank of tubes.
#[derive(Debug, Clone, PartialEq)]
pub struct TubeBank {
    pub arrangement: TubeArrangement,
    /// The outer diameter of the tubes, in metres.
    pub diameter: f64,
    /// Between the centres of two tubes of a row, in metres.
    pub transverse_pitch: f64,
    /// Between one row and the next, in metres.
    pub longitudinal_pitch: f64,
    /// The speed the fluid would have without the tubes, which is that ahead of the bank, in m/s.
    pub speed: f64,
    /// Kinematic viscosity, in m²/s.
    pub viscosity: f64,
    pub prandtl: f64,
    /// The fluid's density times its specific heat, in J/(m³ K).
    pub rho_cp: f64,
    /// The mixed temperature of the fluid that enters the period, in K.
    pub bulk_temperature: f64,
    pub wall: TubeWall,
    /// The `y⁺` of the first cell when the flow is turbulent.
    pub y_plus: f64,
    /// Cells around half a tube.
    pub cells_around: usize,
    /// Followed in time, with the results averaged; `None` looks for a steady flow.
    pub in_time: Option<InTime>,
}

impl TubeBank {
    /// The cells around half a tube the sizes across are given for.
    const AROUND: f64 = 96.0;

    /// Water at 300 K across tubes of 10 mm at 400 K, 20 mm apart both ways, at the flow that
    /// gives a Reynolds number of 100: Fluent's tutorial on periodic flow, 0.05 kg/s per metre of
    /// tube through half a pitch.
    pub fn new(arrangement: TubeArrangement) -> Self {
        Self {
            arrangement,
            diameter: 0.01,
            transverse_pitch: 0.02,
            longitudinal_pitch: 0.02,
            speed: 0.005_009,
            viscosity: 1.0048e-6,
            prandtl: 6.99,
            rho_cp: 4.1745e6,
            bulk_temperature: 300.0,
            wall: TubeWall::Temperature(400.0),
            y_plus: 1.0,
            cells_around: 144,
            in_time: None,
        }
    }

    /// Sets one number by its name: `diameter`, `transverse-pitch`, `longitudinal-pitch`, `speed`,
    /// `viscosity`, `prandtl`, `rho-cp`, `bulk-temperature`, `wall-temperature` or `heat-flux`,
    /// `y-plus`, `cells-around`. `unsteady=1` follows the flow in time, and so do `duration`, in
    /// seconds, and `courant`.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        match name {
            "diameter" => self.diameter = value,
            "transverse-pitch" => self.transverse_pitch = value,
            "longitudinal-pitch" => self.longitudinal_pitch = value,
            "speed" => self.speed = value,
            "viscosity" => self.viscosity = value,
            "prandtl" => self.prandtl = value,
            "rho-cp" => self.rho_cp = value,
            "bulk-temperature" => self.bulk_temperature = value,
            "wall-temperature" => self.wall = TubeWall::Temperature(value),
            "heat-flux" => self.wall = TubeWall::HeatFlux(value),
            "y-plus" => self.y_plus = value,
            "cells-around" => self.cells_around = crate::whole(name, value)?,
            "unsteady" => {
                self.in_time = match crate::whole(name, value)? {
                    0 => None,
                    1 => Some(self.in_time.unwrap_or_default()),
                    _ => return Err(CaseError::Invalid("unsteady must be 0 or 1".into())),
                }
            }
            "duration" => {
                self.in_time.get_or_insert_with(InTime::default).duration = Some(value);
            }
            "courant" => self.in_time.get_or_insert_with(InTime::default).courant = value,
            _ => return Err(crate::unknown(name, "a bank of tubes")),
        }
        Ok(())
    }

    /// The mean speed where the tubes leave the least room, in m/s: what the correlations go by.
    pub fn greatest_speed(&self) -> f64 {
        let (d, across, along) = (
            self.diameter,
            self.transverse_pitch,
            self.longitudinal_pitch,
        );
        let mut room = across - d;
        if self.arrangement == TubeArrangement::Staggered {
            // Between one tube and the two of the next row, when that is less.
            room = room.min(2.0 * (along.hypot(0.5 * across) - d));
        }
        self.speed * across / room
    }

    /// The Reynolds number on that speed and the diameter.
    pub fn reynolds(&self) -> f64 {
        self.greatest_speed() * self.diameter / self.viscosity
    }

    pub fn is_laminar(&self) -> bool {
        self.reynolds() < LAMINAR
    }

    /// How much time a run in time follows, in seconds.
    pub fn duration(&self) -> Option<f64> {
        let time = self.in_time?;
        let once = self.diameter / self.greatest_speed();
        Some(time.duration.unwrap_or(DURATION * once))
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

    /// The cells from the tube to the side of its rectangle over a distance `gap`, the least one
    /// there is: their number and how many times larger the last is than the first.
    fn layers(&self, gap: f64, largest: f64) -> Result<(usize, f64)> {
        const GROWTH: f64 = 1.1;
        // More cells around are finer ones across too, so that such meshes make one series.
        let coarser = Self::AROUND / self.cells_around as f64;
        let growth = GROWTH.powf(coarser);
        let d = self.diameter;
        let re = self.reynolds();
        let first = if self.is_laminar() {
            // A tenth of the layer the heat, or the flow if it is thinner, crosses.
            0.1 * coarser * d / (re.max(1.0).sqrt() * self.prandtl.max(1.0).cbrt())
        } else {
            // The most a laminar layer drags the front of a tube: c_f = 5 Re^-1/2.
            let u_tau = self.greatest_speed() * (2.5 / re.sqrt()).sqrt();
            // The centre of the first cell is at y+, so its far side is at twice that.
            2.0 * size("y-plus", self.y_plus, 1.0e4)? * self.viscosity / u_tau
        };
        if first > gap / 4.0 {
            if self.is_laminar() {
                return Ok((8, 1.0));
            }
            return Err(CaseError::Invalid(format!(
                "with y-plus={} there is room for fewer than 4 cells between two tubes: \
                 use y-plus=1, which needs no wall functions",
                self.y_plus
            )));
        }
        // They grow by a tenth each until they are as large as they are around, and stay so.
        for n in 6..2000_usize {
            let last = i32::try_from(n).unwrap_or(i32::MAX) - 1;
            let ratio = (largest / first).clamp(1.0, growth.powi(last));
            let r = ratio.powf(1.0 / f64::from(last));
            let total = (0..n).fold((0.0, first), |(s, x), _| (s + x, x * r)).0;
            if total >= gap {
                return Ok((n, ratio));
            }
        }
        Err(CaseError::Invalid(
            "the cells at the tubes are too thin for this bank: raise y-plus".into(),
        ))
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let d = size("the diameter", self.diameter, 1.0e4)?;
        let across = size("the transverse pitch", self.transverse_pitch, 1.0e6)?;
        let along = size("the longitudinal pitch", self.longitudinal_pitch, 1.0e6)?;
        let speed = size("the speed", self.speed, 1.0e5)?;
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let prandtl = size("the Prandtl number", self.prandtl, 1.0e5)?;
        let rho_cp = size("rho-cp", self.rho_cp, 1.0e9)?;
        let bulk = size("the bulk temperature", self.bulk_temperature, 1.0e5)?;
        let mut pitches = vec![("transverse pitch", across)];
        match self.arrangement {
            TubeArrangement::InLine => pitches.push(("longitudinal pitch", along)),
            // A row may reach into the one before: what counts is how far its tubes are.
            TubeArrangement::Staggered => {
                pitches.push((
                    "distance to the tubes of the next row",
                    along.hypot(0.5 * across),
                ));
            }
        }
        for (name, pitch) in pitches {
            if !(CLOSEST * d..=50.0 * d).contains(&pitch) {
                return Err(CaseError::Invalid(format!(
                    "the {name} must be between {CLOSEST} and 50 diameters, not {:.3}",
                    pitch / d
                )));
            }
        }
        let around = count("the cells around half a tube", self.cells_around, 16, 4000)?;
        let mesh = self.mesh(around)?;
        let cells = mesh.cells;
        if cells > MAX_CELLS {
            return Err(CaseError::Invalid(format!(
                "{cells} cells is more than the {MAX_CELLS} a new case may have"
            )));
        }
        let tubes = match self.wall {
            TubeWall::Temperature(t) => {
                let t = size("the wall temperature", t, 1.0e5)?;
                if t == bulk {
                    return Err(CaseError::Invalid(
                        "the tubes are at the temperature of the fluid: there is no heat to work out"
                            .into(),
                    ));
                }
                format!("type            fixedValue;\nvalue           uniform {t};")
            }
            TubeWall::HeatFlux(q) if q.is_finite() => format!(
                "type            turbulentHeatFluxTemperature;\nheatSource      flux;\nq               uniform {q};\nalphaEff        alphaEff;\nvalue           uniform {bulk};"
            ),
            TubeWall::HeatFlux(_) => {
                return Err(CaseError::Invalid("the heat flux must be a number".into()));
            }
        };

        let sides = if self.in_time.is_some() {
            "cyclic"
        } else {
            "symmetryPlane"
        };
        let field = |class: &str, path: &'static str, dims: &str, internal: &str, wall: &str| {
            let mut text = format!(
                "{}dimensions      {dims};\n\ninternalField   uniform {internal};\n\nboundaryField\n{{\n    tubes\n    {{\n",
                header(class, "", path.trim_start_matches("0/"))
            );
            for line in wall.lines() {
                text.push_str(&format!("        {line}\n"));
            }
            text.push_str("    }\n");
            for (patch, kind) in [
                ("upstream", "cyclic"),
                ("downstream", "cyclic"),
                ("bottom", sides),
                ("top", sides),
                ("frontAndBack", "empty"),
            ] {
                text.push_str(&format!(
                    "    {patch}\n    {{\n        type            {kind};\n    }}\n"
                ));
            }
            text.push_str("}\n");
            File { path, text }
        };
        // The mean over the fluid: what flows through any section fills the space the tubes leave.
        let mean = speed * mesh.whole / mesh.fluid;
        let mut files = vec![
            File {
                path: "system/blockMeshDict",
                text: mesh.dict.clone(),
            },
            field(
                "volVectorField",
                "0/U",
                "[0 1 -1 0 0 0 0]",
                &format!("({mean} 0 0)"),
                "type            noSlip;",
            ),
            field(
                "volScalarField",
                "0/p",
                "[0 2 -2 0 0 0 0]",
                "0",
                "type            zeroGradient;",
            ),
            field(
                "volScalarField",
                "0/T",
                "[0 0 0 1 0 0 0]",
                &bulk.to_string(),
                &tubes,
            ),
            File {
                path: "constant/fvOptions",
                text: format!(
                    "{}// Keeps the flow through the bank: {speed} m/s without the tubes.\nflow\n{{\n    type            meanVelocityForce;\n    selectionMode   all;\n    fields          (U);\n    Ubar            ({mean} 0 0);\n}}\n",
                    header("dictionary", "constant", "fvOptions")
                ),
            },
            File {
                path: "constant/periodicHeat",
                text: format!(
                    "{}// The mixed temperature of the fluid that enters the period, in K.\nbulkTemperature {bulk};\n",
                    header("dictionary", "constant", "periodicHeat")
                ),
            },
        ];
        if self.eddies() != Eddies::None {
            let fast = self.greatest_speed();
            // The eddies the tubes shed: a tenth of the speed, a tenth of the diameter.
            let k = 1.5 * (0.1 * fast).powi(2);
            let omega = k.sqrt() / (0.09_f64.powf(0.25) * 0.1 * d);
            let k_wall = if self.eddies() == Eddies::Resolved {
                // A mesh that reaches the wall sees the eddies die there.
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
                field(
                    "volScalarField",
                    "0/omega",
                    "[0 0 -1 0 0 0 0]",
                    &omega.to_string(),
                    &format!(
                        "type            omegaWallFunction;\nvalue           uniform {omega};"
                    ),
                ),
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
            // The cells between the tubes are far from square: with the whole of each correction a
            // fine mesh diverges.
            pressure: 0.7,
            // The slower these are, the longer the swirl behind the tubes swings before it settles.
            velocity: 0.95,
            eddies: 0.9,
            steep_mesh: false,
        };
        // Nothing fixes the pressure of a flow with no way out.
        let level = "    pRefCell        0;\n    pRefValue       0;\n";
        files.extend(settings(
            (self.eddies(), EddyModel::default()),
            (nu, prandtl, rho_cp),
            &relax,
            level,
        ));
        if let Some(time) = &self.in_time {
            self.follow(time, &mut files, level, &mesh, mean)?;
        }
        Ok(FileSet {
            files,
            block_mesh_dict: mesh.dict,
            raw_mesh: None,
            solid_mesh: None,
            application: if self.in_time.is_some() {
                "pimpleFoam"
            } else {
                "simpleFoam"
            },
        })
    }

    /// Turns the files of a steady bank into those of one followed in time, which records the
    /// forces on the tubes and averages the flow once it swings. `mean` is the speed over the fluid.
    fn follow(
        &self,
        time: &InTime,
        files: &mut [File],
        level: &str,
        mesh: &Mesh,
        mean: f64,
    ) -> Result<()> {
        let duration = size("the duration", self.duration().unwrap_or(0.0), 1.0e9)?;
        let courant = size("the Courant number", time.courant, 100.0)?;
        let fast = self.greatest_speed();
        // The first steps start from a flow that knows nothing of the tubes.
        let first = (0.1 * courant * mesh.around / fast).min(duration / WRITES);
        let depth = 0.5 * self.transverse_pitch;
        let forces = force_record(
            crate::FORCE_RECORD,
            &["tubes".to_owned()],
            ((1.0, 0.0), fast),
            self.diameter,
            // The coefficients are those of one tube.
            2.0 * self.diameter * depth,
        );
        let functions = format!(
            "\nfunctions\n{{\n{forces}    // What `vortia tube-bank` reads.\n    {AVERAGES}\n    {{\n        type            fieldAverage;\n        timeStart       {};\n        fields          ( U {{ mean on; base time; }} p {{ mean on; base time; }} T {{ mean on; base time; }} );\n    }}\n}}\n",
            TUBE_BANK_START * duration
        );
        let carried = if self.eddies() == Eddies::None {
            "T"
        } else {
            "k|omega|T"
        };
        // The cells are numbered block by block, so those of the first row come first.
        let mut start = format!("nonuniform List<vector>\n{}\n(\n", mesh.cells);
        for aside in [ASIDE * mean, -ASIDE * mean] {
            for _ in 0..mesh.cells / 2 {
                start.push_str(&format!("({mean} {aside} 0)\n"));
            }
        }
        start.push(')');
        for f in files {
            match f.path {
                "0/U" => f.text = f.text.replace(&format!("uniform ({mean} 0 0)"), &start),
                "system/controlDict" => {
                    f.text = control(duration, (first, courant), WRITES, &functions);
                }
                "system/fvSchemes" => f.text = schemes(&f.text),
                "system/fvSolution" => f.text = solution(carried, CORRECTIONS, level),
                _ => {}
            }
        }
        Ok(())
    }

    /// The blocks around one tube, or around two in a staggered bank.
    fn mesh(&self, around: usize) -> Result<Mesh> {
        let r = 0.5 * self.diameter;
        let (length, height) = (self.longitudinal_pitch, 0.5 * self.transverse_pitch);
        let (middle, depth) = (0.5 * length, height);
        // The angles, from the back of the tube to its front, where the blocks meet.
        // How much the line between two staggered tubes leans: square to the way from one to the
        // other, unless their shares would then not reach the other side.
        let lean = match self.arrangement {
            TubeArrangement::Staggered => (0.5 * height * height / length).min(0.45 * length),
            TubeArrangement::InLine => 0.0,
        };
        let slant = height.hypot(2.0 * lean);
        let corner = height.atan2(middle - lean);
        let half_turn = std::f64::consts::PI;
        let angles = [0.0, corner, half_turn - corner, half_turn];
        let share = |turn: f64| ((around as f64 * turn / half_turn).round() as usize).max(4);
        let (side, over) = (share(corner), share(half_turn - 2.0 * corner));
        let outer = [
            (length + lean, 0.0),
            (length - lean, height),
            (lean, height),
            (-lean, 0.0),
        ];
        let gap = height.min((middle + lean) * height / slant) - r;
        if gap < LEAST_GAP * self.diameter {
            return Err(CaseError::Invalid(
                "the rows are too close to each other for how far apart their tubes are: raise the longitudinal pitch"
                    .into(),
            ));
        }
        let largest = (slant / side as f64).min((length - 2.0 * lean) / over as f64);
        let (layers, grading) = self.layers(gap, largest)?;

        // The copies of the blocks around half a tube that make the period: how many rows along,
        // whether the tube is at the far side, and whether all of it is seen in a mirror at the
        // near one.
        let copies: &[(usize, bool, bool)] = match (self.arrangement, self.in_time) {
            (TubeArrangement::Staggered, None) => &[(0, false, false), (1, true, false)],
            (TubeArrangement::InLine, None) => &[(0, false, false)],
            (TubeArrangement::Staggered, Some(_)) => &[
                (0, false, false),
                (0, false, true),
                (1, true, false),
                (1, true, true),
            ],
            (TubeArrangement::InLine, Some(_)) => &[
                (0, false, false),
                (0, false, true),
                (1, false, false),
                (1, false, true),
            ],
        };
        let rows = copies.iter().map(|c| c.0 + 1).max().unwrap_or(1);
        let mut vertices: Vec<(f64, f64)> = Vec::new();
        let mut vertex = |x: f64, y: f64| {
            let near = |a: f64, b: f64| (a - b).abs() <= 1.0e-9 * (length + height);
            vertices
                .iter()
                .position(|&(a, b)| near(a, x) && near(b, y))
                .unwrap_or_else(|| {
                    vertices.push((x, y));
                    vertices.len() - 1
                })
        };
        // Each vertex has its twin at the other side of the sheet, numbered in pairs.
        let face =
            |a: usize, b: usize| format!("({} {} {} {})", 2 * a, 2 * b, 2 * b + 1, 2 * a + 1);
        let (mut blocks, mut edges) = (String::new(), String::new());
        let (mut tubes, mut bottom, mut top) = (Vec::new(), Vec::new(), Vec::new());
        let mut flat = Vec::new();
        let (mut upstream, mut downstream) = (Vec::new(), Vec::new());
        for &(n, far_side, mirrored) in copies {
            let start = n as f64 * length;
            let place = |x: f64, y: f64| {
                let y = if far_side { height - y } else { y };
                (start + x, if mirrored { -y } else { y })
            };
            let upside_down = far_side != mirrored;
            let on_tube = |angle: f64| place(middle + r * angle.cos(), r * angle.sin());
            let inner = angles.map(|a| {
                let (x, y) = on_tube(a);
                vertex(x, y)
            });
            let outer = outer.map(|(x, y)| {
                let (x, y) = place(x, y);
                vertex(x, y)
            });
            let corners = inner
                .windows(2)
                .zip(outer.windows(2))
                .zip(angles.windows(2));
            for (k, ((tube, side_of), turn)) in corners.enumerate() {
                let (&[a, b], &[c, e], &[from, to]) = (tube, side_of, turn) else {
                    continue;
                };
                let cells = if k == 1 { over } else { side };
                // Counter-clockwise, whichever way up the tube is.
                let [p, q, s, t] = if upside_down {
                    [b, e, c, a]
                } else {
                    [a, c, e, b]
                };
                blocks.push_str(&format!(
                    "    hex ({} {} {} {} {} {} {} {}) ({layers} {cells} 1) simpleGrading ({grading} 1 1)\n",
                    2 * p, 2 * q, 2 * s, 2 * t, 2 * p + 1, 2 * q + 1, 2 * s + 1, 2 * t + 1
                ));
                let (x, y) = on_tube(0.5 * (from + to));
                for (side, z) in [(0, 0.0), (1, depth)] {
                    edges.push_str(&format!(
                        "    arc {} {} ({x} {y} {z})\n",
                        2 * a + side,
                        2 * b + side
                    ));
                }
                tubes.push(face(a, b));
                flat.push(format!("({} {} {} {})", 2 * p, 2 * t, 2 * s, 2 * q));
                flat.push(format!(
                    "({} {} {} {})",
                    2 * p + 1,
                    2 * q + 1,
                    2 * s + 1,
                    2 * t + 1
                ));
            }
            let [back, .., front] = inner;
            let [right, right_far, left_far, left] = outer;
            // The side with half the tube, and the one across the space. Two copies that mirror each
            // other meet at the near side, which is then no side of the period.
            let feet = [face(back, right), face(left, front)];
            let across = face(right_far, left_far);
            let (near, away) = if far_side {
                (vec![across], feet.to_vec())
            } else {
                (feet.to_vec(), vec![across])
            };
            if mirrored {
                bottom.extend(away);
            } else {
                top.extend(away);
                if self.in_time.is_none() {
                    bottom.extend(near);
                }
            }
            if n == 0 {
                upstream.push(face(left_far, left));
            }
            if n + 1 == rows {
                downstream.push(face(right, right_far));
            }
        }

        let mut dict = format!("{}vertices\n(\n", header("dictionary", "", "blockMeshDict"));
        for (x, y) in &vertices {
            dict.push_str(&format!("    ({x} {y} 0)\n    ({x} {y} {depth})\n"));
        }
        dict.push_str(&format!(
            ");\n\nblocks\n(\n{blocks});\n\nedges\n(\n{edges});\n\nboundary\n(\n"
        ));
        let mut patch = |name: &str, kind: &str, faces: &str| {
            dict.push_str(&format!(
                "    {name}\n    {{\n        type {kind};\n        faces ({faces});\n    }}\n"
            ));
        };
        patch(
            "upstream",
            "cyclic;\n        neighbourPatch downstream",
            &upstream.join(" "),
        );
        patch(
            "downstream",
            "cyclic;\n        neighbourPatch upstream",
            &downstream.join(" "),
        );
        patch("tubes", "wall", &tubes.join(" "));
        let sides = match self.in_time {
            Some(_) => [
                "cyclic;\n        neighbourPatch top",
                "cyclic;\n        neighbourPatch bottom",
            ],
            None => ["symmetryPlane"; 2],
        };
        patch("bottom", sides[0], &bottom.join(" "));
        patch("top", sides[1], &top.join(" "));
        patch("frontAndBack", "empty", &flat.join(" "));
        dict.push_str(");\n");

        // The tube is a polygon in the mesh, and the space it leaves goes by that.
        let slice = |turn: f64, n: usize| 0.5 * r * r * n as f64 * (turn / n as f64).sin();
        let solid = 2.0 * slice(corner, side) + slice(half_turn - 2.0 * corner, over);
        let whole = length * height;
        Ok(Mesh {
            dict,
            cells: (copies.len() * layers) as u64 * (2 * side + over) as u64,
            whole,
            fluid: whole - solid,
            around: half_turn * r / around as f64,
        })
    }
}

/// The blocks, and the area of a tube's rectangle with the tube and without it.
struct Mesh {
    dict: String,
    cells: u64,
    whole: f64,
    fluid: f64,
    /// The size of the cells around the tube, where they touch it.
    around: f64,
}
