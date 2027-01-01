//! The `system/` and `constant/` dictionaries a solver reads.

use std::path::{Path, PathBuf};

use vortia_foamfile::{Dictionary, Entry, FoamFile, Value};
use vortia_fv::limited::GradScheme;
use vortia_fv::ops::{Convection, FaceMean, SnGrad};
use vortia_fv::vector::FaceScheme;
use vortia_fv::{Controls, FvError, FvGeometry};
use vortia_mesh::PolyMesh;

use crate::error::{Result, SolverError};

/// A case directory and its dictionaries.
pub struct Case {
    pub dir: PathBuf,
    pub control: Dictionary,
    /// The files `controlDict` `#include`s, which `control` already holds.
    pub included: Vec<String>,
    pub schemes: Dictionary,
    pub solution: Dictionary,
}

/// A dictionary the solver can use as written: one with a directive in it
/// (`#include`, `#calc`, …) is refused, since what it would have changed is
/// not known until it is evaluated, and the engine does not evaluate them yet.
pub fn read_dict(path: &Path) -> Result<Dictionary> {
    let d = FoamFile::open(path)?.dictionary()?.1;
    match first_directive(&d) {
        Some(key) => Err(SolverError::Setup(format!(
            "{}: '{key}' is not supported yet",
            path.display()
        ))),
        None => Ok(d),
    }
}

/// `controlDict`, each `#include "name"` of its top level replaced by the
/// entries of `system/name` (a plain file name: no directory, so a case
/// cannot send the engine elsewhere), and the names it included.
fn read_control(system: &Path) -> Result<(Dictionary, Vec<String>)> {
    let path = system.join("controlDict");
    let raw = FoamFile::open(&path)?.dictionary()?.1;
    let mut control = Dictionary::new();
    let mut included = Vec::new();
    for (key, entry) in raw.entries() {
        let Entry::Directive(args) = entry else {
            control.insert(key, entry.clone());
            continue;
        };
        let name = match (key, args.as_slice()) {
            ("#include", [one]) => one.as_word().filter(|n| plain_file_name(n)),
            _ => None,
        };
        let Some(name) = name else {
            return Err(SolverError::Setup(format!(
                "{}: '{key}' is not supported yet; #include takes the name of a file in system",
                path.display()
            )));
        };
        for (k, e) in read_dict(&system.join(name))?.entries() {
            control.set(k, e.clone());
        }
        included.push(name.to_owned());
    }
    match first_directive(&control) {
        Some(key) => Err(SolverError::Setup(format!(
            "{}: '{key}' is not supported yet",
            path.display()
        ))),
        None => Ok((control, included)),
    }
}

/// A file name with no path in it.
fn plain_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
}

/// SI exponents: kg, m, s, K, mol, A, cd.
pub type Dims = [i32; 7];
/// The name OpenFOAM gives the interpolation of `1/(A − H1) − 1/A`, which SIMPLEC adds.
pub const SIMPLEC_PART: &str = "interpolate(((1|((1|(1|A(U)))-H(1)))-(1|A(U))))";
pub const KINEMATIC_DIFFUSIVITY: Dims = [0, 2, -1, 0, 0, 0, 0];
pub const VELOCITY: Dims = [0, 1, -1, 0, 0, 0, 0];
pub const VOLUME_FLUX: Dims = [0, 3, -1, 0, 0, 0, 0];
pub const KINEMATIC_PRESSURE: Dims = [0, 2, -2, 0, 0, 0, 0];

/// Refuses `value` unless it is the dimension set `expected`, written as
/// five or seven numbers as OpenFOAM accepts it.
pub fn check_dimensions(what: &str, value: &Value, expected: Dims) -> Result<()> {
    let wrong = || {
        SolverError::Setup(format!(
            "{what} has dimensions {}, expected {}",
            shown_dims(value),
            format_dims(expected)
        ))
    };
    let Value::Dimensions(items) = value else {
        return Err(wrong());
    };
    // OpenFOAM 13 writes units, `[m^2/s]`, where older versions wrote exponents.
    let words: Option<Vec<&str>> = items
        .iter()
        .map(|v| match v {
            Value::Word(w) => Some(w.as_str()),
            _ => None,
        })
        .collect();
    if let Some(words) = words.filter(|w| !w.is_empty()) {
        return match unit_dims(&words.join(" ")) {
            Some(d) if d == expected => Ok(()),
            _ => Err(wrong()),
        };
    }
    let numbers: Option<Vec<f64>> = items.iter().map(Value::as_scalar).collect();
    let numbers = numbers
        .filter(|n| n.len() == 5 || n.len() == 7)
        .ok_or_else(wrong)?;
    let same = expected
        .iter()
        .enumerate()
        .all(|(i, &e)| (numbers.get(i).copied().unwrap_or(0.0) - f64::from(e)).abs() < 1e-10);
    if same { Ok(()) } else { Err(wrong()) }
}

/// The dimension set of a unit expression such as `m^2/s` or `kg/m^3`: the
/// base units and the ones that are a product of them with a factor of 1.
/// Anything else (`mm`, `cSt`, `ft`) is `None`: its value would need a scale
/// the engine does not apply.
pub(crate) fn unit_dims(unit: &str) -> Option<Dims> {
    // kg m s K mol A cd
    let base = |name: &str| -> Option<Dims> {
        Some(match name {
            "kg" => [1, 0, 0, 0, 0, 0, 0],
            "m" => [0, 1, 0, 0, 0, 0, 0],
            "s" => [0, 0, 1, 0, 0, 0, 0],
            "K" => [0, 0, 0, 1, 0, 0, 0],
            "mol" => [0, 0, 0, 0, 1, 0, 0],
            "A" => [0, 0, 0, 0, 0, 1, 0],
            "cd" => [0, 0, 0, 0, 0, 0, 1],
            "N" => [1, 1, -2, 0, 0, 0, 0],
            "Pa" => [1, -1, -2, 0, 0, 0, 0],
            "J" => [1, 2, -2, 0, 0, 0, 0],
            "W" => [1, 2, -3, 0, 0, 0, 0],
            // OpenFOAM's named dimension sets, as `dimensions [velocity];`.
            "dimless" => [0; 7],
            "mass" => [1, 0, 0, 0, 0, 0, 0],
            "length" => [0, 1, 0, 0, 0, 0, 0],
            "time" => [0, 0, 1, 0, 0, 0, 0],
            "temperature" => [0, 0, 0, 1, 0, 0, 0],
            "area" => [0, 2, 0, 0, 0, 0, 0],
            "volume" => [0, 3, 0, 0, 0, 0, 0],
            "rate" | "turbulentOmega" => [0, 0, -1, 0, 0, 0, 0],
            "velocity" => [0, 1, -1, 0, 0, 0, 0],
            "acceleration" => [0, 1, -2, 0, 0, 0, 0],
            "density" => [1, -3, 0, 0, 0, 0, 0],
            "force" => [1, 1, -2, 0, 0, 0, 0],
            "energy" => [1, 2, -2, 0, 0, 0, 0],
            "power" => [1, 2, -3, 0, 0, 0, 0],
            "pressure" => [1, -1, -2, 0, 0, 0, 0],
            "dynamicViscosity" => [1, -1, -1, 0, 0, 0, 0],
            "kinematicViscosity" | "diffusivity" | "turbulentViscosity" => [0, 2, -1, 0, 0, 0, 0],
            "kinematicPressure" | "turbulentKineticEnergy" => [0, 2, -2, 0, 0, 0, 0],
            "turbulentEpsilon" => [0, 2, -3, 0, 0, 0, 0],
            _ => return None,
        })
    };
    let mut total = [0i32; 7];
    let mut sign = 1;
    let mut term = String::new();
    let mut ops = Vec::new();
    // Split into terms, each with the sign of the operator before it.
    for c in unit.chars().chain(std::iter::once('/')) {
        if c == '*' || c == '/' || c == ' ' {
            if !term.is_empty() {
                ops.push((sign, std::mem::take(&mut term)));
                sign = 1;
            }
            // Blanks around an operator leave the operator's sign alone.
            if c == '/' {
                sign = -1;
            }
        } else {
            term.push(c);
        }
    }
    if ops.is_empty() {
        return None;
    }
    for (sign, term) in ops {
        let (name, power) = match term.split_once('^') {
            Some((n, p)) => (n, p.parse::<i32>().ok()?),
            None => (term.as_str(), 1),
        };
        let dims = base(name)?;
        for (t, d) in total.iter_mut().zip(dims) {
            *t += sign * power * d;
        }
    }
    Some(total)
}

fn format_dims(d: Dims) -> String {
    let parts: Vec<String> = d.iter().map(i32::to_string).collect();
    format!("[{}]", parts.join(" "))
}

fn shown_dims(value: &Value) -> String {
    match value {
        Value::Dimensions(items) => {
            let parts: Vec<String> = items
                .iter()
                .map(|v| match v {
                    Value::Word(w) => w.clone(),
                    other => other
                        .as_scalar()
                        .map_or_else(|| "?".into(), |x| x.to_string()),
                })
                .collect();
            format!("[{}]", parts.join(" "))
        }
        _ => "none".into(),
    }
}

fn first_directive(d: &Dictionary) -> Option<&str> {
    d.entries().find_map(|(k, e)| match e {
        // `#print` and `#echo` only write a message when OpenFOAM reads the file.
        Entry::Directive(_) if matches!(k, "#print" | "#echo") => None,
        Entry::Directive(_) => Some(k),
        Entry::Dict(inner) => first_directive(inner),
        Entry::Values(_) => None,
    })
}

impl Case {
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref().to_owned();
        let system = dir.join("system");
        let (control, included) = read_control(&system)?;
        Ok(Self {
            control,
            included,
            // `grad(U) $limited;` and `div(phi,e) $energy;` share entries.
            // fvSolution keeps its own references (see `solver_dict`).
            schemes: read_dict(&system.join("fvSchemes"))?
                .expand_macros()
                .map_err(|e| SolverError::Setup(format!("fvSchemes: {e}")))?,
            solution: read_dict(&system.join("fvSolution"))?,
            dir,
        })
    }

    /// The case's mesh with its geometry, refused when it cannot be solved
    /// on: a flipped face or a collapsed cell would otherwise give
    /// coefficients that look valid and a result that is not.
    ///
    /// One that moves is refused too: only `pimpleFoam` takes it, and it asks for it by
    /// [name](Self::mesh_at_rest).
    pub fn mesh(&self) -> Result<(PolyMesh, FvGeometry)> {
        if vortia_fields::mesh_moves(&self.dir)? {
            return Err(SolverError::Setup(
                "constant/dynamicMeshDict: a mesh that moves is only solved by pimpleFoam".into(),
            ));
        }
        self.mesh_at_rest()
    }

    /// The mesh as the files have it, though it moves later.
    pub(crate) fn mesh_at_rest(&self) -> Result<(PolyMesh, FvGeometry)> {
        let mesh = PolyMesh::read_case(&self.dir)?;
        let fv = FvGeometry::new(&mesh);
        let problems = vortia_mesh::check::check(&mesh, &fv.geo).unsolvable();
        if !problems.is_empty() {
            return Err(SolverError::Setup(format!(
                "the mesh cannot be solved on: {}",
                problems.join(", ")
            )));
        }
        Ok((mesh, fv))
    }

    /// [`turning_mesh`](Self::turning_mesh), for the solvers that only take periodic sides moved
    /// along a line.
    pub fn periodic_mesh(&self) -> Result<(PolyMesh, FvGeometry)> {
        let (mesh, fv) = self.turning_mesh()?;
        if fv.turns() {
            return Err(SolverError::Setup(
                "periodic sides that turn into each other are only solved by simpleFoam and pimpleFoam".into(),
            ));
        }
        Ok((mesh, fv))
    }

    /// [`mesh`](Self::mesh) with its periodic sides, and those of a seam, made one, for the
    /// solvers that take them, those that turn into each other too.
    pub fn turning_mesh(&self) -> Result<(PolyMesh, FvGeometry)> {
        let (mesh, fv) = self.mesh()?;
        if !mesh.patches().iter().any(|p| p.kind.is_joined()) {
            return Ok((mesh, fv));
        }
        let mesh = mesh.join_periodic()?;
        let fv = FvGeometry::new(&mesh);
        Ok((mesh, fv))
    }

    /// What `timeActivatedFileUpdate` does to an included file: from each
    /// time on, the entries of the file that time names replace it. Empty
    /// when `controlDict` has no such function object. Files that are not
    /// plain names in `system`, or that `controlDict` did not include, are
    /// refused.
    pub fn file_schedule(&self, file: &str) -> Result<Vec<(f64, Dictionary)>> {
        let Some(functions) = self.control.dict("functions") else {
            return Ok(Vec::new());
        };
        let bad = |what: String| SolverError::Setup(format!("controlDict functions: {what}"));
        let in_system = |value: Option<&str>| -> Option<String> {
            let name = value?.strip_prefix("<system>/")?;
            plain_file_name(name).then(|| name.to_owned())
        };
        let mut out = Vec::new();
        for (name, entry) in functions.entries() {
            let Entry::Dict(d) = entry else { continue };
            if d.word("type") != Some("timeActivatedFileUpdate") {
                continue;
            }
            let target = in_system(d.word("fileToUpdate"))
                .ok_or_else(|| bad(format!("{name}: fileToUpdate must be \"<system>/file\"")))?;
            if target != file {
                continue;
            }
            if !self.included.iter().any(|i| i == file) {
                return Err(bad(format!("{name}: '{file}' is not #included")));
            }
            let pairs = d
                .values("timeVsFile")
                .and_then(|v| v.first())
                .and_then(Value::as_list)
                .ok_or_else(|| bad(format!("{name}: timeVsFile is not a list")))?;
            for pair in pairs {
                let item = pair.as_list().unwrap_or_default();
                let time = item.first().and_then(Value::as_scalar);
                let source = in_system(item.get(1).and_then(Value::as_word));
                let (Some(time), Some(source)) = (time, source) else {
                    return Err(bad(format!(
                        "{name}: timeVsFile entries are (time \"<system>/file\")"
                    )));
                };
                out.push((time, read_dict(&self.dir.join("system").join(source))?));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(out)
    }

    pub fn application(&self) -> Option<&str> {
        self.control.word("application")
    }

    /// `constant/<name>`, or the file OpenFOAM 13 calls it
    /// (`physicalProperties` for `transportProperties`, `momentumTransport`
    /// for `turbulenceProperties`) when only that one is there.
    pub fn constant_file(&self, name: &str) -> std::path::PathBuf {
        let names: &[&str] = match name {
            "transportProperties" => &["transportProperties", "physicalProperties"],
            "turbulenceProperties" => &["turbulenceProperties", "momentumTransport"],
            _ => &[],
        };
        let constant = self.dir.join("constant");
        names
            .iter()
            .map(|n| constant.join(n))
            .find(|p| p.is_file() || p.with_extension("gz").is_file())
            .unwrap_or_else(|| constant.join(name))
    }

    /// A word of the `controlDict`, such as the `solver` module OpenFOAM 13 names.
    pub fn control_word(&self, key: &str) -> Option<&str> {
        self.control.word(key)
    }

    pub fn scalar(&self, key: &str) -> Result<f64> {
        self.control
            .scalar(key)
            .ok_or_else(|| SolverError::Setup(format!("controlDict has no number '{key}'")))
    }

    /// A scheme entry as words: the field's own key, else `default`.
    pub fn scheme(&self, section: &str, key: &str) -> Result<Vec<String>> {
        let d = self
            .schemes
            .dict(section)
            .ok_or_else(|| SolverError::Setup(format!("fvSchemes has no '{section}'")))?;
        let missing = || SolverError::Setup(format!("fvSchemes/{section} has no '{key}'"));
        let values = match d.values(key) {
            Some(v) => v,
            None => {
                let default = d.values("default").ok_or_else(missing)?;
                // `default none` asks for every key to be given.
                if default.iter().filter_map(|v| v.as_word()).eq(["none"]) {
                    return Err(missing());
                }
                default
            }
        };
        // Numbers stay: `cellLimited Gauss linear 1` is not `... linear`.
        Ok(values
            .iter()
            .filter_map(|v| match v {
                Value::Label(n) => Some(n.to_string()),
                Value::Scalar(x) => Some(x.to_string()),
                other => other.as_word().map(str::to_owned),
            })
            .collect())
    }

    /// The convection scheme `divSchemes` gives for `key`.
    pub fn convection(&self, key: &str) -> Result<Convection> {
        let w = self.scheme("divSchemes", key)?;
        Ok(Convection::from_scheme(&words(&w))?)
    }

    /// As [`convection`](Self::convection), also taking `linearUpwind`, with
    /// the gradient its `gradSchemes` entry gives.
    pub fn convection_with_grad(&self, key: &str) -> Result<Convection> {
        let w = self.scheme("divSchemes", key)?;
        Ok(Convection::from_scheme_with(&words(&w), |name| {
            Some(
                self.grad_scheme(name)
                    .map_err(|e| FvError::Setup(e.to_string())),
            )
        })?)
    }

    /// The `gradSchemes` entry for `key`: `Gauss linear` or
    /// `cellLimited Gauss linear k`.
    pub fn grad_scheme(&self, key: &str) -> Result<GradScheme> {
        let w = self.scheme("gradSchemes", key)?;
        Ok(GradScheme::from_scheme(&words(&w))?)
    }

    /// The surface-normal gradient of `laplacianSchemes` for `key`, with or
    /// without the non-orthogonal correction.
    pub fn laplacian_sn_grad(&self, key: &str) -> Result<SnGrad> {
        let w = self.scheme("laplacianSchemes", key)?;
        Ok(SnGrad::from_scheme(&words(&w))?)
    }

    /// As [`laplacian_sn_grad`](Self::laplacian_sn_grad), also taking
    /// `Gauss linear limited k` (or `limited corrected k`): the corrected
    /// gradient with its correction limited to `k` times the orthogonal
    /// part, returned as the coefficient beside `Corrected`.
    pub fn limited_laplacian_sn_grad(&self, key: &str) -> Result<(SnGrad, Option<f64>)> {
        let w = self.scheme("laplacianSchemes", key)?;
        match words(&w).as_slice() {
            ["Gauss", "linear", "limited", rest @ ..] => Ok((SnGrad::Corrected, limit(rest, key)?)),
            other => Ok((SnGrad::from_scheme(other)?, None)),
        }
    }

    /// As [`limited_laplacian_sn_grad`](Self::limited_laplacian_sn_grad) for the pressure
    /// equation, whose `1/A` can go to the faces with `Gauss reverseLinear` too.
    pub fn pressure_laplacian(&self, key: &str) -> Result<(SnGrad, Option<f64>, FaceMean)> {
        let w = self.scheme("laplacianSchemes", key)?;
        match words(&w).as_slice() {
            ["Gauss", "reverseLinear", "limited", rest @ ..] => Ok((
                SnGrad::Corrected,
                limit(rest, key)?,
                FaceMean::ReverseLinear,
            )),
            ["Gauss", "reverseLinear", rest @ ..] => {
                let plain: Vec<&str> = ["Gauss", "linear"].iter().chain(rest).copied().collect();
                Ok((SnGrad::from_scheme(&plain)?, None, FaceMean::ReverseLinear))
            }
            _ => {
                let (sn_grad, limit) = self.limited_laplacian_sn_grad(key)?;
                Ok((sn_grad, limit, FaceMean::Linear))
            }
        }
    }

    /// How SIMPLEC's part of the pressure's coefficient goes to the faces, the entry
    /// [`SIMPLEC_PART`] of `interpolationSchemes`: `linear` or `reverseLinear`.
    pub fn simplec_mean(&self) -> Result<FaceMean> {
        let own = self
            .schemes
            .dict("interpolationSchemes")
            .is_some_and(|d| d.get(SIMPLEC_PART).is_some());
        if !own {
            return Ok(FaceMean::Linear);
        }
        let w = self.scheme("interpolationSchemes", SIMPLEC_PART)?;
        match words(&w).as_slice() {
            ["linear"] => Ok(FaceMean::Linear),
            ["reverseLinear"] => Ok(FaceMean::ReverseLinear),
            other => Err(SolverError::Setup(format!(
                "interpolation scheme '{}' for {SIMPLEC_PART} is not supported yet; use linear or \
                 reverseLinear",
                other.join(" ")
            ))),
        }
    }

    /// As [`face_sn_grad`](Self::face_sn_grad), also taking `limited k` and
    /// `limited corrected k`.
    pub fn limited_face_sn_grad(&self, key: &str) -> Result<(SnGrad, Option<f64>)> {
        let w = self.scheme("snGradSchemes", key)?;
        match words(&w).as_slice() {
            ["limited", rest @ ..] => Ok((SnGrad::Corrected, limit(rest, key)?)),
            _ => Ok((self.face_sn_grad(key)?, None)),
        }
    }

    /// The surface-normal gradient of `laplacianSchemes` for `key`, refusing
    /// a non-orthogonal correction, which the solvers do not have yet.
    pub fn uncorrected_sn_grad(&self, key: &str) -> Result<SnGrad> {
        let w = self.scheme("laplacianSchemes", key)?;
        let s = SnGrad::from_scheme(&words(&w))?;
        if s == SnGrad::Corrected {
            return Err(SolverError::Setup(format!(
                "laplacian scheme '{}' for {key} is not supported yet; \
                 use Gauss linear orthogonal or uncorrected",
                w.join(" ")
            )));
        }
        Ok(s)
    }

    /// The `snGradSchemes` entry for `key`, `corrected` included.
    pub fn face_sn_grad(&self, key: &str) -> Result<SnGrad> {
        let w = self.scheme("snGradSchemes", key)?;
        match words(&w).as_slice() {
            ["corrected"] => Ok(SnGrad::Corrected),
            ["uncorrected"] => Ok(SnGrad::Uncorrected),
            ["orthogonal"] => Ok(SnGrad::Orthogonal),
            _ => Err(SolverError::Setup(format!(
                "snGrad scheme '{}' for {key} is not supported yet; \
                 use corrected, uncorrected or orthogonal",
                w.join(" ")
            ))),
        }
    }

    /// The `snGradSchemes` entry for `key`, refusing a non-orthogonal
    /// correction, which the solvers do not have yet.
    pub fn uncorrected_face_sn_grad(&self, key: &str) -> Result<SnGrad> {
        let w = self.scheme("snGradSchemes", key)?;
        match w.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["orthogonal"] => Ok(SnGrad::Orthogonal),
            ["uncorrected"] => Ok(SnGrad::Uncorrected),
            _ => Err(SolverError::Setup(format!(
                "snGrad scheme '{}' for {key} is not supported yet; use orthogonal or uncorrected",
                w.join(" ")
            ))),
        }
    }

    /// The `gradSchemes` entry for `grad(U)` of the incompressible solvers:
    /// `Gauss linear` or `Gauss skewCorrected linear`.
    pub fn velocity_grad(&self) -> Result<GradScheme> {
        match self.grad_scheme("grad(U)")? {
            GradScheme::CellLimited(_) => Err(SolverError::Setup(
                "grad(U) cannot be limited here; use Gauss linear or Gauss skewCorrected linear"
                    .into(),
            )),
            scheme => Ok(scheme),
        }
    }

    /// How the velocity is taken to the faces for the flux the pressure
    /// equation corrects, `flux(HbyA)` of `interpolationSchemes`: `linear` or
    /// `skewCorrected linear`. Every other entry has to be `linear`, but for the one
    /// [`simplec_mean`](Self::simplec_mean) reads.
    pub fn flux_scheme(&self) -> Result<FaceScheme> {
        const KEY: &str = "flux(HbyA)";
        let skewed = self
            .schemes
            .dict("interpolationSchemes")
            .is_some_and(|d| d.get(KEY).is_some())
            && self.scheme("interpolationSchemes", KEY)? == ["skewCorrected", "linear"];
        if !skewed {
            self.require_linear_interpolation_but(&[SIMPLEC_PART])?;
            return Ok(FaceScheme::Linear);
        }
        self.require_linear_interpolation_but(&[KEY, SIMPLEC_PART])?;
        Ok(FaceScheme::SkewCorrected)
    }

    /// Refuses a `gradSchemes` entry for `grad(field)` other than
    /// `Gauss linear`, the gradient the engine has.
    pub fn require_gauss_linear_grad(&self, field: &str) -> Result<()> {
        let w = self.scheme("gradSchemes", &format!("grad({field})"))?;
        if w != ["Gauss", "linear"] {
            return Err(SolverError::Setup(format!(
                "grad scheme '{}' is not supported yet; use Gauss linear",
                w.join(" ")
            )));
        }
        Ok(())
    }

    /// Refuses `interpolationSchemes` other than `linear`, the one the
    /// engine's face interpolation is: `interpolate(rAU)` and `flux(HbyA)`
    /// read their own keys there, so every entry is checked, not only
    /// `default`.
    pub fn require_linear_interpolation(&self) -> Result<()> {
        self.require_linear_interpolation_but(&[])
    }

    fn require_linear_interpolation_but(&self, except: &[&str]) -> Result<()> {
        let Some(d) = self.schemes.dict("interpolationSchemes") else {
            return Ok(());
        };
        for (key, entry) in d.entries().filter(|(key, _)| !except.contains(key)) {
            // Every value has to be a word: `linear (upwind)` is not linear.
            let words: Vec<&str> = match entry {
                vortia_foamfile::Entry::Values(v) => {
                    v.iter().map(|v| v.as_word().unwrap_or("(…)")).collect()
                }
                _ => vec!["{…}"],
            };
            if words != ["linear"] {
                return Err(SolverError::Setup(format!(
                    "interpolation scheme '{}' for {key} is not supported yet; use linear",
                    words.join(" ")
                )));
            }
        }
        Ok(())
    }

    /// The linear-solver settings for `field`, by exact key then pattern.
    pub fn solver_controls(&self, field: &str) -> Result<(String, String, Controls)> {
        let d = self.solver_dict(field)?;
        let defaults = Controls::default();
        let count = |k: &str, def: usize| {
            d.label(k)
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(def)
        };
        let controls = Controls {
            tolerance: d.scalar("tolerance").unwrap_or(defaults.tolerance),
            rel_tol: d.scalar("relTol").unwrap_or(defaults.rel_tol),
            max_iter: count("maxIter", defaults.max_iter),
            min_iter: count("minIter", defaults.min_iter),
        };
        // `preconditioner DIC;` or `preconditioner { preconditioner DIC; … }`.
        let precon = d
            .dict("preconditioner")
            .and_then(|p| p.word("preconditioner"))
            .or_else(|| d.word("preconditioner"))
            .or_else(|| d.word("smoother"))
            .unwrap_or("none")
            .to_owned();
        let solver = d
            .word("solver")
            .ok_or_else(|| SolverError::Setup(format!("no 'solver' for '{field}'")))?;
        Ok((solver.to_owned(), precon, controls))
    }

    /// The `fvSolution/solvers` entry for `field`, by exact key then
    /// pattern, with `$other` lines replaced by that entry's contents (what
    /// `pFinal { $p; relTol 0; }` means).
    pub fn solver_dict(&self, field: &str) -> Result<Dictionary> {
        let solvers = self
            .solution
            .dict("solvers")
            .ok_or_else(|| SolverError::Setup("fvSolution has no 'solvers'".into()))?;
        let find = |name: &str| {
            solvers.dict(name).or_else(|| {
                solvers.entries().rev().find_map(|(k, e)| match e {
                    Entry::Dict(d) if key_matches(k, name) => Some(d),
                    _ => None,
                })
            })
        };
        let d = find(field).ok_or_else(|| {
            SolverError::Setup(format!("fvSolution/solvers has no entry for '{field}'"))
        })?;
        expand(
            d,
            &find,
            0,
            &mut Budget {
                entries: MAX_EXPANDED_ENTRIES,
                weight: MAX_EXPANDED_WEIGHT,
            },
        )
    }

    pub fn non_orthogonal_correctors(&self, algorithm: &str) -> usize {
        self.solution
            .dict(algorithm)
            .and_then(|d| d.label("nNonOrthogonalCorrectors"))
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0)
            .min(100)
    }
}

/// The most entries `$` references may expand to in one lookup: depth
/// alone does not bound a dictionary that names another many times over.
const MAX_EXPANDED_ENTRIES: usize = 10_000;
/// The most the copies one lookup makes may weigh (see [`weight`]): a few
/// references to one huge value would otherwise copy it into memory many
/// times over while staying well under the entry count.
const MAX_EXPANDED_WEIGHT: usize = 1 << 22;

/// Roughly the bytes an entry holds: one per value plus its text.
fn weight(entry: &Entry) -> usize {
    fn value(v: &Value) -> usize {
        match v {
            Value::Word(s) | Value::Str(s) | Value::Code(s) => 1 + s.len(),
            Value::Label(_) | Value::Scalar(_) => 1,
            Value::List(l) | Value::Dimensions(l) => 1 + l.iter().map(value).sum::<usize>(),
            Value::Dict(d) => 1 + dict(d),
            Value::Keyed(k, d) => 1 + k.len() + dict(d),
        }
    }
    fn dict(d: &Dictionary) -> usize {
        d.entries().map(|(k, e)| k.len() + weight(e)).sum()
    }
    match entry {
        Entry::Dict(d) => 1 + dict(d),
        Entry::Values(v) | Entry::Directive(v) => 1 + v.iter().map(value).sum::<usize>(),
    }
}

struct Budget {
    entries: usize,
    weight: usize,
}

impl Budget {
    /// Charges one copy of `key = entry`, key included.
    fn copy(&mut self, key: &str, entry: &Entry) -> Result<()> {
        let cost = key.len().saturating_add(weight(entry));
        self.weight = self.weight.checked_sub(cost).ok_or_else(|| {
            SolverError::Setup("fvSolution: '$' references copy too much data".into())
        })?;
        Ok(())
    }
}

/// `d` with each `$name` entry replaced by the entries of `find(name)`.
fn expand<'a>(
    d: &Dictionary,
    find: &impl Fn(&str) -> Option<&'a Dictionary>,
    depth: u32,
    budget: &mut Budget,
) -> Result<Dictionary> {
    if depth > 8 {
        return Err(SolverError::Setup(
            "fvSolution: '$' references nest too deep".into(),
        ));
    }
    let mut out = Dictionary::new();
    for (key, entry) in d.entries() {
        budget.entries = budget.entries.checked_sub(1).ok_or_else(|| {
            SolverError::Setup(format!(
                "fvSolution: '$' references expand to more than {MAX_EXPANDED_ENTRIES} entries"
            ))
        })?;
        match key.strip_prefix('$') {
            Some(name) => {
                let other = find(name).ok_or_else(|| {
                    SolverError::Setup(format!("fvSolution/solvers has no '{name}' for '${name}'"))
                })?;
                for (k, e) in expand(other, find, depth + 1, budget)?.entries() {
                    budget.copy(k, e)?;
                    out.set(k, e.clone());
                }
            }
            None => {
                budget.copy(key, entry)?;
                out.set(key, entry.clone());
            }
        }
    }
    Ok(out)
}

/// Whether the `fvSolution` key `pattern` matches `name`: the key is a
/// regular expression that must match the whole name. Supports literals,
/// `.`, groups, `|`, and the postfix `*`, `+` and `?`, which covers
/// `"(U|k|epsilon)Final"`, `"alpha.*"` and `"(p|pFinal)"`.
pub(crate) fn key_matches(pattern: &str, name: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = name.chars().collect();
    let mut budget = 20_000usize;
    re_alt(&pat, &text, &[0], &mut budget).contains(&text.len())
}

/// Every position the alternation `pat` can reach from `starts`.
fn re_alt(pat: &[char], text: &[char], starts: &[usize], budget: &mut usize) -> Vec<usize> {
    let mut depth = 0usize;
    let mut from = 0usize;
    let mut out = Vec::new();
    for i in 0..=pat.len() {
        match pat.get(i) {
            Some('(') => depth += 1,
            Some(')') => depth = depth.saturating_sub(1),
            Some('|') if depth == 0 => {}
            Some(_) => continue,
            None => {}
        }
        if pat.get(i).is_none_or(|c| *c == '|') && depth == 0 {
            if let Some(branch) = pat.get(from..i) {
                out.extend(re_seq(branch, text, starts, budget));
            }
            from = i + 1;
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Every position the sequence `pat` can reach from `starts`.
fn re_seq(pat: &[char], text: &[char], starts: &[usize], budget: &mut usize) -> Vec<usize> {
    let mut cur = starts.to_vec();
    let mut i = 0usize;
    while i < pat.len() {
        // One atom: a group or a single character.
        let (group, atom_end) = if pat.get(i) == Some(&'(') {
            let mut depth = 0usize;
            let mut close = pat.len();
            for (j, c) in pat.iter().enumerate().skip(i) {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            close = j;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            (pat.get(i + 1..close), close + 1)
        } else {
            (None, i + 1)
        };
        let (min, unbounded, next) = match pat.get(atom_end) {
            Some('*') => (0, true, atom_end + 1),
            Some('+') => (1, true, atom_end + 1),
            Some('?') => (0, false, atom_end + 1),
            _ => (1, false, atom_end),
        };
        let max_reps = if unbounded {
            text.len() + 1
        } else {
            min.max(1)
        };
        let mut reached: Vec<usize> = Vec::new();
        let mut layer = cur.clone();
        for count in 0..=max_reps {
            if count >= min {
                reached.extend(layer.iter().copied());
            }
            if count == max_reps || layer.is_empty() || *budget == 0 {
                break;
            }
            *budget -= 1;
            let mut after = Vec::new();
            match group {
                Some(g) => after.extend(re_alt(g, text, &layer, budget)),
                None => {
                    let single = pat.get(i);
                    for &p in &layer {
                        if let (Some(pc), Some(tc)) = (single, text.get(p))
                            && (*pc == '.' || pc == tc)
                        {
                            after.push(p + 1);
                        }
                    }
                }
            }
            after.sort_unstable();
            after.dedup();
            layer = after;
        }
        reached.sort_unstable();
        reached.dedup();
        cur = reached;
        i = next;
    }
    cur
}

/// A time as OpenFOAM names its directory: `%g` with 6 significant digits.
pub fn time_name(t: f64) -> String {
    time_name_with(t, DEFAULT_TIME_PRECISION)
}

/// `timePrecision` when `controlDict` gives none.
pub const DEFAULT_TIME_PRECISION: u32 = 6;
/// More digits than an `f64` holds say nothing.
pub const MAX_TIME_PRECISION: u32 = 17;

/// The name OpenFOAM gives time `t` with `precision` significant digits
/// (C's `%g`).
pub fn time_name_with(t: f64, precision: u32) -> String {
    if t == 0.0 {
        return "0".into();
    }
    let p = precision.clamp(1, MAX_TIME_PRECISION) as i32;
    // `%g` picks its style by the exponent after rounding to `p` digits:
    // 999999.7 is `1e+06`, not `1000000`.
    let digits = usize::try_from(p - 1).unwrap_or(0);
    let sci = format!("{t:.digits$e}");
    let (mant, e) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = e.parse().unwrap_or(0);
    if !(-4..p).contains(&exp) {
        let mant = trim(mant);
        let sign = if exp < 0 { '-' } else { '+' };
        return format!("{mant}e{sign}{:02}", exp.abs());
    }
    let decimals = usize::try_from(p - 1 - exp).unwrap_or(0);
    trim(&format!("{t:.decimals$}"))
}

fn trim(s: &str) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s.to_owned()
    }
}

fn words(w: &[String]) -> Vec<&str> {
    w.iter().map(String::as_str).collect()
}

/// The coefficient of `limited [corrected] k`, from the words after
/// `limited`: a number from 0 to 1.
fn limit(rest: &[&str], key: &str) -> Result<Option<f64>> {
    let k = match rest {
        [k] | ["corrected", k] => k,
        _ => {
            return Err(SolverError::Setup(format!(
                "the limited scheme of {key} needs a coefficient: limited 0.5"
            )));
        }
    };
    match k.parse::<f64>() {
        Ok(k) if (0.0..=1.0).contains(&k) => Ok(Some(k)),
        _ => Err(SolverError::Setup(format!(
            "the limited scheme of {key} needs a coefficient from 0 to 1, not '{k}'"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::{time_name, time_name_with};

    /// The nozzle's fvSchemes share entries by `$name`; they resolve to the
    /// schemes they name, numbers included.
    #[test]
    fn fv_schemes_share_entries_by_macro() {
        use vortia_fv::limited::GradScheme;
        let dir = tempfile::tempdir().unwrap();
        let system = dir.path().join("system");
        std::fs::create_dir_all(&system).unwrap();
        for f in ["controlDict", "fvSolution"] {
            std::fs::write(system.join(f), "a 1;").unwrap();
        }
        std::fs::write(
            system.join("fvSchemes"),
            "gradSchemes { default Gauss linear; limited cellLimited Gauss linear 1; \
             grad(U) $limited; } \
             divSchemes { default none; energy bounded Gauss linearUpwind limited; \
             div(phi,e) $energy; }",
        )
        .unwrap();
        let case = super::Case::open(dir.path()).unwrap();
        assert_eq!(
            case.grad_scheme("grad(U)").unwrap(),
            GradScheme::CellLimited(1.0)
        );
        assert_eq!(
            case.grad_scheme("grad(p)").unwrap(),
            GradScheme::GaussLinear
        );
        let c = case.convection_with_grad("div(phi,e)").unwrap();
        assert!(c.bounded);
        assert_eq!(
            c.interpolation.grad_scheme(),
            Some(GradScheme::CellLimited(1.0))
        );
        // A solver that does not apply the correction refuses the scheme.
        assert!(case.convection("div(phi,e)").is_err());
    }

    #[test]
    fn references_that_fan_out_are_bounded() {
        // Each level names the one below ten times: 10^8 entries at the end.
        let mut text = String::from("solvers { l0 { tolerance 1; } ");
        for level in 1..=8 {
            let refs: String = (0..10).map(|_| format!("$l{}; ", level - 1)).collect();
            text.push_str(&format!("l{level} {{ {refs} }} "));
        }
        text.push('}');
        let dir = tempfile::tempdir().unwrap();
        let system = dir.path().join("system");
        std::fs::create_dir_all(&system).unwrap();
        for f in ["controlDict", "fvSchemes"] {
            std::fs::write(system.join(f), "a 1;").unwrap();
        }
        std::fs::write(system.join("fvSolution"), text).unwrap();
        let case = super::Case::open(dir.path()).unwrap();
        assert!(case.solver_dict("l1").is_ok());
        let err = case.solver_dict("l8").unwrap_err().to_string();
        assert!(err.contains("more than"), "{err}");
        // Repeating one reference keeps one copy of what it names, not one
        // per repeat, so a large value named many times stays one value.
        let d = case.solver_dict("l2").unwrap();
        assert_eq!(d.entries().count(), 1);
    }

    #[test]
    fn references_to_a_large_value_are_bounded_by_size() {
        // A 1 MB word named 1000 times: few entries, a gigabyte of copies.
        let big = "w".repeat(1 << 20);
        let refs: String = (0..1000).map(|i| format!("r{i} {{ $big; }} ")).collect();
        let all: String = (0..1000).map(|i| format!("$r{i}; ")).collect();
        let text = format!("solvers {{ big {{ v {big}; }} {refs} all {{ {all} }} }}");
        let dir = tempfile::tempdir().unwrap();
        let system = dir.path().join("system");
        std::fs::create_dir_all(&system).unwrap();
        for f in ["controlDict", "fvSchemes"] {
            std::fs::write(system.join(f), "a 1;").unwrap();
        }
        std::fs::write(system.join("fvSolution"), text).unwrap();
        let case = super::Case::open(dir.path()).unwrap();
        assert!(case.solver_dict("r0").is_ok());
        let err = case.solver_dict("all").unwrap_err().to_string();
        assert!(err.contains("too much data"), "{err}");

        // The same with a 1 MB key and a small value.
        let key = "k".repeat(1 << 20);
        let text = format!("solvers {{ big {{ {key} 1; }} {refs} all {{ {all} }} }}");
        std::fs::write(system.join("fvSolution"), text).unwrap();
        let case = super::Case::open(dir.path()).unwrap();
        let err = case.solver_dict("all").unwrap_err().to_string();
        assert!(err.contains("too much data"), "{err}");
    }

    #[test]
    fn time_names_match_openfoam() {
        for (t, name) in [
            (0.0, "0"),
            (1.0, "1"),
            (0.005, "0.005"),
            (100.0, "100"),
            (0.1 + 0.2, "0.3"),
            (1e-5, "1e-05"),
            (1234567.0, "1.23457e+06"),
        ] {
            assert_eq!(time_name(t), name);
        }
        assert_eq!(time_name_with(50000.01, 6), "50000");
        assert_eq!(time_name_with(50000.01, 7), "50000.01");
        assert_eq!(time_name_with(1234567.0, 8), "1234567");
        // The style follows the rounded value, as C's `%g` does.
        assert_eq!(time_name(999999.7), "1e+06");
        assert_eq!(time_name(0.00009999996), "0.0001");
    }
}

#[cfg(test)]
mod unit_tests {
    use super::key_matches;
    #[test]
    fn keys_are_regular_expressions_over_the_whole_name() {
        assert!(key_matches("(U|k|epsilon)Final", "UFinal"));
        assert!(key_matches("(U|k|epsilon)Final", "epsilonFinal"));
        assert!(!key_matches("(U|k|epsilon)Final", "U"));
        assert!(key_matches("(U|k|epsilon)", "k"));
        assert!(!key_matches("(U|k|epsilon)", "kFinal"));
        assert!(key_matches("alpha.*", "alpha.water"));
        assert!(key_matches("(p|pFinal)", "pFinal"));
        assert!(key_matches("p", "p"));
        assert!(!key_matches("p", "pFinal"));
        assert!(key_matches("a?b+", "abbb"));
        assert!(!key_matches("(((", "x"));
    }

    use super::unit_dims;

    #[test]
    fn units_give_their_dimension_sets() {
        assert_eq!(unit_dims("m^2/s"), Some([0, 2, -1, 0, 0, 0, 0]));
        assert_eq!(unit_dims("m^2 / s"), Some([0, 2, -1, 0, 0, 0, 0]));
        assert_eq!(unit_dims("kg/m^3"), Some([1, -3, 0, 0, 0, 0, 0]));
        assert_eq!(unit_dims("Pa"), Some([1, -1, -2, 0, 0, 0, 0]));
        assert_eq!(unit_dims("m^2/s^2"), Some([0, 2, -2, 0, 0, 0, 0]));
        // A scaled unit would need its factor, which the engine does not apply.
        assert_eq!(unit_dims("mm^2/s"), None);
        assert_eq!(unit_dims("cSt"), None);
        assert_eq!(unit_dims(""), None);
    }
}
