//! A region drawn in the sketch: closed lines and arcs whose edges have names, meshed with
//! triangles and run as incompressible flow: laminar, k-ω SST RANS with wall functions, or
//! potential flow (inviscid, irrotational; see [`DrawnModel`]).
//!
//! What an edge does follows its name: `inlet` is where the fluid comes in at the case's speed,
//! straight through the edge; `outlet` is held at zero pressure; `symmetry` is a symmetry plane;
//! any other name is a wall. Every name is its own patch, so results can be read per edge.

use std::fmt::Write as _;

use vortia_core::Vec3;
use vortia_mesh::tri2d::{self, Extrusion, Options, Region, Segment};
use vortia_sketch::{Edge, Loops, Sketch};

use crate::body::{BodyModel, turbulent_settings};
use crate::channel::laminar_settings;
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::{MAX_CELLS, size};

/// The physical model a drawn region is solved with. It is part of what a result means, so it is
/// written into the case (`system/controlDict`'s application and `constant/turbulenceProperties`)
/// and every report labels it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawnModel {
    /// Steady viscous flow with no turbulence model (`simpleFoam`, laminar): only meaningful at
    /// low Reynolds number.
    #[default]
    Laminar,
    /// Steady viscous RANS, k-ω SST with wall functions (`simpleFoam`).
    KOmegaSst,
    /// Incompressible, inviscid, irrotational flow (`potentialFoam`): no boundary layer, no
    /// separation, no drag, slip walls, pressure from Bernoulli.
    Potential,
}

impl DrawnModel {
    /// The word the command line and the manifests use.
    pub fn word(self) -> &'static str {
        match self {
            Self::Laminar => "laminar",
            Self::KOmegaSst => "sst",
            Self::Potential => "potential",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "laminar" => Some(Self::Laminar),
            "sst" | "komegasst" | "rans" => Some(Self::KOmegaSst),
            "potential" | "inviscid" => Some(Self::Potential),
            _ => None,
        }
    }

    /// What the model is, in words, for labels.
    pub fn label(self) -> &'static str {
        match self {
            Self::Laminar => "incompressible laminar (viscous, no turbulence model)",
            Self::KOmegaSst => "incompressible viscous RANS, k-omega SST with wall functions",
            Self::Potential => "incompressible potential flow (inviscid, irrotational)",
        }
    }
}

/// A drawn region and the conditions it runs at. Lengths are in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    pub sketch: Sketch,
    /// The size of the triangles along the edges.
    pub cell_size: f64,
    /// The size of the triangles along the inlet, outlet and symmetry edges, when they are to be
    /// coarser than along the walls: the cells grow from the walls out to them.
    pub far_cell_size: Option<f64>,
    /// The one cell's depth. It only sets the cell volume: the flow is 2D.
    pub thickness: f64,
    /// Inlet speed, in m/s.
    pub speed: f64,
    /// Kinematic viscosity, in m²/s.
    pub viscosity: f64,
    pub model: DrawnModel,
    /// Free-stream turbulence intensity (a fraction of the speed), for k-ω SST.
    pub intensity: f64,
}

impl Default for Drawn {
    fn default() -> Self {
        Self {
            sketch: Sketch::default(),
            cell_size: 5.0,
            far_cell_size: None,
            thickness: 10.0,
            speed: 1.0,
            viscosity: 1.0e-3,
            model: DrawnModel::Laminar,
            intensity: 0.01,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Inlet,
    Outlet,
    Symmetry,
    Wall,
}

fn role(name: &str) -> Role {
    match name {
        "inlet" => Role::Inlet,
        "outlet" => Role::Outlet,
        "symmetry" => Role::Symmetry,
        _ => Role::Wall,
    }
}

fn kind(role: Role) -> &'static str {
    match role {
        Role::Inlet | Role::Outlet => "patch",
        Role::Symmetry => "symmetryPlane",
        Role::Wall => "wall",
    }
}

/// Twice the signed area of a loop: positive when it runs counter-clockwise.
fn area(edges: &[Edge]) -> f64 {
    let mut twice = 0.0;
    for edge in edges {
        for w in edge.points.windows(2) {
            if let [p, q] = w {
                twice += p.0 * q.1 - q.0 * p.1;
            }
        }
    }
    twice
}

impl Drawn {
    /// Sets one number by its name (`cell-size`, `far-cell-size`, `thickness`, `speed`,
    /// `viscosity`).
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        match name {
            "cell-size" => self.cell_size = value,
            "far-cell-size" => self.far_cell_size = Some(value),
            "thickness" => self.thickness = value,
            "speed" => self.speed = value,
            "viscosity" => self.viscosity = value,
            "intensity" => self.intensity = value,
            _ => return Err(crate::unknown(name, "a drawn region")),
        }
        Ok(())
    }

    /// Sets the physical model by its word (`laminar`, `sst`, `potential`).
    pub fn set_model(&mut self, word: &str) -> Result<()> {
        self.model = DrawnModel::parse(word).ok_or_else(|| {
            CaseError::Invalid(format!(
                "'{word}' is not a model of a drawn region (laminar, sst or potential)"
            ))
        })?;
        Ok(())
    }

    /// The direction the fluid flows through each inlet patch: into the region, perpendicular to
    /// the edges.
    fn inlet_direction(loops: &Loops) -> Vec<(String, (f64, f64))> {
        let mut out: Vec<(String, (f64, f64))> = Vec::new();
        for (i, l) in loops.iter().enumerate() {
            // The region is on the left of an outer loop run counter-clockwise, and of a hole
            // run clockwise.
            let left = (i == 0) == (area(l) > 0.0);
            for e in l {
                if role(&e.patch) != Role::Inlet {
                    continue;
                }
                let (Some(a), Some(b)) = (e.points.first(), e.points.last()) else {
                    continue;
                };
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let n = if left { (-dy, dx) } else { (dy, -dx) };
                match out.iter_mut().find(|(name, _)| *name == e.patch) {
                    Some((_, v)) => *v = (v.0 + n.0, v.1 + n.1),
                    None => out.push((e.patch.clone(), n)),
                }
            }
        }
        out
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let h = size("the cell size", self.cell_size, 1.0e6)?;
        let far = match self.far_cell_size {
            Some(f) => Some(size("the far cell size", f, 1.0e6)?),
            None => None,
        };
        let depth = size("the thickness", self.thickness, 1.0e6)?;
        let speed = size("the inlet speed", self.speed, 1.0e5)?;
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let loops = self
            .sketch
            .loops(5.0)
            .map_err(|e| CaseError::Invalid(e.to_string()))?;
        let mut names: Vec<String> = Vec::new();
        for e in loops.iter().flatten() {
            if !names.contains(&e.patch) {
                names.push(e.patch.clone());
            }
        }
        let has = |r: Role| names.iter().any(|n| role(n) == r);
        if !has(Role::Inlet) || !has(Role::Outlet) {
            return Err(CaseError::Invalid(
                "a drawn region needs an edge named 'inlet' and one named 'outlet'".into(),
            ));
        }
        let inlets = Self::inlet_direction(&loops);

        let region = Region {
            loops: loops
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|e| Segment {
                            points: e.points.iter().map(|p| [p.0, p.1]).collect(),
                            patch: e.patch.clone(),
                            kind: kind(role(&e.patch)).to_owned(),
                            size: far.filter(|_| role(&e.patch) != Role::Wall),
                        })
                        .collect()
                })
                .collect(),
        };
        let mut options = Options::new(h, Extrusion::Planar { thickness: depth });
        options.max_cells = MAX_CELLS as usize;
        if let Some(f) = far {
            options.max_size = options.max_size.max(f);
        }
        let mut raw = tri2d::mesh(&region, &options).map_err(|e| CaseError::Mesh(e.to_string()))?;
        for p in &mut raw.points {
            *p = Vec3::new(p.x * 1e-3, p.y * 1e-3, p.z * 1e-3);
        }

        let intensity = size("the turbulence intensity", self.intensity, 1.0)?;
        let mut u = String::new();
        let mut p = String::new();
        let mut k_text = String::new();
        let mut omega_text = String::new();
        let mut nut_text = String::new();
        let k_in = 1.5 * (speed * intensity).powi(2);
        let omega_in = k_in / (10.0 * nu.max(f64::MIN_POSITIVE));
        for name in &names {
            let (ut, pt) = match role(name) {
                Role::Inlet => {
                    let (nx, ny) = inlets
                        .iter()
                        .find(|(n, _)| n == name)
                        .map_or((1.0, 0.0), |&(_, v)| v);
                    let norm = nx.hypot(ny);
                    let (vx, vy) = if norm > 0.0 {
                        (speed * nx / norm + 0.0, speed * ny / norm + 0.0)
                    } else {
                        (speed, 0.0)
                    };
                    (
                        format!(
                            "type            fixedValue;\n        value           uniform ({vx} {vy} 0);"
                        ),
                        "type            zeroGradient;".to_owned(),
                    )
                }
                Role::Outlet => (
                    "type            zeroGradient;".to_owned(),
                    "type            fixedValue;\n        value           uniform 0;".to_owned(),
                ),
                Role::Symmetry => (
                    "type            symmetryPlane;".to_owned(),
                    "type            symmetryPlane;".to_owned(),
                ),
                Role::Wall => (
                    if self.model == DrawnModel::Potential {
                        // A flux of zero through the wall, which is all the potential asks of
                        // it. The engine's slip condition is for planar patches, and a drawn
                        // wall is not one; the tangential speed at the wall is left free.
                        "type            fixedValue;\n        value           uniform (0 0 0);"
                    } else {
                        "type            noSlip;"
                    }
                    .to_owned(),
                    "type            zeroGradient;".to_owned(),
                ),
            };
            let (kt, ot, nt) = match role(name) {
                Role::Inlet => (
                    format!("type            fixedValue;\n        value           uniform {k_in};"),
                    format!(
                        "type            fixedValue;\n        value           uniform {omega_in};"
                    ),
                    "type            calculated;\n        value           uniform 0;".to_owned(),
                ),
                Role::Outlet => (
                    format!(
                        "type            inletOutlet;\n        inletValue      uniform {k_in};\n        value           uniform {k_in};"
                    ),
                    format!(
                        "type            inletOutlet;\n        inletValue      uniform {omega_in};\n        value           uniform {omega_in};"
                    ),
                    "type            calculated;\n        value           uniform 0;".to_owned(),
                ),
                Role::Symmetry => (
                    "type            symmetryPlane;".to_owned(),
                    "type            symmetryPlane;".to_owned(),
                    "type            symmetryPlane;".to_owned(),
                ),
                Role::Wall => (
                    format!(
                        "type            kqRWallFunction;\n        value           uniform {k_in};"
                    ),
                    format!(
                        "type            omegaWallFunction;\n        value           uniform {omega_in};"
                    ),
                    "type            nutkWallFunction;\n        value           uniform 0;"
                        .to_owned(),
                ),
            };
            let _ = write!(k_text, "    {name}\n    {{\n        {kt}\n    }}\n");
            let _ = write!(omega_text, "    {name}\n    {{\n        {ot}\n    }}\n");
            let _ = write!(nut_text, "    {name}\n    {{\n        {nt}\n    }}\n");
            let _ = write!(u, "    {name}\n    {{\n        {ut}\n    }}\n");
            let _ = write!(p, "    {name}\n    {{\n        {pt}\n    }}\n");
        }
        let empty = "    frontAndBack\n    {\n        type            empty;\n    }\n";
        let mut files = match self.model {
            DrawnModel::Laminar => laminar_settings(nu),
            DrawnModel::KOmegaSst => turbulent_settings(BodyModel::KOmegaSst, nu),
            DrawnModel::Potential => potential_settings(),
        };
        files.push(File {
            path: "0/U",
            text: format!(
                "{}dimensions      [0 1 -1 0 0 0 0];\n\ninternalField   uniform (0 0 0);\n\nboundaryField\n{{\n{u}{empty}}}\n",
                header("volVectorField", "", "U")
            ),
        });
        files.push(File {
            path: "0/p",
            text: format!(
                "{}dimensions      [0 2 -2 0 0 0 0];\n\ninternalField   uniform 0;\n\nboundaryField\n{{\n{p}{empty}}}\n",
                header("volScalarField", "", "p")
            ),
        });
        if self.model == DrawnModel::KOmegaSst {
            for (path, name, dims, internal, text) in [
                ("0/k", "k", "[0 2 -2 0 0 0 0]", k_in, &k_text),
                (
                    "0/omega",
                    "omega",
                    "[0 0 -1 0 0 0 0]",
                    omega_in,
                    &omega_text,
                ),
                (
                    "0/nut",
                    "nut",
                    "[0 2 -1 0 0 0 0]",
                    k_in / omega_in,
                    &nut_text,
                ),
            ] {
                files.push(File {
                    path,
                    text: format!(
                        "{}dimensions      {dims};\n\ninternalField   uniform {internal};\n\nboundaryField\n{{\n{text}{empty}}}\n",
                        header("volScalarField", "", name)
                    ),
                });
            }
        }
        Ok(FileSet {
            files,
            block_mesh_dict: String::new(),
            raw_mesh: Some(raw),
            solid_mesh: None,
            application: match self.model {
                DrawnModel::Potential => "potentialFoam",
                _ => "simpleFoam",
            },
        })
    }
}

/// The settings of a potential-flow run: one linear solve for `Φ`, repeated for the
/// non-orthogonality of the mesh. `nu` is zero and there is no turbulence model: the model is
/// inviscid.
fn potential_settings() -> Vec<File> {
    vec![
        File {
            path: "system/controlDict",
            text: format!(
                "{}application     potentialFoam;\nstartFrom       startTime;\nstartTime       0;\nstopAt          endTime;\nendTime         1;\ndeltaT          1;\nwriteControl    timeStep;\nwriteInterval   1;\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  10;\ntimeFormat      general;\ntimePrecision   6;\nrunTimeModifiable true;\n",
                header("dictionary", "system", "controlDict")
            ),
        },
        File {
            path: "system/fvSchemes",
            text: format!(
                "{}ddtSchemes\n{{\n    default         steadyState;\n}}\n\ngradSchemes\n{{\n    default         Gauss linear;\n}}\n\ndivSchemes\n{{\n    default         none;\n}}\n\nlaplacianSchemes\n{{\n    default         Gauss linear corrected;\n}}\n\ninterpolationSchemes\n{{\n    default         linear;\n}}\n\nsnGradSchemes\n{{\n    default         corrected;\n}}\n",
                header("dictionary", "system", "fvSchemes")
            ),
        },
        File {
            path: "system/fvSolution",
            text: format!(
                "{}solvers\n{{\n    Phi\n    {{\n        solver          PCG;\n        preconditioner  DIC;\n        tolerance       1e-12;\n        relTol          0;\n        maxIter         5000;\n    }}\n}}\n\npotentialFlow\n{{\n    nNonOrthogonalCorrectors 4;\n}}\n",
                header("dictionary", "system", "fvSolution")
            ),
        },
        File {
            path: "constant/transportProperties",
            text: format!(
                "{}transportModel Newtonian;\n\nnu              0;\n",
                header("dictionary", "constant", "transportProperties")
            ),
        },
        File {
            path: "constant/turbulenceProperties",
            text: format!(
                "{}simulationType laminar;\n",
                header("dictionary", "constant", "turbulenceProperties")
            ),
        },
    ]
}
