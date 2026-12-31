//! Natural convection in a closed room: the fluid moves because one wall is hot and another cold.
//!
//! The room is a rectangle with its left wall hot and its right wall cold, the case of de Vahl
//! Davis (1983), or a closed drawing. In a drawing an edge whose name starts with `hot` is held at
//! the hot temperature and one that starts with `cold` at the cold one; `symmetry` is a symmetry
//! plane and any other name a wall that lets no heat through. Gravity points down the drawing.
//!
//! The density changes with the temperature only where gravity acts on it (Boussinesq), which
//! holds while `β ΔT` is small: about 30 K in air at room temperature (Gray and Giorgini, 1976).

use std::fmt::Write as _;

use crate::channel::at_face_centres;
use crate::drawn::{Drawn, Role};
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::{MAX_CELLS, count, size};

/// The room.
#[derive(Debug, Clone, PartialEq)]
pub enum EnclosureShape {
    /// A rectangle, in metres, on a mesh of rectangles that get thinner towards the walls.
    Rectangle {
        width: f64,
        height: f64,
        /// The one cell's depth. The flow is 2D: front and back are `empty`.
        depth: f64,
        cells_x: usize,
        cells_y: usize,
        /// How many times larger the cells in the middle are than those at the walls.
        grading: f64,
    },
    /// A closed drawing, in millimetres, on a mesh of triangles. Only its outline and what sets
    /// the mesh are used: nothing flows in or out.
    Drawn(Drawn),
}

/// A closed room of fluid with a hot and a cold wall.
#[derive(Debug, Clone, PartialEq)]
pub struct Enclosure {
    pub shape: EnclosureShape,
    /// The temperature of the hot wall, in K.
    pub hot: f64,
    /// The temperature of the cold wall, in K.
    pub cold: f64,
    /// Kinematic viscosity, in m²/s.
    pub viscosity: f64,
    /// The Prandtl number.
    pub prandtl: f64,
    /// The thermal expansion coefficient, in 1/K; `None` takes a perfect gas's, one over the mean
    /// temperature.
    pub expansion: Option<f64>,
    /// The acceleration of gravity, in m/s².
    pub gravity: f64,
}

impl Default for Enclosure {
    /// 40 mm of air at 300 K between walls 10 K apart: a Rayleigh number of 5.9e4.
    fn default() -> Self {
        Self {
            shape: EnclosureShape::Rectangle {
                width: 0.04,
                height: 0.04,
                depth: 0.01,
                cells_x: 48,
                cells_y: 48,
                grading: 4.0,
            },
            hot: 305.0,
            cold: 295.0,
            viscosity: 1.589e-5,
            prandtl: 0.707,
            expansion: None,
            gravity: 9.81,
        }
    }
}

/// What an edge of the room does with heat.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wall {
    Hot,
    Cold,
    Adiabatic,
    Symmetry,
}

fn wall(name: &str) -> Wall {
    if name.starts_with("hot") {
        Wall::Hot
    } else if name.starts_with("cold") {
        Wall::Cold
    } else if name == "symmetry" {
        Wall::Symmetry
    } else {
        Wall::Adiabatic
    }
}

impl Enclosure {
    /// The room inside a closed drawing.
    pub fn drawn(sketch: vortia_sketch::Sketch) -> Self {
        Self {
            shape: EnclosureShape::Drawn(Drawn {
                sketch,
                cell_size: 1.0,
                ..Drawn::default()
            }),
            ..Self::default()
        }
    }

    /// Sets one number by its name: `hot-temperature`, `cold-temperature`, `viscosity`,
    /// `prandtl`, `expansion`, `gravity`; `width`, `height`, `depth`, `cells-x`, `cells-y`,
    /// `grading` for a rectangle; `cell-size`, `thickness`, `layers`, `first-layer`,
    /// `layer-growth` for a drawing.
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        match name {
            "hot-temperature" => self.hot = value,
            "cold-temperature" => self.cold = value,
            "viscosity" => self.viscosity = value,
            "prandtl" => self.prandtl = value,
            "expansion" => self.expansion = Some(value),
            "gravity" => self.gravity = value,
            _ => match (&mut self.shape, name) {
                (EnclosureShape::Rectangle { width, .. }, "width") => *width = value,
                (EnclosureShape::Rectangle { height, .. }, "height") => *height = value,
                (EnclosureShape::Rectangle { depth, .. }, "depth") => *depth = value,
                (EnclosureShape::Rectangle { grading, .. }, "grading") => *grading = value,
                (EnclosureShape::Rectangle { cells_x, .. }, "cells-x") => {
                    *cells_x = crate::whole(name, value)?;
                }
                (EnclosureShape::Rectangle { cells_y, .. }, "cells-y") => {
                    *cells_y = crate::whole(name, value)?;
                }
                (
                    EnclosureShape::Drawn(d),
                    "cell-size" | "thickness" | "layers" | "first-layer" | "layer-growth",
                ) => d.set(name, value)?,
                _ => return Err(crate::unknown(name, "a heated enclosure")),
            },
        }
        Ok(())
    }

    /// The thermal expansion coefficient the case runs with, in 1/K.
    pub fn expansion(&self) -> f64 {
        self.expansion.unwrap_or(2.0 / (self.hot + self.cold))
    }

    /// The part the density changes by between the walls, `β ΔT`. The equations leave it out
    /// everywhere but in the weight, so it has to be small.
    pub fn density_change(&self) -> f64 {
        self.expansion() * (self.hot - self.cold)
    }

    /// The Rayleigh number on the height of the room, `g β ΔT H³ Pr / ν²`. In a square one the flow
    /// stops being steady at about 1.8e8 (Le Quéré and Behnia, 1998).
    pub fn rayleigh(&self) -> Result<f64> {
        let height = match &self.shape {
            EnclosureShape::Rectangle { height, .. } => *height,
            EnclosureShape::Drawn(d) => {
                let (loops, _) = d.outline()?;
                let ys = || loops.iter().flatten().flat_map(|e| &e.points).map(|p| p.1);
                let (low, high) = (
                    ys().fold(f64::INFINITY, f64::min),
                    ys().fold(f64::NEG_INFINITY, f64::max),
                );
                (high - low) * 1e-3
            }
        };
        Ok(
            self.gravity * self.density_change() * height.powi(3) * self.prandtl
                / self.viscosity.powi(2),
        )
    }

    /// Whether the Rayleigh number is above what the steady solver has been seen to settle at on
    /// coarse meshes too: 1e8 for a rectangle, 5e6 for a drawing, whose cells are triangles.
    pub fn may_not_settle(&self) -> bool {
        let most = match self.shape {
            EnclosureShape::Rectangle { .. } => 1.0e8,
            EnclosureShape::Drawn(_) => 5.0e6,
        };
        self.rayleigh().is_ok_and(|ra| ra > most)
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let hot = size("the hot temperature", self.hot, 1.0e4)?;
        let cold = size("the cold temperature", self.cold, 1.0e4)?;
        if hot <= cold {
            return Err(CaseError::Invalid(format!(
                "the hot wall ({hot} K) must be hotter than the cold one ({cold} K)"
            )));
        }
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let pr = size("the Prandtl number", self.prandtl, 1.0e6)?;
        let beta = size("the thermal expansion", self.expansion(), 1.0)?;
        let g = size("gravity", self.gravity, 1.0e4)?;
        let mean = 0.5 * (hot + cold);

        let (names, block_mesh_dict, raw_mesh) = match &self.shape {
            EnclosureShape::Rectangle { .. } => {
                let names = ["hot", "cold", "floor", "ceiling"].map(str::to_owned);
                (names.to_vec(), self.rectangle()?, None)
            }
            EnclosureShape::Drawn(d) => {
                let (loops, names) = d.outline()?;
                if let Some(open) = names
                    .iter()
                    .find(|n| matches!(n.as_str(), "inlet" | "outlet" | "exit" | "axis"))
                {
                    return Err(CaseError::Invalid(format!(
                        "this drawing has an edge named '{open}', and natural convection is \
                         solved here in a closed room: rename the edge if it is a wall"
                    )));
                }
                let has = |w: Wall| names.iter().any(|n| wall(n) == w);
                if !has(Wall::Hot) || !has(Wall::Cold) {
                    return Err(CaseError::Invalid(
                        "natural convection needs an edge whose name starts with 'hot' and one \
                         that starts with 'cold'"
                            .to_owned(),
                    ));
                }
                let raw = d.triangles(&loops, |name| match wall(name) {
                    Wall::Symmetry => Role::Symmetry,
                    _ => Role::Wall,
                })?;
                (names, String::new(), Some(raw))
            }
        };

        // The larger the Rayleigh number, the smaller the steps from one iteration to the next: the
        // values that settle on meshes from coarse to fine, for fluids from air to oil.
        let relaxation = match (self.rayleigh()?, raw_mesh.is_some()) {
            (ra, false) if ra > 3.0e6 => (0.9, 0.9),
            (ra, true) if ra > 1.5e6 => (0.7, 0.9),
            _ => (0.9, 0.98),
        };
        let mut files = settings(relaxation);
        if raw_mesh.is_some() {
            at_face_centres(&mut files);
        }
        files.push(File {
            path: "constant/transportProperties",
            text: format!(
                "{}transportModel Newtonian;\n\nnu              {nu};\nbeta            {beta};\nTRef            {mean};\nPr              {pr};\nPrt             0.85;\n",
                header("dictionary", "constant", "transportProperties")
            ),
        });
        files.push(File {
            path: "constant/g",
            text: format!(
                "{}dimensions      [0 1 -2 0 0 0 0];\nvalue           (0 -{g} 0);\n",
                header("uniformDimensionedVectorField", "constant", "g")
            ),
        });
        let field = |class: &str,
                     name: &str,
                     dims: &str,
                     start: &str,
                     at: &dyn Fn(Wall) -> String| {
            let mut patches = String::new();
            for n in &names {
                let condition = match wall(n) {
                    Wall::Symmetry => "type            symmetryPlane;".to_owned(),
                    w => at(w),
                };
                let _ = write!(patches, "    {n}\n    {{\n        {condition}\n    }}\n");
            }
            format!(
                "{}dimensions      {dims};\n\ninternalField   uniform {start};\n\nboundaryField\n{{\n{patches}    frontAndBack\n    {{\n        type            empty;\n    }}\n}}\n",
                header(class, "", name)
            )
        };
        let pressure = "[0 2 -2 0 0 0 0]";
        files.push(File {
            path: "0/U",
            text: field(
                "volVectorField",
                "U",
                "[0 1 -1 0 0 0 0]",
                "(0 0 0)",
                &|_| "type            noSlip;".to_owned(),
            ),
        });
        files.push(File {
            path: "0/p_rgh",
            text: field("volScalarField", "p_rgh", pressure, "0", &|_| {
                "type            fixedFluxPressure;\n        value           uniform 0;".to_owned()
            }),
        });
        files.push(File {
            path: "0/p",
            text: field("volScalarField", "p", pressure, "0", &|_| {
                "type            calculated;\n        value           uniform 0;".to_owned()
            }),
        });
        files.push(File {
            path: "0/T",
            text: field(
                "volScalarField",
                "T",
                "[0 0 0 1 0 0 0]",
                &mean.to_string(),
                &|w| match w {
                    Wall::Hot => {
                        format!(
                            "type            fixedValue;\n        value           uniform {hot};"
                        )
                    }
                    Wall::Cold => {
                        format!(
                            "type            fixedValue;\n        value           uniform {cold};"
                        )
                    }
                    _ => "type            zeroGradient;".to_owned(),
                },
            ),
        });
        if raw_mesh.is_none() {
            files.push(File {
                path: "system/blockMeshDict",
                text: block_mesh_dict.clone(),
            });
        }
        Ok(FileSet {
            files,
            block_mesh_dict,
            raw_mesh,
            solid_mesh: None,
            application: "buoyantBoussinesqSimpleFoam",
        })
    }

    /// Four blocks that meet in the middle, their cells growing away from the walls.
    fn rectangle(&self) -> Result<String> {
        let EnclosureShape::Rectangle {
            width,
            height,
            depth,
            cells_x,
            cells_y,
            grading,
        } = self.shape
        else {
            return Ok(String::new());
        };
        let w = size("the width", width, 1.0e6)?;
        let h = size("the height", height, 1.0e6)?;
        let d = size("the depth", depth, 1.0e6)?;
        let grow = size("the grading", grading, 1.0e3)?;
        let even = |name: &str, n: usize| -> Result<usize> {
            let n = count(name, n, 2, 10_000)?;
            if n % 2 == 0 {
                Ok(n / 2)
            } else {
                Err(CaseError::Invalid(format!(
                    "{name} must be an even number, not {n}: half go to each side"
                )))
            }
        };
        let nx = even("the cells across the width", cells_x)?;
        let ny = even("the cells over the height", cells_y)?;
        if 4 * (nx as u64) * (ny as u64) > MAX_CELLS {
            return Err(CaseError::Invalid(format!(
                "{cells_x} × {cells_y} cells is more than the {MAX_CELLS} a new case may have"
            )));
        }
        // The points of the 3 × 3 grid, in rows from the floor, on the back plane and the front.
        let mut points = String::new();
        for z in [0.0, d] {
            for y in [0.0, 0.5 * h, h] {
                for x in [0.0, 0.5 * w, w] {
                    let _ = writeln!(points, "    ({x} {y} {z})");
                }
            }
        }
        let back = 1.0 / grow;
        let mut blocks = String::new();
        for (a, gx, gy) in [
            (0, grow, grow),
            (1, back, grow),
            (3, grow, back),
            (4, back, back),
        ] {
            let [b, c, e] = [a + 1, a + 4, a + 3];
            let _ = writeln!(
                blocks,
                "    hex ({a} {b} {c} {e} {} {} {} {}) ({nx} {ny} 1) simpleGrading ({gx} {gy} 1)",
                a + 9,
                b + 9,
                c + 9,
                e + 9
            );
        }
        let side = |a: usize, b: usize, c: usize| {
            format!(
                "(({a} {} {} {b}) ({b} {} {} {c}))",
                a + 9,
                b + 9,
                b + 9,
                c + 9
            )
        };
        let quads = |o: usize| {
            [0, 1, 3, 4]
                .map(|a| {
                    let a = a + o;
                    format!("({a} {} {} {})", a + 3, a + 4, a + 1)
                })
                .join(" ")
        };
        let mut patches = String::new();
        for (name, faces) in [
            ("hot", side(0, 3, 6)),
            ("cold", side(2, 5, 8)),
            ("floor", side(0, 1, 2)),
            ("ceiling", side(6, 7, 8)),
        ] {
            let _ = write!(
                patches,
                "    {name}\n    {{\n        type wall;\n        faces {faces};\n    }}\n"
            );
        }
        Ok(format!(
            "{}vertices\n(\n{points});\n\nblocks\n(\n{blocks});\n\nedges\n(\n);\n\nboundary\n(\n{patches}    frontAndBack\n    {{\n        type empty;\n        faces ({} {});\n    }}\n);\n",
            header("dictionary", "", "blockMeshDict"),
            quads(0),
            quads(9)
        ))
    }
}

/// The control dictionary, the schemes and the solvers, with the relaxation factors of the
/// velocity and the temperature.
fn settings((u, t): (f64, f64)) -> Vec<File> {
    vec![
        File {
            path: "system/controlDict",
            text: format!(
                "{}application     buoyantBoussinesqSimpleFoam;\nstartFrom       startTime;\nstartTime       0;\nstopAt          endTime;\nendTime         5000;\ndeltaT          1;\nwriteControl    timeStep;\nwriteInterval   100;\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  10;\ntimeFormat      general;\ntimePrecision   6;\nrunTimeModifiable true;\n",
                header("dictionary", "system", "controlDict")
            ),
        },
        File {
            path: "system/fvSchemes",
            text: format!(
                "{}ddtSchemes\n{{\n    default         steadyState;\n}}\n\ngradSchemes\n{{\n    default         Gauss linear;\n}}\n\ndivSchemes\n{{\n    default         none;\n    div(phi,U)      bounded Gauss linearUpwind grad(U);\n    div(phi,T)      bounded Gauss linearUpwind grad(T);\n    div((nuEff*dev2(T(grad(U))))) Gauss linear;\n}}\n\nlaplacianSchemes\n{{\n    default         Gauss linear corrected;\n}}\n\ninterpolationSchemes\n{{\n    default         linear;\n}}\n\nsnGradSchemes\n{{\n    default         corrected;\n}}\n",
                header("dictionary", "system", "fvSchemes")
            ),
        },
        File {
            path: "system/fvSolution",
            text: format!(
                "{}solvers\n{{\n    p_rgh\n    {{\n        solver          GAMG;\n        smoother        GaussSeidel;\n        tolerance       1e-09;\n        relTol          0.01;\n    }}\n\n    \"(U|T)\"\n    {{\n        solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-10;\n        relTol          0.05;\n    }}\n}}\n\nSIMPLE\n{{\n    consistent      yes;\n    nNonOrthogonalCorrectors 0;\n    pRefCell        0;\n    pRefValue       0;\n    residualControl\n    {{\n        p_rgh           1e-06;\n        U               1e-06;\n        T               1e-07;\n    }}\n}}\n\nrelaxationFactors\n{{\n    fields\n    {{\n        p_rgh           1;\n    }}\n    equations\n    {{\n        U               {u};\n        T               {t};\n    }}\n}}\n",
                header("dictionary", "system", "fvSolution")
            ),
        },
    ]
}
