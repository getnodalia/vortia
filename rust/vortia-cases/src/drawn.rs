//! A region drawn in the sketch: closed lines and arcs whose edges have names, meshed with
//! triangles and run as laminar incompressible flow.
//!
//! What an edge does follows its name: `inlet` is where the fluid comes in at the case's speed,
//! straight through the edge; `outlet` is held at zero pressure; `symmetry` is a symmetry plane;
//! any other name is a wall. Every name is its own patch, so results can be read per edge.

use std::fmt::Write as _;

use vortia_core::Vec3;
use vortia_mesh::tri2d::{self, Extrusion, Layers, Options, Region, Segment};
use vortia_sketch::{Edge, Loops, Sketch};

use crate::channel::{at_face_centres, laminar_settings};
use crate::error::{CaseError, Result};
use crate::files::{File, FileSet, header};
use crate::unsteady::{self, Unsteady};
use crate::{MAX_CELLS, size};

/// A curve is cut every so many degrees at the most, however large the cells.
pub(crate) const CURVE_STEP: f64 = 5.0;

/// The length of the edges of the finest curve that [`CURVE_STEP`] cuts
/// shorter than the cells of size `h`, mm: below that size the cells on it
/// are as small as asked for, above it they stay as they are.
pub(crate) fn finer_curve(sketch: &Sketch, h: f64) -> Option<f64> {
    let loops = sketch.loops_for(CURVE_STEP, h).ok()?;
    loops
        .iter()
        .flatten()
        .filter(|e| e.points.len() > 2)
        .filter_map(|e| {
            let (a, b) = (e.points.first()?, e.points.get(1)?);
            Some((b.0 - a.0).hypot(b.1 - a.1))
        })
        .filter(|chord| *chord < 0.95 * h)
        .reduce(f64::min)
}

/// The physics a drawn region is solved with. The label each one carries is what a result is
/// reported under: a potential-flow solution is never presented as a viscous one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Physics {
    /// Steady laminar incompressible flow (`simpleFoam`, no turbulence model).
    #[default]
    Laminar,
    /// Irrotational, inviscid, incompressible potential flow (`potentialFoam`).
    Potential,
    /// Steady incompressible RANS, k-ω SST with wall functions (`simpleFoam`).
    Rans,
}

impl Physics {
    /// What the model physically is, in words: this is the label results carry.
    pub fn label(self) -> &'static str {
        match self {
            Physics::Laminar => {
                "Laminar incompressible Navier-Stokes (steady, no turbulence model)"
            }
            Physics::Potential => {
                "Incompressible potential flow (irrotational, inviscid; no boundary layer, no separation, no drag)"
            }
            Physics::Rans => {
                "Incompressible RANS, k-omega SST with wall functions (steady, viscous, turbulent)"
            }
        }
    }

    /// The word the command line and manifests use.
    pub fn word(self) -> &'static str {
        match self {
            Physics::Laminar => "laminar",
            Physics::Potential => "potential",
            Physics::Rans => "rans",
        }
    }

    /// The physics a word names.
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "laminar" => Some(Physics::Laminar),
            "potential" => Some(Physics::Potential),
            "rans" => Some(Physics::Rans),
            _ => None,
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
    /// What is solved.
    pub physics: Physics,
    /// Turbulence intensity of the stream (RANS only), as a fraction of the speed.
    pub intensity: f64,
    /// Prism layers on every wall, if asked for: thin cells that resolve the boundary layer.
    pub layers: Option<Layers>,
    /// Whether the fluid comes in as in a long channel, `speed` being the mean of the parabola,
    /// and not at the same speed everywhere.
    pub parabolic_inlet: bool,
    /// Follows the flow in time; `None` looks for the steady one.
    pub unsteady: Option<Unsteady>,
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
            physics: Physics::Laminar,
            intensity: 0.01,
            layers: None,
            parabolic_inlet: false,
            unsteady: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Inlet,
    Outlet,
    Symmetry,
    Wall,
}

fn role(name: &str) -> Role {
    match name {
        "inlet" => Role::Inlet,
        "outlet" | "exit" => Role::Outlet,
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

/// `v` made one long; along `x` when it has no length.
fn unit(v: (f64, f64)) -> (f64, f64) {
    let norm = v.0.hypot(v.1);
    if norm > 0.0 {
        (v.0 / norm + 0.0, v.1 / norm + 0.0)
    } else {
        (1.0, 0.0)
    }
}

impl Drawn {
    /// Sets one number by its name (`cell-size`, `far-cell-size`, `thickness`, `speed`,
    /// `viscosity`, `intensity`, `layers`, `first-layer`, `layer-growth`, `parabolic-inlet`), or
    /// one that makes the case follow time: `duration` (s), `courant`, `reference-length` (mm).
    pub fn set(&mut self, name: &str, value: f64) -> Result<()> {
        match name {
            "cell-size" => self.cell_size = value,
            "far-cell-size" => self.far_cell_size = Some(value),
            "thickness" => self.thickness = value,
            "speed" => self.speed = value,
            "viscosity" => self.viscosity = value,
            "intensity" => self.intensity = value,
            "layers" => {
                self.layers = if value >= 1.0 {
                    let mut l = self.layers.clone().unwrap_or(Layers {
                        first: self.cell_size * 0.05,
                        growth: 1.2,
                        count: 1,
                    });
                    l.count = value as usize;
                    Some(l)
                } else {
                    None
                }
            }
            "first-layer" | "layer-growth" => {
                let mut l = self.layers.clone().unwrap_or(Layers {
                    first: self.cell_size * 0.05,
                    growth: 1.2,
                    count: 5,
                });
                if name == "first-layer" {
                    l.first = value;
                } else {
                    l.growth = value;
                }
                self.layers = Some(l);
            }
            "parabolic-inlet" => self.parabolic_inlet = value != 0.0,
            "duration" => self.unsteady.get_or_insert_default().duration = value,
            "courant" => self.unsteady.get_or_insert_default().courant = value,
            "reference-length" => self.unsteady.get_or_insert_default().length = Some(value),
            _ => return Err(crate::unknown(name, "a drawn region")),
        }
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

    /// The drawing cut into edges no longer than the cells, and the names of its edges in the
    /// order they are met.
    pub(crate) fn outline(&self) -> Result<(Loops, Vec<String>)> {
        let h = size("the cell size", self.cell_size, 1.0e6)?;
        let loops = self
            .sketch
            .loops_for(CURVE_STEP, h)
            .map_err(|e| CaseError::Invalid(e.to_string()))?;
        let mut names: Vec<String> = Vec::new();
        for e in loops.iter().flatten() {
            if !names.contains(&e.patch) {
                names.push(e.patch.clone());
            }
        }
        Ok((loops, names))
    }

    /// The mesh of triangles inside `loops`, in metres; `role` says what each edge is.
    pub(crate) fn triangles(
        &self,
        loops: &Loops,
        role: impl Fn(&str) -> Role,
    ) -> Result<vortia_foamfile::RawPolyMesh> {
        let h = size("the cell size", self.cell_size, 1.0e6)?;
        let far = match self.far_cell_size {
            Some(f) => Some(size("the far cell size", f, 1.0e6)?),
            None => None,
        };
        let depth = size("the thickness", self.thickness, 1.0e6)?;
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
        options.layers = self.layers.clone();
        if let Some(f) = far {
            options.max_size = options.max_size.max(f);
        }
        let mut raw = tri2d::mesh(&region, &options).map_err(|e| CaseError::Mesh(e.to_string()))?;
        for p in &mut raw.points {
            *p = Vec3::new(p.x * 1e-3, p.y * 1e-3, p.z * 1e-3);
        }
        Ok(raw)
    }

    pub(crate) fn files(&self) -> Result<FileSet> {
        let speed = size("the inlet speed", self.speed, 1.0e5)?;
        let nu = size("the viscosity", self.viscosity, 1.0e3)?;
        let (loops, names) = self.outline()?;
        let has = |r: Role| names.iter().any(|n| role(n) == r);
        // A layer named "axis" says the drawing is half of a round body, which a flat region
        // cannot stand for: solved as one, the axis would be a wall.
        if names.iter().any(|n| n == "axis") {
            return Err(CaseError::Invalid(
                "this drawing has an edge named 'axis', so it is the half section of a body of \
                 revolution and a drawn region is planar: `vortia new region DIR FILE` makes it an \
                 axisymmetric compressible case (rename the edge if it is a wall)"
                    .to_owned(),
            ));
        }
        if !has(Role::Inlet) || !has(Role::Outlet) {
            return Err(CaseError::Invalid(
                "a drawn region needs an edge named 'inlet' and one named 'outlet' (or 'exit')"
                    .to_owned(),
            ));
        }
        let inlets = Self::inlet_direction(&loops);

        let raw = self.triangles(&loops, role)?;

        let mut u = String::new();
        let mut p = String::new();
        for name in &names {
            let (ut, pt) = match role(name) {
                Role::Inlet => {
                    let (nx, ny) = inlets
                        .iter()
                        .find(|(n, _)| n == name)
                        .map_or((1.0, 0.0), |&(_, v)| unit(v));
                    let value = if self.parabolic_inlet {
                        if !unsteady::straight(&loops, name) {
                            return Err(CaseError::Invalid(format!(
                                "a parabolic inlet must be straight, and '{name}' is not"
                            )));
                        }
                        unsteady::parabolic(&raw, name, (nx, ny), speed)?
                    } else {
                        format!("uniform ({} {} 0)", speed * nx + 0.0, speed * ny + 0.0)
                    };
                    (
                        format!("type            fixedValue;\n        value           {value};"),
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
                    "type            noSlip;".to_owned(),
                    "type            zeroGradient;".to_owned(),
                ),
            };
            let _ = write!(u, "    {name}\n    {{\n        {ut}\n    }}\n");
            let _ = write!(p, "    {name}\n    {{\n        {pt}\n    }}\n");
        }
        let empty = "    frontAndBack\n    {\n        type            empty;\n    }\n";
        let mut files = match self.physics {
            Physics::Laminar => laminar_settings(nu),
            Physics::Potential => potential_settings(nu),
            Physics::Rans => rans_settings(nu),
        };
        if self.physics != Physics::Potential {
            at_face_centres(&mut files);
        }
        if self.physics == Physics::Rans {
            let boundaries: Vec<_> = names
                .iter()
                .map(|n| (n.as_str(), Some(role(n))))
                .chain([("frontAndBack", None)])
                .collect();
            files.extend(turbulence_fields(&boundaries, speed, nu, self.intensity)?);
        }
        if let Some(unsteady) = &self.unsteady {
            if self.physics == Physics::Potential {
                return Err(CaseError::Invalid(
                    "a potential flow has no time to follow: `duration` needs physics=laminar or \
                     physics=rans"
                        .into(),
                ));
            }
            let along = inlets.first().map_or((1.0, 0.0), |&(_, v)| unit(v));
            let turbulent = self.physics == Physics::Rans;
            unsteady.apply(
                &mut files,
                &loops,
                (along, speed),
                (self.cell_size, self.thickness),
                turbulent,
            )?;
        }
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
        Ok(FileSet {
            files,
            block_mesh_dict: String::new(),
            raw_mesh: Some(raw),
            solid_mesh: None,
            application: match self.physics {
                Physics::Potential => "potentialFoam",
                Physics::Laminar | Physics::Rans if self.unsteady.is_some() => "pimpleFoam",
                Physics::Laminar | Physics::Rans => "simpleFoam",
            },
        })
    }
}

/// `k`, `omega` and `nut` for a k-ω SST run: a stream of the given intensity at the inlet, wall
/// functions on every wall, symmetry planes where the drawing has them.
pub(crate) fn turbulence_fields(
    boundaries: &[(&str, Option<Role>)],
    speed: f64,
    nu: f64,
    intensity: f64,
) -> Result<Vec<File>> {
    if !(intensity.is_finite() && intensity > 0.0 && intensity < 1.0) {
        return Err(CaseError::Invalid(
            "the turbulence intensity must be between 0 and 1 (0.01 is 1 %)".into(),
        ));
    }
    let k = 1.5 * (speed * intensity).powi(2);
    let omega = k / (10.0 * nu);
    let nut = k / omega;
    if [k, omega, nut].iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err(CaseError::Invalid("Invalid inlet turbulence values".into()));
    }
    let make = |name: &'static str,
                path: &'static str,
                dims: &str,
                internal: f64,
                wall: &str,
                inlet: Option<f64>,
                outlet: &str| {
        let mut body = String::new();
        for &(patch, boundary) in boundaries {
            let t = match boundary {
                None => "type            empty;".to_owned(),
                Some(Role::Inlet) => match inlet {
                    Some(v) => {
                        format!("type            fixedValue;\n        value           uniform {v};")
                    }
                    None => {
                        "type            calculated;\n        value           uniform 0;".to_owned()
                    }
                },
                Some(Role::Outlet) => outlet.to_owned(),
                Some(Role::Symmetry) => "type            symmetryPlane;".to_owned(),
                Some(Role::Wall) => wall.to_owned(),
            };
            let _ = write!(body, "    {patch}\n    {{\n        {t}\n    }}\n");
        }
        File {
            path,
            text: format!(
                "{}dimensions      {dims};\n\ninternalField   uniform {internal};\n\nboundaryField\n{{\n{body}}}\n",
                header("volScalarField", "", name)
            ),
        }
    };
    let inlet_outlet = |v: f64| {
        format!(
            "type            inletOutlet;\n        inletValue      uniform {v};\n        value           uniform {v};"
        )
    };
    let calculated = "type            calculated;\n        value           uniform 0;";
    Ok(vec![
        make(
            "k",
            "0/k",
            "[0 2 -2 0 0 0 0]",
            k,
            &format!("type            kqRWallFunction;\n        value           uniform {k};"),
            Some(k),
            &inlet_outlet(k),
        ),
        make(
            "omega",
            "0/omega",
            "[0 0 -1 0 0 0 0]",
            omega,
            &format!(
                "type            omegaWallFunction;\n        value           uniform {omega};"
            ),
            Some(omega),
            &inlet_outlet(omega),
        ),
        make(
            "nut",
            "0/nut",
            "[0 2 -1 0 0 0 0]",
            nut,
            "type            nutkWallFunction;\n        value           uniform 0;",
            None,
            calculated,
        ),
    ])
}

/// The settings of a potential-flow case (`potentialFoam`): one linear solve of `Φ`.
pub(crate) fn potential_settings(nu: f64) -> Vec<File> {
    let mut files = laminar_settings(nu);
    for f in &mut files {
        match f.path {
            "system/controlDict" => {
                f.text = format!(
                    "{}application     potentialFoam;\nstartFrom       startTime;\nstartTime       0;\nstopAt          endTime;\nendTime         1;\ndeltaT          1;\nwriteControl    timeStep;\nwriteInterval   1;\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  8;\ntimeFormat      general;\ntimePrecision   6;\nrunTimeModifiable true;\n",
                    header("dictionary", "system", "controlDict")
                );
            }
            "system/fvSchemes" => {
                f.text = format!(
                    "{}ddtSchemes\n{{\n    default         steadyState;\n}}\n\ngradSchemes\n{{\n    default         Gauss linear;\n}}\n\ndivSchemes\n{{\n    default         none;\n}}\n\nlaplacianSchemes\n{{\n    default         Gauss linear uncorrected;\n}}\n\ninterpolationSchemes\n{{\n    default         linear;\n}}\n\nsnGradSchemes\n{{\n    default         uncorrected;\n}}\n",
                    header("dictionary", "system", "fvSchemes")
                );
            }
            "system/fvSolution" => {
                f.text = format!(
                    "{}solvers\n{{\n    Phi\n    {{\n        solver          GAMG;\n        smoother        GaussSeidel;\n        tolerance       1e-12;\n        relTol          0;\n    }}\n}}\n",
                    header("dictionary", "system", "fvSolution")
                );
            }
            _ => {}
        }
    }
    files
}

/// The settings of a steady RANS case: `laminar_settings` with the k-ω SST model switched on and
/// the transport equations of `k` and `omega`.
pub(crate) fn rans_settings(nu: f64) -> Vec<File> {
    let mut files = laminar_settings(nu);
    for f in &mut files {
        match f.path {
            "system/controlDict" => {
                // A write every ten iterations: the run's monitored quantities are read from them.
                f.text = f
                    .text
                    .replace("endTime         2000;", "endTime         4000;")
                    .replace("writeInterval   100;", "writeInterval   10;");
            }
            "system/fvSchemes" => {
                f.text = f.text.replace(
                    "    div((nuEff*dev2",
                    "    div(phi,k)      bounded Gauss upwind;\n    div(phi,omega)  bounded Gauss upwind;\n    div((nuEff*dev2",
                );
                f.text
                    .push_str("\nwallDist\n{\n    method          meshWave;\n}\n");
            }
            "system/fvSolution" => {
                f.text = f
                    .text
                    // Drawn regions can have non-orthogonal cells near curves. Iterate the
                    // pressure correction as in the other unstructured RANS templates.
                    .replace("nNonOrthogonalCorrectors 0;", "nNonOrthogonalCorrectors 2;")
                    .replace(
                        "    U\n    {",
                        "    \"(k|omega)\"\n    {\n        solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-09;\n        relTol          0.05;\n    }\n\n    U\n    {",
                    )
                    .replace(
                        "        U               1e-06;\n",
                        "        U               1e-06;\n        \"(k|omega)\"    1e-06;\n",
                    )
                    .replace(
                        "        U               0.9;\n",
                        "        U               0.9;\n        \"(k|omega)\"    0.8;\n",
                    );
            }
            "constant/turbulenceProperties" => {
                f.text = format!(
                    "{}simulationType RAS;\n\nRAS\n{{\n    RASModel        kOmegaSST;\n    turbulence      on;\n    printCoeffs     on;\n}}\n",
                    header("dictionary", "constant", "turbulenceProperties")
                );
            }
            _ => {}
        }
    }
    files
}

#[cfg(test)]
mod physics_tests {
    use super::Physics;

    #[test]
    fn every_physics_has_a_distinct_label_and_round_trips_its_word() {
        let all = [Physics::Laminar, Physics::Potential, Physics::Rans];
        for p in all {
            assert_eq!(Physics::from_word(p.word()), Some(p));
            assert!(all.iter().filter(|q| q.label() == p.label()).count() == 1);
        }
        assert_eq!(Physics::from_word("turbulent"), None);
        assert!(Physics::Potential.label().contains("inviscid"));
    }
}
