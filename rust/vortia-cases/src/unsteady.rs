//! A drawn region followed in time (`pimpleFoam`): the settings that turn its steady case into one
//! whose flow may shed vortices, and what it records of the forces on the bodies in it.
//!
//! The step is second order in time (`backward`) with one pass per step that starts from the line
//! through the last two, and follows the Courant number.

use std::fmt::Write as _;

use vortia_foamfile::RawPolyMesh;
use vortia_sketch::{Edge, Loops};

use crate::error::{CaseError, Result};
use crate::files::{File, header};
use crate::size;

/// How long a region is followed, and how closely.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unsteady {
    /// How much time is simulated, in seconds.
    pub duration: f64,
    /// The Courant number the time step keeps to.
    pub courant: f64,
    /// The length of the coefficients and the Strouhal number, in mm; `None` takes the bodies'
    /// size across the stream.
    pub length: Option<f64>,
}

impl Default for Unsteady {
    fn default() -> Self {
        Self {
            duration: 1.0,
            courant: 1.0,
            length: None,
        }
    }
}

/// How many times the fields are written.
const WRITES: f64 = 50.0;
/// The name of the record `vortia history` reads.
pub const FORCE_RECORD: &str = "forces";

/// The bodies inside a drawing: the patches of its inner outlines, and their extent across the
/// direction `along`, in mm.
fn bodies(loops: &Loops, along: (f64, f64)) -> (Vec<String>, f64) {
    let mut names: Vec<String> = Vec::new();
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for e in loops.iter().skip(1).flatten() {
        if !names.contains(&e.patch) {
            names.push(e.patch.clone());
        }
        for (x, y) in &e.points {
            let across = along.0 * y - along.1 * x;
            lo = lo.min(across);
            hi = hi.max(across);
        }
    }
    (names, hi - lo)
}

impl Unsteady {
    /// Turns the files of a steady case into those of this one. `stream` is the direction and
    /// speed of the flow, `h` the size of the cells and `depth` that of the slice, in mm.
    pub(crate) fn apply(
        &self,
        files: &mut Vec<File>,
        loops: &Loops,
        stream: ((f64, f64), f64),
        (h, depth): (f64, f64),
        turbulent: bool,
    ) -> Result<()> {
        let duration = size("the duration", self.duration, 1.0e9)?;
        let courant = size("the Courant number", self.courant, 100.0)?;
        let (along, speed) = stream;
        // The first steps start from still fluid that the inlet pushes at once.
        let first = (0.1 * h * 1e-3 / speed).min(duration / WRITES);
        let (names, across) = bodies(loops, along);
        let functions = if names.is_empty() {
            String::new()
        } else {
            let length = size("the reference length", self.length.unwrap_or(across), 1.0e9)? * 1e-3;
            format!(
                "\nfunctions\n{{\n{}}}\n",
                force_record(
                    FORCE_RECORD,
                    &names,
                    (along, speed),
                    length,
                    length * depth * 1e-3
                )
            )
        };
        for f in files {
            match f.path {
                "system/controlDict" => {
                    f.text = control(duration, (first, courant), WRITES, &functions);
                }
                "system/fvSchemes" => {
                    f.text = schemes(&f.text);
                }
                "system/fvSolution" => {
                    f.text = solution(if turbulent { "k|omega" } else { "" }, 2, "");
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The `forceCoeffs` entry `name`, [`FORCE_RECORD`] for the body a case is about: the forces on `patches` every step, over `speed`
/// along a direction, a length and an area, in SI units.
pub(crate) fn force_record(
    name: &str,
    patches: &[String],
    (along, speed): ((f64, f64), f64),
    length: f64,
    area: f64,
) -> String {
    let quoted: Vec<String> = patches.iter().map(|n| format!("\"{n}\"")).collect();
    format!(
        "    {name}\n    {{\n        type            forceCoeffs;\n        \
         patches         ({});\n        rho             rhoInf;\n        rhoInf          1;\n        \
         magUInf         {speed};\n        lRef            {length};\n        Aref            {area};\n        \
         dragDir         ({} {} 0);\n        liftDir         ({} {} 0);\n        pitchAxis       (0 0 1);\n        \
         CofR            (0 0 0);\n        writeControl    timeStep;\n        writeInterval   1;\n    }}\n",
        quoted.join(" "),
        along.0,
        along.1,
        0.0 - along.1,
        along.0,
    )
}

/// The control dictionary of a run of `duration` seconds whose step starts at `first` and follows
/// the Courant number, with the fields written `writes` times.
pub(crate) fn control(
    duration: f64,
    (first, courant): (f64, f64),
    writes: f64,
    functions: &str,
) -> String {
    format!(
        "{}application     pimpleFoam;\nstartFrom       latestTime;\nstartTime       0;\nstopAt          endTime;\nendTime         {duration};\ndeltaT          {first};\nadjustTimeStep  yes;\nmaxCo           {courant};\nwriteControl    adjustableRunTime;\nwriteInterval   {};\npurgeWrite      0;\nwriteFormat     ascii;\nwritePrecision  10;\ntimeFormat      general;\ntimePrecision   8;\nrunTimeModifiable true;\n{functions}",
        header("dictionary", "system", "controlDict"),
        duration / writes,
    )
}

/// The schemes of a steady case, in time.
pub(crate) fn schemes(steady: &str) -> String {
    steady
        .replace("steadyState;", "backward;")
        .replace("bounded Gauss", "Gauss")
}

/// The solvers of a run in time: those of the fields named in `carried`, such as `k|omega`, beside
/// the flow's, with the pressure found `corrections` times in each step. `level` goes into the
/// `PIMPLE` entry as it is.
pub(crate) fn solution(carried: &str, corrections: usize, level: &str) -> String {
    let carried = if carried.is_empty() {
        String::new()
    } else {
        format!(
            "    \"({carried}).*\"\n    {{\n        solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-08;\n        relTol          0;\n    }}\n\n"
        )
    };
    format!(
        "{}solvers\n{{\n    p\n    {{\n        solver          GAMG;\n        smoother        GaussSeidel;\n        tolerance       1e-07;\n        relTol          0.05;\n    }}\n\n    pFinal\n    {{\n        $p;\n        relTol          0;\n    }}\n\n{carried}    \"U.*\"\n    {{\n        solver          smoothSolver;\n        smoother        symGaussSeidel;\n        tolerance       1e-08;\n        relTol          0;\n    }}\n}}\n\nPIMPLE\n{{\n    nOuterCorrectors 1;\n    nCorrectors     {corrections};\n    nNonOrthogonalCorrectors 1;\n{level}    // Vortia's own: the step starts from the line through the last two, and\n    // the coupling of the old flux does not depend on the time step.\n    extrapolate     yes;\n    ddtCoupling     full;\n}}\n",
        header("dictionary", "system", "fvSolution")
    )
}

/// The velocities on the faces of an inlet for a parabolic profile of mean `speed` along `along`,
/// as a `nonuniform` list: each face has the profile's own average over it, so the flow that
/// enters is exact on any mesh.
pub(crate) fn parabolic(
    raw: &RawPolyMesh,
    patch: &str,
    along: (f64, f64),
    speed: f64,
) -> Result<String> {
    let bad = || CaseError::Invalid(format!("the inlet '{patch}' has no faces"));
    let p = raw
        .patches
        .iter()
        .find(|p| p.name == patch)
        .ok_or_else(bad)?;
    let mut spans = Vec::with_capacity(p.n_faces);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for f in p.start_face..p.start_face.saturating_add(p.n_faces) {
        let (mut a, mut b) = (f64::INFINITY, f64::NEG_INFINITY);
        for x in raw.faces.face(f).iter().filter_map(|&i| raw.points.get(i)) {
            let s = along.0 * x.y - along.1 * x.x;
            a = a.min(s);
            b = b.max(s);
        }
        lo = lo.min(a);
        hi = hi.max(b);
        spans.push((a, b));
    }
    let width = hi - lo;
    if !(width > 0.0 && width.is_finite()) {
        return Err(bad());
    }
    // The integral of 6 s (1 - s).
    let integral = |s: f64| s * s * (3.0 - 2.0 * s);
    let mut out = format!("nonuniform List<vector> {}\n(\n", spans.len());
    for (a, b) in spans {
        let (a, b) = ((a - lo) / width, (b - lo) / width);
        let v = speed * (integral(b) - integral(a)) / (b - a).max(f64::MIN_POSITIVE);
        let _ = writeln!(out, "({} {} 0)", v * along.0, v * along.1);
    }
    out.push(')');
    Ok(out)
}

/// The straight inlets a parabolic profile can be given to: every edge of the patch on one line.
pub(crate) fn straight(loops: &Loops, patch: &str) -> bool {
    let edges: Vec<&Edge> = loops
        .iter()
        .flatten()
        .filter(|e| e.patch == patch)
        .collect();
    let points: Vec<(f64, f64)> = edges
        .iter()
        .flat_map(|e| e.points.iter().copied())
        .collect();
    let Some(&a) = points.first() else {
        return false;
    };
    let far = |p: &(f64, f64)| (p.0 - a.0).hypot(p.1 - a.1);
    let Some(&b) = points.iter().max_by(|p, q| far(p).total_cmp(&far(q))) else {
        return false;
    };
    let length = far(&b);
    points.iter().all(|p| {
        ((p.0 - a.0) * (b.1 - a.1) - (p.1 - a.1) * (b.0 - a.0)).abs() <= 1e-9 * length * length
    })
}
