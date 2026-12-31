// SPDX-License-Identifier: MIT OR Apache-2.0
//! A straight duct whose wall heats or cools what flows through it: a round pipe, or the space
//! between two wide plates. Incompressible and steady; laminar below a Reynolds number of 2300 and
//! k-ω SST above it. The heat does not act on the flow.
//!
//! The pipe is a wedge of it and the channel its lower half. The first cell at the wall follows
//! from the `y⁺` asked for and the friction of a smooth pipe (Petukhov): with `y⁺ = 1` the mesh
//! reaches the layer next to the wall, and with 30 or more wall functions stand for it.

use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::{MAX_CELLS, count, size};

/// The Reynolds number, on the hydraulic diameter, up to which a duct is taken as laminar.
pub(crate) const LAMINAR: f64 = 2300.0;
/// Up to this `y⁺` the mesh resolves the wall; above it wall functions stand for the layer.
pub(crate) const RESOLVED: f64 = 5.0;
/// The opening of the pipe's wedge, in degrees.
const WEDGE: f64 = 5.0;

/// The section of the duct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuctSection {
    /// Round.
    Pipe,
    /// Between two parallel plates much wider than their distance.
    Channel,
}

/// What the wall does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DuctWall {
    /// It is held at a temperature, in K.
    Temperature(f64),
    /// It gives this heat flux to the fluid, in W/m² (negative cools).
    HeatFlux(f64),
}

/// A heated or cooled duct.
#[derive(Debug, Clone, PartialEq)]
pub struct Duct {
    pub section: DuctSection,
    /// The pipe's diameter or the distance between the plates, in metres.
    pub width: f64,
    /// Length, in metres. The heat transfer needs some tens of diameters to settle.
    pub length: f64,
    /// Mean speed, in m/s.
    pub speed: f64,
    /// Kinematic viscosity, in m²/s.
    pub viscosity: f64,
    pub prandtl: f64,
    /// The fluid's density times its specific heat, in J/(m³ K).
    pub rho_cp: f64,
    /// The temperature the fluid comes in with, in K.
    pub inlet_temperature: f64,
    pub wall: DuctWall,
    /// The `y⁺` of the first cell of a turbulent duct.
    pub y_plus: f64,
    /// Cells along the duct.
    pub cells_x: usize,
}

impl Duct {
    /// Water at 300 K and 1 m/s in a 20 mm pipe with its wall at 320 K, or in a 10 mm channel:
    /// the same hydraulic diameter, a Reynolds number of 23 300.
    pub fn new(section: DuctSection) -> Self {
        Self {
            section,
            width: match section {
                DuctSection::Pipe => 0.02,
                DuctSection::Channel => 0.01,
            },
            length: 1.0,
            speed: 1.0,
            viscosity: 8.58e-7,
            prandtl: 5.83,
            rho_cp: 4.166e6,
            inlet_temperature: 300.0,
            wall: DuctWall::Temperature(320.0),
            y_plus: 1.0,
            cells_x: 100,
        }
    }

    /// Sets one number by its name: `diameter` (pipe) or `height` (channel), `length`, `speed`,
    /// `viscosity`, `prandtl`, `rho-cp`, `inlet-temperature`, `wall-temperature` or `heat-flux`,
    /// `y-plus`, `cells-x`.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        match (name, self.section) {
            ("diameter", DuctSection::Pipe) | ("height", DuctSection::Channel) => {
                self.width = value;
            }
            ("length", _) => self.length = value,
            ("speed", _) => self.speed = value,
            ("viscosity", _) => self.viscosity = value,
            ("prandtl", _) => self.prandtl = value,
            ("rho-cp", _) => self.rho_cp = value,
            ("inlet-temperature", _) => self.inlet_temperature = value,
            ("wall-temperature", _) => self.wall = DuctWall::Temperature(value),
            ("heat-flux", _) => self.wall = DuctWall::HeatFlux(value),
            ("y-plus", _) => self.y_plus = value,
            ("cells-x", _) => self.cells_x = crate::whole(name, value)?,
            _ => return Err(crate::unknown(name, "a heated duct")),
        }
        Ok(())
    }

    /// Four times the section over its perimeter, in metres.
    pub fn hydraulic_diameter(&self) -> f64 {
        match self.section {
            DuctSection::Pipe => self.width,
            DuctSection::Channel => 2.0 * self.width,
        }
    }

    /// The Reynolds number on the hydraulic diameter.
    pub fn reynolds(&self) -> f64 {
        self.speed * self.hydraulic_diameter() / self.viscosity
    }

    pub fn is_laminar(&self) -> bool {
        self.reynolds() < LAMINAR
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

    /// The sizes of the first cell and of all of them from the wall to the middle: their number
    /// and how many times larger the last is than the first.
    fn layers(&self) -> Result<(usize, f64)> {
        const FINEST: f64 = 40.0;
        let half = 0.5 * self.width;
        let first = if self.is_laminar() {
            half / FINEST
        } else {
            let friction = (0.790 * self.reynolds().ln() - 1.64).powi(-2);
            let u_tau = self.speed * (friction / 8.0).sqrt();
            // The centre of the first cell is at y+, so its far side is at twice that.
            2.0 * size("y-plus", self.y_plus, 1.0e4)? * self.viscosity / u_tau
        };
        if first > half / 6.0 {
            return Err(CaseError::Invalid(format!(
                "with y-plus={} there is room for fewer than 6 cells between the wall and the middle: \
                 use y-plus=1, which needs no wall functions",
                self.y_plus
            )));
        }
        // Uniform cells unless that is too many; then they grow by 15 % at most and stay under a
        // sixteenth of the half width.
        let growth = |n: usize| -> f64 {
            let total = |r: f64| (0..n).fold((0.0, 1.0), |(s, x), _| (s + x, x * r)).0;
            let (mut low, mut high) = (1.0, 2.0);
            for _ in 0..60 {
                let middle = 0.5 * (low + high);
                if first * total(middle) > half {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            0.5 * (low + high)
        };
        for n in 6..2000 {
            if first * n as f64 >= half {
                return Ok((n, 1.0));
            }
            let r = growth(n);
            let ratio = r.powi(i32::try_from(n).unwrap_or(i32::MAX) - 1);
            if r <= 1.15 && first * ratio <= half / 16.0 {
                return Ok((n, ratio));
            }
        }
        Err(CaseError::Invalid(
            "the cells at the wall are too thin for this duct: raise y-plus".into(),
        ))
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let width = size("the width of the duct", self.width, 1.0e6)?;
        let length = size("the length", self.length, 1.0e6)?;
        let speed = size("the speed", self.speed, 1.0e5)?;
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let prandtl = size("the Prandtl number", self.prandtl, 1.0e5)?;
        let rho_cp = size("rho-cp", self.rho_cp, 1.0e9)?;
        let inlet = size("the inlet temperature", self.inlet_temperature, 1.0e5)?;
        let nx = count("the cells along the duct", self.cells_x, 1, 10_000)?;
        let laminar = self.is_laminar();
        let (ny, grading) = self.layers()?;
        if (nx as u64) * (ny as u64) > MAX_CELLS {
            return Err(CaseError::Invalid(format!(
                "{nx} × {ny} cells is more than the {MAX_CELLS} a new case may have"
            )));
        }
        let start_wall = match self.wall {
            DuctWall::Temperature(t) => format!(
                "type            fixedValue;\nvalue           uniform {};",
                size("the wall temperature", t, 1.0e5)?
            ),
            DuctWall::HeatFlux(q) if q.is_finite() => format!(
                "type            turbulentHeatFluxTemperature;\nheatSource      flux;\nq               uniform {q};\nalphaEff        alphaEff;\nvalue           uniform {inlet};"
            ),
            DuctWall::HeatFlux(_) => {
                return Err(CaseError::Invalid("the heat flux must be a number".into()));
            }
        };

        let block_mesh_dict = self.block_mesh(length, 0.5 * width, (nx, ny, grading));
        let field = |class: &str,
                     path: &'static str,
                     dims: &str,
                     internal: &str,
                     [i, o, w]: [&str; 3]| {
            let mut text = format!(
                "{}dimensions      {dims};\n\ninternalField   uniform {internal};\n\nboundaryField\n{{\n",
                header(class, "", path.trim_start_matches("0/"))
            );
            let sides: &[(&str, &str)] = match self.section {
                DuctSection::Pipe => &[("back", "wedge"), ("front", "wedge"), ("axis", "empty")],
                DuctSection::Channel => &[("centre", "symmetryPlane"), ("frontAndBack", "empty")],
            };
            for (patch, body) in [("inlet", i), ("outlet", o), ("wall", w)] {
                text.push_str(&format!("    {patch}\n    {{\n"));
                for line in body.lines() {
                    text.push_str(&format!("        {line}\n"));
                }
                text.push_str("    }\n");
            }
            for (patch, kind) in sides {
                text.push_str(&format!(
                    "    {patch}\n    {{\n        type            {kind};\n    }}\n"
                ));
            }
            text.push_str("}\n");
            File { path, text }
        };
        let fixed = |v: &str| format!("type            fixedValue;\nvalue           uniform {v};");
        let leaving = |v: &str| {
            format!(
                "type            inletOutlet;\ninletValue      uniform {v};\nvalue           uniform {v};"
            )
        };
        let zero = "type            zeroGradient;";
        let u = format!("({speed} 0 0)");
        let t = inlet.to_string();
        let mut files = vec![
            File {
                path: "system/blockMeshDict",
                text: block_mesh_dict.clone(),
            },
            field(
                "volVectorField",
                "0/U",
                "[0 1 -1 0 0 0 0]",
                &u,
                [&fixed(&u), zero, "type            noSlip;"],
            ),
            field(
                "volScalarField",
                "0/p",
                "[0 2 -2 0 0 0 0]",
                "0",
                [zero, &fixed("0"), zero],
            ),
            field(
                "volScalarField",
                "0/T",
                "[0 0 0 1 0 0 0]",
                &t,
                [&fixed(&t), &leaving(&t), &start_wall],
            ),
        ];
        if !laminar {
            // The eddies of a developed pipe flow: 5 % and 7 % of the diameter.
            let k = 1.5 * (0.05 * speed).powi(2);
            let omega = k.sqrt() / (0.09_f64.powf(0.25) * 0.07 * self.hydraulic_diameter());
            let (k_text, omega_text) = (k.to_string(), omega.to_string());
            let k_wall = if self.eddies() == Eddies::Resolved {
                // A mesh that reaches the wall sees the eddies die there.
                fixed("1e-12")
            } else {
                format!("type            kqRWallFunction;\nvalue           uniform {k};")
            };
            let calculated = "type            calculated;\nvalue           uniform 0;";
            files.extend([
                field(
                    "volScalarField",
                    "0/k",
                    "[0 2 -2 0 0 0 0]",
                    &k_text,
                    [&fixed(&k_text), &leaving(&k_text), &k_wall],
                ),
                field(
                    "volScalarField",
                    "0/omega",
                    "[0 0 -1 0 0 0 0]",
                    &omega_text,
                    [
                        &fixed(&omega_text),
                        &leaving(&omega_text),
                        &format!(
                            "type            omegaWallFunction;\nvalue           uniform {omega};"
                        ),
                    ],
                ),
                field(
                    "volScalarField",
                    "0/nut",
                    "[0 2 -1 0 0 0 0]",
                    &(k / omega).to_string(),
                    [
                        calculated,
                        calculated,
                        "type            nutkWallFunction;\nvalue           uniform 0;",
                    ],
                ),
            ]);
        }
        let relax = Relaxation {
            pressure: 1.0,
            velocity: 0.9,
            // With 0.8 the cells next to wall functions swing between two states at the inlet and
            // never settle.
            eddies: if self.eddies() == Eddies::WallFunctions {
                0.6
            } else {
                0.8
            },
            steep_mesh: false,
        };
        files.extend(settings(
            (self.eddies(), EddyModel::default()),
            (nu, prandtl, rho_cp),
            &relax,
            "",
        ));
        Ok(FileSet {
            files,
            block_mesh_dict,
            raw_mesh: None,
            solid_mesh: None,
            application: "simpleFoam",
        })
    }

    /// One block from the wall to the middle: `half` across, along x.
    fn block_mesh(&self, length: f64, half: f64, (nx, ny, grading): (usize, usize, f64)) -> String {
        // Finer where the fluid comes in, where the layers are thin.
        const ALONG: f64 = 4.0;
        let across = 1.0 / grading;
        match self.section {
            DuctSection::Pipe => {
                let angle = (0.5 * WEDGE).to_radians();
                let (y, z) = (half * angle.cos(), half * angle.sin());
                format!(
                    "{}vertices\n(\n    (0 0 0)\n    ({length} 0 0)\n    ({length} {y} -{z})\n    (0 {y} -{z})\n    ({length} {y} {z})\n    (0 {y} {z})\n);\n\n\
                     blocks\n(\n    hex (0 1 2 3 0 1 4 5) ({nx} {ny} 1) simpleGrading ({ALONG} {across} 1)\n);\n\n\
                     edges\n(\n);\n\n\
                     boundary\n(\n\
                     \x20   inlet\n    {{\n        type patch;\n        faces ((0 0 5 3));\n    }}\n\
                     \x20   outlet\n    {{\n        type patch;\n        faces ((1 2 4 1));\n    }}\n\
                     \x20   wall\n    {{\n        type wall;\n        faces ((3 5 4 2));\n    }}\n\
                     \x20   back\n    {{\n        type wedge;\n        faces ((0 3 2 1));\n    }}\n\
                     \x20   front\n    {{\n        type wedge;\n        faces ((0 1 4 5));\n    }}\n\
                     \x20   axis\n    {{\n        type empty;\n        faces ((0 1 1 0));\n    }}\n);\n",
                    header("dictionary", "", "blockMeshDict"),
                )
            }
            DuctSection::Channel => {
                let depth = half;
                format!(
                    "{}vertices\n(\n    (0 0 0)\n    ({length} 0 0)\n    ({length} {half} 0)\n    (0 {half} 0)\n    (0 0 {depth})\n    ({length} 0 {depth})\n    ({length} {half} {depth})\n    (0 {half} {depth})\n);\n\n\
                     blocks\n(\n    hex (0 1 2 3 4 5 6 7) ({nx} {ny} 1) simpleGrading ({ALONG} {grading} 1)\n);\n\n\
                     edges\n(\n);\n\n\
                     boundary\n(\n\
                     \x20   inlet\n    {{\n        type patch;\n        faces ((0 4 7 3));\n    }}\n\
                     \x20   outlet\n    {{\n        type patch;\n        faces ((1 2 6 5));\n    }}\n\
                     \x20   wall\n    {{\n        type wall;\n        faces ((0 1 5 4));\n    }}\n\
                     \x20   centre\n    {{\n        type symmetryPlane;\n        faces ((3 7 6 2));\n    }}\n\
                     \x20   frontAndBack\n    {{\n        type empty;\n        faces ((0 3 2 1) (4 5 6 7));\n    }}\n);\n",
                    header("dictionary", "", "blockMeshDict"),
                )
            }
        }
    }
}

/// How the turbulence of the duct is worked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Eddies {
    None,
    Resolved,
    WallFunctions,
}

/// The two-equation model that works them out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EddyModel {
    /// k-ω SST, with a mesh that reaches the wall or with wall functions.
    #[default]
    KOmegaSst,
    /// The realizable k-ε model, only with wall functions.
    RealizableKEpsilon,
}

impl EddyModel {
    /// The name case files give it, and the field it solves for beside `k`.
    pub(crate) fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::KOmegaSst => ("kOmegaSST", "omega"),
            Self::RealizableKEpsilon => ("realizableKE", "epsilon"),
        }
    }
}

/// How much of each iteration's change the unknowns take.
pub(crate) struct Relaxation {
    pub pressure: f64,
    pub velocity: f64,
    /// `k` and `ω` or `ε`.
    pub eddies: f64,
    /// For a mesh with steep and skew faces, where the bolder way goes wrong: SIMPLE and not
    /// SIMPLEC, gradients that stay within the neighbours' values, and the correction of a steep
    /// face kept under the gradient it corrects: whole, it grows by itself where a face is some 80°
    /// off. The pressure is solved once an iteration, so its relaxation damps that correction too:
    /// solved twice, it settles swinging between the two solutions.
    pub steep_mesh: bool,
}

/// The velocity's relaxation above which its equation needs more than sweeps.
pub(crate) const BARELY_RELAXED: f64 = 0.95;

/// One of the files of a flow with heat, without it, and with the density in its place.
pub(crate) fn without_heat(file: File, density: f64) -> File {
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

/// The control dictionary, the schemes, the solvers and the fluid. `simple` goes into the `SIMPLE`
/// entry as it is.
pub(crate) fn settings(
    (kind, model): (Eddies, EddyModel),
    (nu, prandtl, rho_cp): (f64, f64, f64),
    relax: &Relaxation,
    simple: &str,
) -> [File; 5] {
    let laminar = kind == Eddies::None;
    let (model, second) = model.words();
    let eddies = |text: &str| {
        if laminar {
            String::new()
        } else {
            text.replace("omega", second)
        }
    };
    let velocity = relax.velocity;
    let (consistent, correctors, limited, gradients, corrected) = if relax.steep_mesh {
        (
            "no",
            0,
            "    limited         cellLimited Gauss linear 1;\n",
            ["limited", "limited"],
            "limited corrected 0.5",
        )
    } else {
        ("yes", 0, "", ["grad(U)", "grad(T)"], "corrected")
    };
    let [of_velocity, of_heat] = gradients;
    // Barely relaxed, the equations have little diagonal to spare and sweeps stop short.
    let solver = if velocity > BARELY_RELAXED {
        "solver          PBiCGStab;\n        preconditioner  DILU;\n        tolerance       1e-10;\n        relTol          0.01;"
    } else {
        "solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-10;\n        relTol          0.05;"
    };
    let relaxation = if laminar {
        String::new()
    } else {
        format!(
            "        k               {0};\n        {second:<16}{0};\n",
            relax.eddies
        )
    };
    [
        File {
            path: "system/controlDict",
            text: format!(
                "{}application     simpleFoam;\nstartFrom       startTime;\nstartTime       0;\nstopAt          endTime;\nendTime         5000;\ndeltaT          1;\nwriteControl    timeStep;\nwriteInterval   1000;\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  10;\ntimeFormat      general;\ntimePrecision   6;\nrunTimeModifiable true;\n",
                header("dictionary", "system", "controlDict")
            ),
        },
        File {
            path: "system/fvSchemes",
            text: format!(
                "{}ddtSchemes\n{{\n    default         steadyState;\n}}\n\ngradSchemes\n{{\n    default         Gauss linear;\n{limited}}}\n\ndivSchemes\n{{\n    default         none;\n    div(phi,U)      bounded Gauss linearUpwind {of_velocity};\n    div(phi,T)      bounded Gauss linearUpwind {of_heat};\n{}    div((nuEff*dev2(T(grad(U))))) Gauss linear;\n}}\n\nlaplacianSchemes\n{{\n    default         Gauss linear {corrected};\n}}\n\ninterpolationSchemes\n{{\n    default         linear;\n}}\n\nsnGradSchemes\n{{\n    default         {corrected};\n}}\n{}",
                header("dictionary", "system", "fvSchemes"),
                eddies(
                    "    div(phi,k)      bounded Gauss upwind;\n    div(phi,omega)  bounded Gauss upwind;\n"
                ),
                eddies("\nwallDist\n{\n    method          meshWave;\n}\n"),
            ),
        },
        File {
            path: "system/fvSolution",
            text: format!(
                "{}solvers\n{{\n    p\n    {{\n        solver          GAMG;\n        smoother        GaussSeidel;\n        tolerance       1e-08;\n        relTol          0.01;\n    }}\n\n    \"(U|k|{second}|T)\"\n    {{\n        {solver}\n    }}\n}}\n\nSIMPLE\n{{\n    consistent      {consistent};\n    nNonOrthogonalCorrectors {correctors};\n{simple}    residualControl\n    {{\n        p               1e-05;\n        U               1e-06;\n        T               1e-06;\n{}    }}\n}}\n\nrelaxationFactors\n{{\n    fields\n    {{\n        p               {};\n    }}\n    equations\n    {{\n        U               {velocity};\n        T               0.95;\n{}    }}\n}}\n",
                header("dictionary", "system", "fvSolution"),
                eddies("        k               1e-06;\n        omega           1e-06;\n"),
                relax.pressure,
                relaxation,
            ),
        },
        File {
            path: "constant/transportProperties",
            text: format!(
                "{}transportModel Newtonian;\n\nnu              {nu};\nPr              {prandtl};\nPrt             0.85;\nrhoCp           {rho_cp};\n",
                header("dictionary", "constant", "transportProperties")
            ),
        },
        File {
            path: "constant/turbulenceProperties",
            text: format!(
                "{}simulationType {}\n",
                header("dictionary", "constant", "turbulenceProperties"),
                if laminar {
                    "laminar;".to_string()
                } else {
                    format!(
                        "RAS;\n\nRAS\n{{\n    RASModel        {model};\n    turbulence      on;\n    printCoeffs     on;\n}}"
                    )
                }
            ),
        },
    ]
}
