//! `vortia study`: one reproducible CFD study of a DXF drawing, from the import to the exports.
//!
//! A study is a folder with a manifest (`vortia-study.json`), the DXF it was made from, one case
//! per run and the exports of each run. The runs share the geometry, the conditions and the
//! sampling sections, and differ only in the physical model and the mesh:
//!
//! - `potential`: incompressible potential flow (inviscid, irrotational), `potentialFoam`;
//! - `rans-coarse`: incompressible viscous RANS, k-ω SST with wall functions, `simpleFoam`;
//! - `rans-fine`: the same on a mesh refined by `refine` (0.5 by default: half the cell size).
//!
//! Every run records what it was made from (the DXF's digest, the conditions, the mesh settings),
//! how it ended (converged, or stopped at the iteration limit, or failed) and what it produced.
//! If an input changes afterwards, the run is marked stale; its results and exports stay where
//! they are, with their provenance, until the run is made again, which moves the old case into
//! `archive/` first.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use vortia_cases::{Drawn, DrawnModel, Geometry};
use vortia_core::Vec3;
use vortia_post::{Case as Post, ForceReference, sha256_hex};

use crate::plot::{Chart, STYLES, Series};

type R<T> = Result<T, String>;

pub const MANIFEST: &str = "vortia-study.json";
const SCHEMA: &str = "vortia.study/1";
const PROFILE_POINTS: usize = 80;
/// The linear-solver lines the log has for a field.
const SOLVING: &str = "Solving for ";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Manifest {
    schema: String,
    name: String,
    vortia_version: String,
    geometry: GeometryRecord,
    conditions: Conditions,
    mesh: MeshSettings,
    sections_m: Vec<f64>,
    bodies: Vec<String>,
    reference: Reference,
    runs: Vec<Run>,
    study_exports: Vec<Export>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct GeometryRecord {
    /// Relative to the study folder.
    file: String,
    sha256: String,
    scale: f64,
    /// How the unit of the drawing was taken, and what the import left out.
    notes: Vec<String>,
    /// Lower and upper corner of the drawing, in millimetres, after the scale.
    bounds_mm: [f64; 4],
    patches: Vec<PatchRole>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct PatchRole {
    name: String,
    role: String,
    edges: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Conditions {
    fluid: String,
    /// Inlet speed, m/s.
    speed: f64,
    /// Kinematic viscosity, m²/s.
    viscosity: f64,
    /// Free-stream turbulence intensity, a fraction of the speed.
    intensity: f64,
    /// The depth of the 2D cells, mm. It only sets the cell volume.
    thickness_mm: f64,
    mach: f64,
    /// Iteration limit of the viscous runs.
    max_iterations: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct MeshSettings {
    cell_size_mm: f64,
    far_cell_size_mm: f64,
    /// The fine mesh's cell size over the coarse one.
    refine: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Reference {
    /// The extent of the body across the stream, m (the length of the coefficients).
    length_m: f64,
    area_m2: f64,
    centre_m: [f64; 2],
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
struct Quality {
    cells: usize,
    points: usize,
    max_non_orthogonality_deg: f64,
    mean_non_orthogonality_deg: f64,
    max_skewness: f64,
    min_cell_volume_m3: f64,
    max_cell_volume_m3: f64,
    ok: bool,
    failed_checks: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
struct CaseRecord {
    dir: String,
    /// What the case was made from, by name: compared with the study's current inputs.
    inputs: BTreeMap<String, String>,
    case_sha256: String,
    mesh_sha256: String,
    quality: Quality,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
struct Execution {
    /// `converged`, `iteration-limit`, `direct` (one linear solve) or `failed`.
    termination: String,
    detail: String,
    iterations: u64,
    last_time: String,
    seconds: f64,
    /// The first (initial) residual of the last iteration, per field.
    final_residuals: BTreeMap<String, f64>,
    /// The tolerances `residualControl` asks for.
    residual_targets: BTreeMap<String, f64>,
    mass_imbalance_percent: f64,
    /// Relative change of each monitored value between the last two times written (empty when
    /// the run wrote only one).
    stability: BTreeMap<String, f64>,
    results_sha256: String,
    solver: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Export {
    path: String,
    kind: String,
    sha256: String,
    /// The runs it shows and the inputs each was made from.
    runs: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Run {
    id: String,
    /// The word of the physical model: `potential`, `sst` or `laminar`.
    model: String,
    /// What the model is, in words.
    label: String,
    application: String,
    cell_size_mm: f64,
    far_cell_size_mm: f64,
    /// `planned`, `meshed`, `current`, `stale` or `failed`.
    state: String,
    stale_reasons: Vec<String>,
    case: Option<CaseRecord>,
    execution: Option<Execution>,
    metrics: BTreeMap<String, f64>,
    exports: Vec<Export>,
    /// What the run was before it was made again: its record, its case moved into `archive/`.
    history: Vec<serde_json::Value>,
}

fn now_name() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_else(|_| "0".into(), |d| d.as_secs().to_string())
}

// ---------------------------------------------------------------------------------------------
// Files and hashes.

fn read_manifest(dir: &Path) -> R<Manifest> {
    let path = dir.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "'{}' is not a study folder: cannot read {MANIFEST} ({e}); make one with `vortia study init`",
            dir.display()
        )
    })?;
    let manifest: Manifest = serde_json::from_str(&text)
        .map_err(|e| format!("{} is not a readable study manifest: {e}", path.display()))?;
    if manifest.schema != SCHEMA {
        return Err(format!(
            "{} has schema '{}', this build reads '{SCHEMA}'",
            path.display(),
            manifest.schema
        ));
    }
    Ok(manifest)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> R<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn write_manifest(dir: &Path, manifest: &Manifest) -> R<()> {
    let text = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(MANIFEST), format!("{text}\n").as_bytes())
}

fn file_sha(path: &Path) -> R<String> {
    std::fs::read(path)
        .map(|b| sha256_hex(&b))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// A digest of the files under `root/rel` for each `rel`, by path and content.
fn tree_sha(root: &Path, rels: &[&str]) -> R<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> R<()> {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return Ok(()),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out)?;
            } else {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    for rel in rels {
        walk(&root.join(rel), &mut files)?;
    }
    files.sort();
    let mut text = String::new();
    for f in files {
        let rel = f
            .strip_prefix(root)
            .unwrap_or(&f)
            .to_string_lossy()
            .into_owned();
        text.push_str(&format!("{rel}:{}\n", file_sha(&f)?));
    }
    Ok(sha256_hex(text.as_bytes()))
}

/// The time directories of a case other than the start one (the results).
fn results_sha(case: &Path) -> R<String> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(case) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() && name != "0" && name.parse::<f64>().is_ok_and(|v| v > 0.0) {
                names.push(name);
            }
        }
    }
    names.sort();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    tree_sha(case, &refs)
}

fn short(sha: &str) -> &str {
    sha.get(..8).unwrap_or(sha)
}

// ---------------------------------------------------------------------------------------------
// Import.

pub use vortia_cad::dxf::explain_error as explain_import_error;

struct Imported {
    drawing: vortia_cad::dxf::Drawing,
    sketch: vortia_sketch::Sketch,
}

fn import(file: &Path, scale: f64) -> R<Imported> {
    let mut drawing =
        vortia_cad::dxf::read(file).map_err(|e| explain_import_error(&e.to_string()))?;
    if (scale - 1.0).abs() > f64::EPSILON {
        drawing
            .scale(scale)
            .map_err(|e| explain_import_error(&e.to_string()))?;
    }
    let sketch = drawing
        .sketch()
        .map_err(|e| explain_import_error(&e.to_string()))?;
    Ok(Imported { drawing, sketch })
}

fn role_of(name: &str) -> &'static str {
    vortia_cad::dxf::layer_role(name)
}

/// The layers of a drawing, each with the role its name gives it and how many pieces it has.
fn roles(drawing: &vortia_cad::dxf::Drawing) -> Vec<PatchRole> {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for o in &drawing.outlines {
        match o {
            vortia_cad::dxf::Outline::Circle { layer, .. } => {
                *count.entry(layer.clone()).or_default() += 1;
            }
            vortia_cad::dxf::Outline::Loop(edges) => {
                for e in edges {
                    *count.entry(e.layer.clone()).or_default() += 1;
                }
            }
        }
    }
    count
        .into_iter()
        .map(|(name, edges)| PatchRole {
            role: role_of(&name).to_owned(),
            name,
            edges,
        })
        .collect()
}

/// Points of the pieces on the layers in `names`, in millimetres.
fn points_of(drawing: &vortia_cad::dxf::Drawing, names: &[String]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for o in &drawing.outlines {
        match o {
            vortia_cad::dxf::Outline::Circle {
                layer,
                center,
                radius,
            } if names.contains(layer) => {
                out.extend([
                    (center.0 - radius, center.1 - radius),
                    (center.0 + radius, center.1 + radius),
                ]);
            }
            vortia_cad::dxf::Outline::Loop(edges) => {
                for e in edges.iter().filter(|e| names.contains(&e.layer)) {
                    out.extend(e.points.iter().copied());
                }
            }
            vortia_cad::dxf::Outline::Circle { .. } => {}
        }
    }
    out
}

fn extent(points: &[(f64, f64)]) -> Option<([f64; 2], [f64; 2])> {
    let first = points.first()?;
    let (mut lo, mut hi) = ([first.0, first.1], [first.0, first.1]);
    for p in points {
        lo = [lo[0].min(p.0), lo[1].min(p.1)];
        hi = [hi[0].max(p.0), hi[1].max(p.1)];
    }
    Some((lo, hi))
}

fn scale_warnings(bounds_mm: [f64; 4]) -> Vec<String> {
    vortia_cad::dxf::scale_warning(bounds_mm)
        .into_iter()
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Building the cases.

fn run_inputs(m: &Manifest, run: &Run) -> BTreeMap<String, String> {
    let mut i = BTreeMap::new();
    i.insert("geometry_sha256".into(), m.geometry.sha256.clone());
    i.insert("scale".into(), m.geometry.scale.to_string());
    i.insert("model".into(), run.model.clone());
    i.insert("speed_m_s".into(), m.conditions.speed.to_string());
    i.insert("viscosity_m2_s".into(), m.conditions.viscosity.to_string());
    i.insert("intensity".into(), m.conditions.intensity.to_string());
    i.insert("thickness_mm".into(), m.conditions.thickness_mm.to_string());
    i.insert("cell_size_mm".into(), run.cell_size_mm.to_string());
    i.insert("far_cell_size_mm".into(), run.far_cell_size_mm.to_string());
    if run.model != "potential" {
        i.insert(
            "max_iterations".into(),
            m.conditions.max_iterations.to_string(),
        );
    }
    i
}

fn drawn_for(m: &Manifest, run: &Run, sketch: vortia_sketch::Sketch) -> R<Drawn> {
    let mut d = Drawn {
        sketch,
        cell_size: run.cell_size_mm,
        far_cell_size: Some(run.far_cell_size_mm),
        thickness: m.conditions.thickness_mm,
        speed: m.conditions.speed,
        viscosity: m.conditions.viscosity,
        intensity: m.conditions.intensity,
        ..Drawn::default()
    };
    d.set_model(&run.model).map_err(|e| e.to_string())?;
    Ok(d)
}

fn quality_of(case: &Path) -> R<Quality> {
    let mesh = vortia_mesh::PolyMesh::read_case(case).map_err(|e| e.to_string())?;
    let geo = vortia_mesh::MeshGeometry::compute(&mesh);
    let r = vortia_mesh::check::check(&mesh, &geo);
    Ok(Quality {
        cells: r.n_cells,
        points: r.n_points,
        max_non_orthogonality_deg: r.non_orthogonality.as_ref().map_or(0.0, |s| s.max),
        mean_non_orthogonality_deg: r.non_orthogonality.as_ref().map_or(0.0, |s| s.mean),
        max_skewness: r.skewness.as_ref().map_or(0.0, |s| s.max),
        min_cell_volume_m3: r.volume.as_ref().map_or(0.0, |s| s.min),
        max_cell_volume_m3: r.volume.as_ref().map_or(0.0, |s| s.max),
        ok: r.is_ok(),
        failed_checks: r.failed_checks(),
    })
}

/// Writes the case of `run` from the study's DXF and conditions, replacing any case there.
fn build_case(dir: &Path, m: &Manifest, run: &Run) -> R<CaseRecord> {
    let imported = import(&dir.join(&m.geometry.file), m.geometry.scale)?;
    let drawn = drawn_for(m, run, imported.sketch)?;
    let rel = format!("cases/{}", run.id);
    let case = dir.join(&rel);
    if case.exists() {
        std::fs::remove_dir_all(&case)
            .map_err(|e| format!("cannot replace {}: {e}", case.display()))?;
    }
    vortia_cases::create(&case, &Geometry::Drawn(drawn)).map_err(|e| e.to_string())?;
    if run.model != "potential" {
        // The iteration limit is a setting of the study, so it is part of what the run was made
        // from.
        let control = case.join("system/controlDict");
        let text = std::fs::read_to_string(&control).map_err(|e| e.to_string())?;
        let edited: Vec<String> = text
            .lines()
            .map(|l| {
                if l.starts_with("endTime") {
                    format!("endTime         {};", m.conditions.max_iterations)
                } else {
                    l.to_owned()
                }
            })
            .collect();
        write_atomic(&control, format!("{}\n", edited.join("\n")).as_bytes())?;
    }
    let quality = quality_of(&case)?;
    Ok(CaseRecord {
        dir: rel,
        inputs: run_inputs(m, run),
        case_sha256: tree_sha(&case, &["0", "constant", "system"])?,
        mesh_sha256: tree_sha(&case, &["constant/polyMesh"])?,
        quality,
    })
}

fn quality_line(id: &str, q: &Quality) -> String {
    format!(
        "{id}: {} cells, {} points; non-orthogonality max {:.1}° mean {:.1}° (limit 70°); skewness max {:.2} (limit 4); cell volume {:.2e} to {:.2e} m³; checks {}",
        q.cells,
        q.points,
        q.max_non_orthogonality_deg,
        q.mean_non_orthogonality_deg,
        q.max_skewness,
        q.min_cell_volume_m3,
        q.max_cell_volume_m3,
        if q.ok {
            "OK".to_owned()
        } else {
            format!("FAILED ({})", q.failed_checks.join("; "))
        }
    )
}

// ---------------------------------------------------------------------------------------------
// Freshness.

/// Marks each run that has results and whose inputs are no longer the study's current ones as
/// stale, with the reasons. Returns whether anything changed.
fn refresh(dir: &Path, m: &mut Manifest) -> bool {
    let mut changed = false;
    let geometry_on_disk = file_sha(&dir.join(&m.geometry.file)).ok();
    let geometry_changed = geometry_on_disk.as_deref() != Some(m.geometry.sha256.as_str());
    let snapshot = m.clone();
    for run in &mut m.runs {
        let Some(record) = run.case.clone() else {
            continue;
        };
        let has_results = run.execution.is_some();
        let mut reasons = Vec::new();
        let now = run_inputs(&snapshot, run);
        for (key, was) in &record.inputs {
            match now.get(key) {
                Some(is) if is == was => {}
                Some(is) => reasons.push(format!(
                    "{key} changed: {} -> {}",
                    if key.ends_with("sha256") {
                        short(was)
                    } else {
                        was
                    },
                    if key.ends_with("sha256") {
                        short(is)
                    } else {
                        is
                    }
                )),
                None => reasons.push(format!("{key} no longer applies")),
            }
        }
        if geometry_changed {
            reasons.push("the DXF on disk differs from the one the study recorded".into());
        }
        let case = dir.join(&record.dir);
        if case.is_dir() {
            if tree_sha(&case, &["0", "constant", "system"])
                .ok()
                .as_deref()
                != Some(record.case_sha256.as_str())
            {
                reasons.push("the case files were edited after the run was prepared".into());
            }
        } else {
            reasons.push("the case folder is missing".into());
        }
        let state = if reasons.is_empty() {
            if !has_results {
                "meshed"
            } else if run
                .execution
                .as_ref()
                .is_some_and(|e| e.termination == "failed")
            {
                "failed"
            } else {
                "current"
            }
        } else if has_results || run.state == "stale" {
            "stale"
        } else {
            "planned"
        };
        if run.state != state || run.stale_reasons != reasons {
            run.state = state.to_owned();
            run.stale_reasons = reasons;
            changed = true;
        }
    }
    changed
}

// ---------------------------------------------------------------------------------------------
// Running.

/// The residual history of a log: `(iteration, field, initial residual)`.
fn residual_history(log: &str) -> Vec<(u64, String, f64)> {
    let mut out = Vec::new();
    let mut iteration = 0u64;
    for line in log.lines() {
        if let Some(t) = line.strip_prefix("Time = ") {
            iteration = t.trim().parse().unwrap_or(iteration);
        } else if let Some(at) = line.find(SOLVING) {
            let rest = &line[at + SOLVING.len()..];
            let Some((field, tail)) = rest.split_once(',') else {
                continue;
            };
            let Some(after) = tail.split("Initial residual = ").nth(1) else {
                continue;
            };
            let number: String = after
                .chars()
                .take_while(|c| c.is_ascii_digit() || "+-.eE".contains(*c))
                .collect();
            if let Ok(v) = number.parse::<f64>() {
                out.push((iteration.max(1), field.trim().to_owned(), v));
            }
        }
    }
    out
}

fn residual_targets(case: &vortia_solvers::Case) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    if let Some(control) = case
        .solution
        .dict("SIMPLE")
        .and_then(|s| s.dict("residualControl"))
    {
        for name in ["p", "U", "k", "omega", "epsilon", "nuTilda"] {
            if let Some(v) = control.scalar(name) {
                out.insert(name.to_owned(), v);
            }
        }
    }
    out
}

fn time_dirs(case: &Path) -> Vec<String> {
    let mut times: Vec<(f64, String)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(case) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Ok(v) = name.parse::<f64>()
                && v > 0.0
                && e.path().is_dir()
            {
                times.push((v, name));
            }
        }
    }
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    times.into_iter().map(|t| t.1).collect()
}

fn vec_mag(v: Vec3) -> f64 {
    v.dot(v).sqrt()
}

/// The monitored values of one time: pressures, the speed, forces and coefficients on the body,
/// mass balance and the extremes of the velocity on each common section.
fn metrics_at(
    post: &Post,
    time: &str,
    m: &Manifest,
    body_patches: &[String],
) -> R<BTreeMap<String, f64>> {
    let e = |x: vortia_post::PostError| x.to_string();
    let mut out = BTreeMap::new();
    let speed = m.conditions.speed;
    let q = 0.5 * speed * speed;
    let p_in = post.patch_stats(time, "p", "inlet").map_err(e)?.average;
    let p_out = post.patch_stats(time, "p", "outlet").map_err(e)?.average;
    let (p_in, p_out) = (
        p_in.first().copied().unwrap_or(0.0),
        p_out.first().copied().unwrap_or(0.0),
    );
    out.insert("p_inlet_mean_m2_s2".into(), p_in);
    out.insert("p_outlet_mean_m2_s2".into(), p_out);
    out.insert("p_drop_inlet_outlet_m2_s2".into(), p_in - p_out);
    if let vortia_post::FieldValues::Vector(u) = post.field(time, "U").map_err(e)? {
        let max = u.iter().map(|v| vec_mag(*v)).fold(0.0, f64::max);
        out.insert("u_max_m_s".into(), max);
        out.insert("u_max_over_inlet".into(), max / speed);
    }
    let mut cp_min = f64::MAX;
    let mut cp_max = f64::MIN;
    for patch in body_patches {
        let s = post.patch_stats(time, "p", patch).map_err(e)?;
        if let (Some(lo), Some(hi)) = (s.min.first(), s.max.first()) {
            cp_min = cp_min.min((lo - p_out) / q);
            cp_max = cp_max.max((hi - p_out) / q);
        }
    }
    if cp_min <= cp_max {
        out.insert("cp_min_on_body".into(), cp_min);
        out.insert("cp_max_on_body".into(), cp_max);
    }
    if !body_patches.is_empty() {
        let reference = ForceReference {
            density: None,
            speed,
            area: m.reference.area_m2,
            length: m.reference.length_m,
            centre: Vec3::new(m.reference.centre_m[0], m.reference.centre_m[1], 0.0),
            ..ForceReference::default()
        };
        let f = post.forces(time, body_patches, &reference).map_err(e)?;
        for metric in f.metrics() {
            if matches!(metric.key, "cd" | "cl" | "drag" | "lift") {
                out.insert(
                    match metric.key {
                        "drag" => "drag_per_density_m3_s2".into(),
                        "lift" => "lift_per_density_m3_s2".into(),
                        other => other.to_owned(),
                    },
                    metric.value,
                );
            }
        }
    }
    let bal = post.mass_balance(time).map_err(e)?;
    out.insert("mass_imbalance_percent".into(), bal.percent());
    out.insert("mass_flow_in_m3_s".into(), bal.inflow());
    for (name, ux_min, ux_max) in section_extremes(post, time, m)? {
        out.insert(format!("ux_min@{name}"), ux_min);
        out.insert(format!("ux_max@{name}"), ux_max);
    }
    Ok(out)
}

fn section_name(x: f64) -> String {
    format!("x={x:.3}m")
}

fn section_line(m: &Manifest, x: f64) -> (Vec3, Vec3) {
    let (y0, y1) = (
        m.geometry.bounds_mm[1] * 1e-3,
        m.geometry.bounds_mm[3] * 1e-3,
    );
    let z = 0.5 * m.conditions.thickness_mm * 1e-3;
    let pad = 1e-4 * (y1 - y0);
    (Vec3::new(x, y0 + pad, z), Vec3::new(x, y1 - pad, z))
}

fn section_extremes(post: &Post, time: &str, m: &Manifest) -> R<Vec<(String, f64, f64)>> {
    let mut out = Vec::new();
    for &x in &m.sections_m {
        let (a, b) = section_line(m, x);
        let (_, samples) = post
            .sample_line(time, "U", a, b, PROFILE_POINTS)
            .map_err(|e| e.to_string())?;
        let ux: Vec<f64> = samples
            .iter()
            .filter_map(|s| s.value.first().copied())
            .collect();
        if let (Some(lo), Some(hi)) = (
            ux.iter().copied().min_by(f64::total_cmp),
            ux.iter().copied().max_by(f64::total_cmp),
        ) {
            out.push((section_name(x), lo, hi));
        }
    }
    Ok(out)
}

fn body_patches(m: &Manifest) -> Vec<String> {
    m.bodies.clone()
}

/// Runs one run: archives what it was, builds the case, solves, records how it ended and the
/// monitored values.
fn run_one(dir: &Path, m: &mut Manifest, id: &str, log: &mut dyn FnMut(&str)) -> R<()> {
    let index = m
        .runs
        .iter()
        .position(|r| r.id == id)
        .ok_or_else(|| format!("the study has no run '{id}'"))?;
    // What the run was goes into its history, and its case folder into archive/.
    let before = m.runs.get(index).cloned().ok_or("no such run")?;
    if before.execution.is_some() {
        let tag = before
            .case
            .as_ref()
            .and_then(|c| c.inputs.get("geometry_sha256"))
            .map_or("x", |s| short(s))
            .to_owned();
        let archived = format!("archive/{id}-{}-{}", tag, now_name());
        if let Some(c) = &before.case {
            let from = dir.join(&c.dir);
            if from.is_dir() {
                std::fs::create_dir_all(dir.join("archive")).map_err(|e| e.to_string())?;
                std::fs::rename(&from, dir.join(&archived))
                    .map_err(|e| format!("cannot archive {}: {e}", from.display()))?;
            }
        }
        let mut snapshot = before.clone();
        snapshot.history = Vec::new();
        let mut value = serde_json::to_value(&snapshot).map_err(|e| e.to_string())?;
        if let Some(o) = value.as_object_mut() {
            o.insert("archived_case".into(), serde_json::Value::String(archived));
            o.insert(
                "superseded_unix".into(),
                serde_json::Value::String(now_name()),
            );
        }
        if let Some(r) = m.runs.get_mut(index) {
            r.history.push(value);
        }
    }
    let run = m.runs.get(index).cloned().ok_or("no such run")?;
    let record = build_case(dir, m, &run)?;
    let case_dir = dir.join(&record.dir);
    log(&format!("{}\n", quality_line(id, &record.quality)));
    if let Some(r) = m.runs.get_mut(index) {
        r.case = Some(record.clone());
        r.execution = None;
        r.metrics.clear();
        r.state = "meshed".into();
        r.stale_reasons.clear();
    }

    let solver_case = vortia_solvers::Case::open(&case_dir).map_err(|e| e.to_string())?;
    let targets = residual_targets(&solver_case);
    let mut text = String::new();
    let started = Instant::now();
    let outcome = vortia_solvers::run(&solver_case, |l| text.push_str(l));
    let seconds = started.elapsed().as_secs_f64();
    let history = residual_history(&text);
    let iterations = history.iter().map(|h| h.0).max().unwrap_or(0);
    let mut csv = String::from("iteration,field,initial_residual\n");
    for (it, field, v) in &history {
        csv.push_str(&format!("{it},{field},{v:e}\n"));
    }
    write_atomic(&case_dir.join("vortia-residuals.csv"), csv.as_bytes())?;
    write_atomic(&case_dir.join("vortia-run.log"), text.as_bytes())?;

    let mut execution = Execution {
        iterations,
        seconds,
        residual_targets: targets.clone(),
        solver: format!("vortia {} ({})", env!("CARGO_PKG_VERSION"), run.application),
        ..Execution::default()
    };
    let mut finals: BTreeMap<String, f64> = BTreeMap::new();
    let last_iteration = iterations;
    for (it, field, v) in &history {
        if *it == last_iteration {
            let key = field.trim_end_matches(['x', 'y', 'z']);
            let key = if key.is_empty() {
                field.as_str()
            } else if field.starts_with('U') {
                "U"
            } else {
                field.as_str()
            };
            let e = finals.entry(key.to_owned()).or_insert(0.0);
            if *e == 0.0 {
                *e = *v;
            } else {
                *e = e.max(*v);
            }
        }
    }
    execution.final_residuals = finals;
    match outcome {
        Err(e) => {
            execution.termination = "failed".into();
            execution.detail = format!(
                "the solver stopped at iteration {iterations}: {e}. The fields written before that are kept"
            );
        }
        Ok(()) => {
            if run.model == "potential" {
                execution.termination = "direct".into();
                execution.detail = "one linear solve for the potential, repeated for the non-orthogonal correction; no iteration limit applies".into();
            } else if text.contains("solution converged") {
                execution.termination = "converged".into();
                execution.detail = format!(
                    "every residual under its target at iteration {iterations}: {}",
                    targets
                        .iter()
                        .map(|(k, v)| format!("{k} < {v:e}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            } else {
                execution.termination = "iteration-limit".into();
                let unmet: Vec<String> = targets
                    .iter()
                    .filter(|(k, v)| execution.final_residuals.get(*k).is_some_and(|r| r >= *v))
                    .map(|(k, v)| {
                        format!(
                            "{k} {:.2e} (target {v:e})",
                            execution.final_residuals.get(k).copied().unwrap_or(0.0)
                        )
                    })
                    .collect();
                execution.detail = format!(
                    "stopped by the iteration limit ({} iterations), not by convergence; residuals not under target: {}",
                    m.conditions.max_iterations,
                    if unmet.is_empty() {
                        "none listed".to_owned()
                    } else {
                        unmet.join(", ")
                    }
                );
            }
        }
    }
    let times = time_dirs(&case_dir);
    execution.last_time = times.last().cloned().unwrap_or_default();
    execution.results_sha256 = results_sha(&case_dir)?;
    let mut metrics = BTreeMap::new();
    if let Some(last) = times.last() {
        let post = Post::open(&case_dir).map_err(|e| e.to_string())?;
        let bodies = body_patches(m);
        match metrics_at(&post, last, m, &bodies) {
            Ok(v) => metrics = v,
            Err(e) => execution
                .detail
                .push_str(&format!(" (monitored values unavailable: {e})")),
        }
        execution.mass_imbalance_percent = metrics
            .get("mass_imbalance_percent")
            .copied()
            .unwrap_or(0.0);
        if times.len() >= 2
            && let Some(prev) = times.get(times.len() - 2)
            && let Ok(before) = metrics_at(&post, prev, m, &bodies)
        {
            for key in [
                "cd",
                "cl",
                "u_max_m_s",
                "p_drop_inlet_outlet_m2_s2",
                "cp_min_on_body",
            ] {
                if let (Some(a), Some(b)) = (before.get(key), metrics.get(key)) {
                    let scale = a.abs().max(b.abs()).max(f64::MIN_POSITIVE);
                    execution.stability.insert(key.to_owned(), (b - a) / scale);
                }
            }
        }
    } else if execution.termination != "failed" {
        execution.termination = "failed".into();
        execution.detail = "the solver wrote no results".into();
    }
    if let Some(r) = m.runs.get_mut(index) {
        r.state = if execution.termination == "failed" {
            "failed".into()
        } else {
            "current".into()
        };
        r.metrics = metrics;
        r.execution = Some(execution);
        if let Some(c) = r.case.as_mut() {
            // The start fields and settings are what the run was made from; the results are
            // hashed in the execution record.
            c.case_sha256 = tree_sha(&case_dir, &["0", "constant", "system"])?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Exports.

fn f(v: f64) -> String {
    format!("{v:e}")
}

fn profile_rows(post: &Post, time: &str, m: &Manifest) -> R<Vec<[f64; 8]>> {
    // section x, y, p, Ux, Uy, |U|, cell, inside
    let mut rows = Vec::new();
    for &x in &m.sections_m {
        let (a, b) = section_line(m, x);
        let (p, ps) = post
            .sample_line(time, "p", a, b, PROFILE_POINTS)
            .map_err(|e| e.to_string())?;
        let (_, us) = post
            .sample_line(time, "U", a, b, PROFILE_POINTS)
            .map_err(|e| e.to_string())?;
        for (i, (sp, su)) in ps.iter().zip(&us).enumerate() {
            let (Some(pv), Some(ux), Some(uy)) = (
                p.at(i).and_then(|v| v.first().copied()),
                su.value.first().copied(),
                su.value.get(1).copied(),
            ) else {
                continue;
            };
            rows.push([
                x,
                sp.point.y,
                pv,
                ux,
                uy,
                ux.hypot(uy),
                sp.cell.map_or(-1.0, |c| c as f64),
                1.0,
            ]);
        }
    }
    Ok(rows)
}

fn register(
    dir: &Path,
    rel: &str,
    kind: &str,
    text: &[u8],
    runs: BTreeMap<String, String>,
) -> R<Export> {
    write_atomic(&dir.join(rel), text)?;
    Ok(Export {
        path: rel.to_owned(),
        kind: kind.to_owned(),
        sha256: sha256_hex(text),
        runs,
    })
}

fn digest_of(run: &Run) -> String {
    run.case
        .as_ref()
        .map(|c| {
            let mut s = String::new();
            for (k, v) in &c.inputs {
                s.push_str(&format!("{k}={v};"));
            }
            sha256_hex(s.as_bytes())
        })
        .unwrap_or_default()
}

fn export_run(dir: &Path, m: &Manifest, run: &Run) -> R<Vec<Export>> {
    let case = dir.join(&run.case.as_ref().ok_or("the run has no case")?.dir);
    let post = Post::open(&case).map_err(|e| e.to_string())?;
    let time = post.latest_time().map_err(|e| e.to_string())?;
    let digest = digest_of(run);
    let base = format!("exports/{}/{}", run.id, short(&digest));
    let own: BTreeMap<String, String> = BTreeMap::from([(run.id.clone(), digest.clone())]);
    let mut out = Vec::new();

    let mut csv = String::from("# study,run,model,time,sections\n");
    csv.push_str(&format!(
        "# {},{},{},{},{}\n",
        m.name,
        run.id,
        run.label,
        time,
        m.sections_m
            .iter()
            .map(|x| format!("{x}"))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    csv.push_str("section_x_m,y_m,p_kinematic_m2_s2,Ux_m_s,Uy_m_s,Umag_m_s,cell\n");
    for r in profile_rows(&post, &time, m)? {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            f(r[0]),
            f(r[1]),
            f(r[2]),
            f(r[3]),
            f(r[4]),
            f(r[5]),
            r[6] as i64
        ));
    }
    out.push(register(
        dir,
        &format!("{base}/profiles.csv"),
        "profiles",
        csv.as_bytes(),
        own.clone(),
    )?);

    let mut fields = vec!["U".to_owned(), "p".to_owned()];
    for extra in ["k", "omega", "nut"] {
        if case.join(&time).join(extra).is_file() {
            fields.push(extra.to_owned());
        }
    }
    let vtu = post.vtu(&time, &fields).map_err(|e| e.to_string())?;
    out.push(register(
        dir,
        &format!("{base}/fields.vtu"),
        "paraview-vtu",
        vtu.as_bytes(),
        own.clone(),
    )?);

    let reference = ForceReference {
        density: None,
        speed: m.conditions.speed,
        area: m.reference.area_m2,
        length: m.reference.length_m,
        centre: Vec3::new(m.reference.centre_m[0], m.reference.centre_m[1], 0.0),
        ..ForceReference::default()
    };
    if !m.bodies.is_empty() {
        let mut report = post
            .forces(&time, &m.bodies, &reference)
            .map_err(|e| e.to_string())?;
        report.case = format!("{} / {}", m.name, run.id);
        report.label = format!("{} on {}", run.label, m.bodies.join(", "));
        out.push(register(
            dir,
            &format!("{base}/forces.json"),
            "force-report",
            report.json().as_bytes(),
            own.clone(),
        )?);
    }

    let residuals = std::fs::read(case.join("vortia-residuals.csv")).unwrap_or_default();
    if !residuals.is_empty() {
        out.push(register(
            dir,
            &format!("{base}/residuals.csv"),
            "residuals",
            &residuals,
            own.clone(),
        )?);
        out.push(register(
            dir,
            &format!("{base}/residuals.svg"),
            "plot-bw",
            residual_chart(&[(run, history_of(&case))], &run.label)
                .svg()
                .as_bytes(),
            own,
        )?);
    }
    Ok(out)
}

fn history_of(case: &Path) -> Vec<(u64, String, f64)> {
    let text = std::fs::read_to_string(case.join("vortia-residuals.csv")).unwrap_or_default();
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let mut p = l.split(',');
            Some((
                p.next()?.parse().ok()?,
                p.next()?.to_owned(),
                p.next()?.parse().ok()?,
            ))
        })
        .collect()
}

fn residual_chart(runs: &[(&Run, Vec<(u64, String, f64)>)], title: &str) -> Chart {
    let mut series = Vec::new();
    for (run, history) in runs {
        let mut names: Vec<&str> = history.iter().map(|h| h.1.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        // Components of U are drawn as one line: the larger of Ux and Uy.
        let groups: Vec<(String, Vec<&str>)> = {
            let mut g: Vec<(String, Vec<&str>)> = Vec::new();
            for n in names {
                let key = if n.starts_with('U') && n.len() == 2 {
                    "U".to_owned()
                } else {
                    n.to_owned()
                };
                match g.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, v)) => v.push(n),
                    None => g.push((key, vec![n])),
                }
            }
            g
        };
        for (g, (key, members)) in groups.iter().enumerate() {
            let mut by_it: BTreeMap<u64, f64> = BTreeMap::new();
            for (it, field, v) in history {
                if members.contains(&field.as_str()) {
                    let e = by_it.entry(*it).or_insert(0.0);
                    *e = e.max(*v);
                }
            }
            let (dash, marker) = STYLES
                .get(g % STYLES.len())
                .copied()
                .unwrap_or(("", crate::plot::Marker::None));
            series.push(Series {
                label: if runs.len() > 1 {
                    format!("{key} ({})", run.id)
                } else {
                    key.clone()
                },
                points: by_it.into_iter().map(|(i, v)| (i as f64, v)).collect(),
                dash,
                marker,
            });
        }
    }
    Chart {
        title: title.to_owned(),
        x_label: "iteration".into(),
        y_label: "initial residual".into(),
        log_y: true,
        series,
    }
}

/// Table of the runs' numbers and how they differ.
fn comparison(m: &Manifest) -> (String, serde_json::Value) {
    let runs: Vec<&Run> = m
        .runs
        .iter()
        .filter(|r| r.state == "current" && !r.metrics.is_empty())
        .collect();
    let mut keys: Vec<&String> = runs.iter().flat_map(|r| r.metrics.keys()).collect();
    keys.sort();
    keys.dedup();
    let coarse = runs.iter().find(|r| r.id == "rans-coarse");
    let fine = runs.iter().find(|r| r.id == "rans-fine");
    let potential = runs.iter().find(|r| r.id == "potential");
    let change = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => {
            let scale = a.abs().max(b.abs());
            if scale < 1e-12 {
                String::new()
            } else {
                format!("{:.3}", (b - a) / a.abs().max(1e-300) * 100.0)
            }
        }
        _ => String::new(),
    };
    let mut csv = String::from("quantity");
    for r in &runs {
        csv.push_str(&format!(",{}", r.id));
    }
    csv.push_str(",fine_vs_coarse_percent,rans_fine_vs_potential_percent\n");
    let mut table = serde_json::Map::new();
    for k in keys {
        csv.push_str(k);
        let mut row = serde_json::Map::new();
        for r in &runs {
            match r.metrics.get(k) {
                Some(v) => {
                    csv.push_str(&format!(",{}", f(*v)));
                    row.insert(r.id.clone(), serde_json::json!(v));
                }
                None => csv.push(','),
            }
        }
        let g = |r: Option<&&Run>| r.and_then(|r| r.metrics.get(k).copied());
        csv.push_str(&format!(
            ",{},{}\n",
            change(g(coarse), g(fine)),
            change(g(fine), g(potential))
        ));
        table.insert(k.clone(), serde_json::Value::Object(row));
    }
    let mut models = Vec::new();
    for r in &m.runs {
        models.push(serde_json::json!({
            "run": r.id, "model": r.model, "label": r.label, "application": r.application,
            "state": r.state, "cell_size_mm": r.cell_size_mm,
            "cells": r.case.as_ref().map(|c| c.quality.cells),
            "termination": r.execution.as_ref().map(|e| e.termination.clone()),
            "termination_detail": r.execution.as_ref().map(|e| e.detail.clone()),
            "stale_reasons": r.stale_reasons,
        }));
    }
    let json = serde_json::json!({
        "study": m.name,
        "conditions": m.conditions,
        "common": {
            "geometry_sha256": m.geometry.sha256,
            "sections_m": m.sections_m,
            "bodies": m.bodies,
            "reference": m.reference,
        },
        "runs": models,
        "quantities": table,
        "notes": [
            "fine_vs_coarse_percent is (fine - coarse) / |coarse| * 100: how much a quantity moves when the viscous mesh is refined; two meshes give a change, not a discretisation error estimate.",
            "rans_fine_vs_potential_percent compares two different physical models: the difference is the effect of viscosity and turbulence, not an error of either.",
            "p is kinematic pressure (m2/s2): multiply by the density for pascals."
        ],
    });
    (csv, json)
}

fn profile_chart(
    runs: &[&Run],
    dir: &Path,
    m: &Manifest,
    x: f64,
    col: usize,
    y_label: &str,
) -> R<Chart> {
    let mut series = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        let case = dir.join(&run.case.as_ref().ok_or("no case")?.dir);
        let post = Post::open(&case).map_err(|e| e.to_string())?;
        let time = post.latest_time().map_err(|e| e.to_string())?;
        let rows = profile_rows(&post, &time, m)?;
        let (dash, marker) = STYLES
            .get(i % STYLES.len())
            .copied()
            .unwrap_or(("", crate::plot::Marker::None));
        series.push(Series {
            label: run.id.clone(),
            points: rows
                .iter()
                .filter(|r| (r[0] - x).abs() < 1e-12)
                .map(|r| (r.get(col).copied().unwrap_or(f64::NAN), r[1]))
                .collect(),
            dash,
            marker,
        });
    }
    Ok(Chart {
        title: format!("Profile at x = {x:.3} m"),
        x_label: y_label.to_owned(),
        y_label: "y (m)".into(),
        log_y: false,
        series,
    })
}

fn export_study(dir: &Path, m: &Manifest) -> R<Vec<Export>> {
    let runs: Vec<&Run> = m
        .runs
        .iter()
        .filter(|r| r.state == "current" && r.execution.is_some())
        .collect();
    let digests: BTreeMap<String, String> =
        runs.iter().map(|r| (r.id.clone(), digest_of(r))).collect();
    let tag = short(&sha256_hex(
        digests
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(";")
            .as_bytes(),
    ))
    .to_owned();
    let base = format!("exports/study/{tag}");
    let mut out = Vec::new();
    let (csv, json) = comparison(m);
    out.push(register(
        dir,
        &format!("{base}/comparison.csv"),
        "comparison",
        csv.as_bytes(),
        digests.clone(),
    )?);
    out.push(register(
        dir,
        &format!("{base}/comparison.json"),
        "comparison",
        serde_json::to_string_pretty(&json)
            .map_err(|e| e.to_string())?
            .as_bytes(),
        digests.clone(),
    )?);
    let mut models = String::from("run,model,application,state,cells,termination,detail\n");
    for r in &m.runs {
        models.push_str(&format!(
            "{},\"{}\",{},{},{},{},\"{}\"\n",
            r.id,
            r.label,
            r.application,
            r.state,
            r.case.as_ref().map_or(0, |c| c.quality.cells),
            r.execution.as_ref().map_or("", |e| e.termination.as_str()),
            r.execution
                .as_ref()
                .map_or("", |e| e.detail.as_str())
                .replace('"', "'")
        ));
    }
    out.push(register(
        dir,
        &format!("{base}/models.csv"),
        "models",
        models.as_bytes(),
        digests.clone(),
    )?);
    for &x in &m.sections_m {
        for (col, name, label) in [
            (2usize, "p", "kinematic pressure p (m²/s²)"),
            (3, "ux", "velocity Ux (m/s)"),
        ] {
            let chart = profile_chart(&runs, dir, m, x, col, label)?;
            out.push(register(
                dir,
                &format!("{base}/profile_{name}_{}.svg", section_name(x)),
                "plot-bw",
                chart.svg().as_bytes(),
                digests.clone(),
            )?);
        }
    }
    let histories: Vec<(&Run, Vec<(u64, String, f64)>)> = runs
        .iter()
        .filter(|r| r.model != "potential")
        .filter_map(|r| r.case.as_ref().map(|c| (*r, history_of(&dir.join(&c.dir)))))
        .collect();
    out.push(register(
        dir,
        &format!("{base}/residuals.svg"),
        "plot-bw",
        residual_chart(&histories, "Residual history of the viscous runs")
            .svg()
            .as_bytes(),
        digests,
    )?);
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Commands.

fn setting(arg: &str) -> R<(&str, &str)> {
    arg.split_once('=')
        .ok_or_else(|| format!("'{arg}' is not NAME=VALUE"))
}

fn number(name: &str, value: &str) -> R<f64> {
    value
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("'{value}' in {name}= is not a number"))
}

fn positive(name: &str, value: &str) -> R<f64> {
    let v = number(name, value)?;
    if v > 0.0 {
        Ok(v)
    } else {
        Err(format!("{name} must be positive, not {value}"))
    }
}

fn apply_setting(m: &mut Manifest, name: &str, value: &str) -> R<()> {
    match name {
        "speed" => m.conditions.speed = positive(name, value)?,
        "viscosity" => m.conditions.viscosity = positive(name, value)?,
        "intensity" => m.conditions.intensity = positive(name, value)?,
        "thickness" => m.conditions.thickness_mm = positive(name, value)?,
        "max-iterations" => m.conditions.max_iterations = positive(name, value)?.round() as u64,
        "cell-size" => m.mesh.cell_size_mm = positive(name, value)?,
        "far-cell-size" => m.mesh.far_cell_size_mm = positive(name, value)?,
        "refine" => {
            let r = positive(name, value)?;
            if r >= 1.0 {
                return Err("refine must be under 1: the fine mesh's cells are smaller".into());
            }
            m.mesh.refine = r;
        }
        "sections" => {
            let xs: R<Vec<f64>> = value.split(',').map(|s| number(name, s.trim())).collect();
            m.sections_m = xs?;
        }
        "bodies" => m.bodies = value.split(',').map(|s| s.trim().to_owned()).collect(),
        _ => {
            return Err(format!(
                "unknown setting '{name}' (speed, viscosity, intensity, thickness, max-iterations, cell-size, far-cell-size, refine, sections, bodies)"
            ));
        }
    }
    Ok(())
}

/// The cell sizes of the runs follow the mesh settings.
fn sync_runs(m: &mut Manifest) {
    for run in &mut m.runs {
        let factor = if run.id == "rans-fine" {
            m.mesh.refine
        } else {
            1.0
        };
        run.cell_size_mm = m.mesh.cell_size_mm * factor;
        run.far_cell_size_mm = m.mesh.far_cell_size_mm * factor;
    }
}

fn new_run(id: &str, model: DrawnModel, application: &str) -> Run {
    Run {
        id: id.into(),
        model: model.word().into(),
        label: model.label().into(),
        application: application.into(),
        cell_size_mm: 0.0,
        far_cell_size_mm: 0.0,
        state: "planned".into(),
        stale_reasons: Vec::new(),
        case: None,
        execution: None,
        metrics: BTreeMap::new(),
        exports: Vec::new(),
        history: Vec::new(),
    }
}

fn describe_geometry(
    imported: &Imported,
    scale: f64,
    file: &Path,
) -> R<(GeometryRecord, Vec<String>)> {
    let (lo, hi) = imported
        .drawing
        .bounds()
        .ok_or("the drawing has no extent")?;
    let bounds = [lo.0, lo.1, hi.0, hi.1];
    let patches = roles(&imported.drawing);
    let mut report = Vec::new();
    report.push(format!(
        "drawing: {:.1} x {:.1} mm ({:.3} x {:.3} m), lower corner ({:.1}, {:.1}) mm",
        hi.0 - lo.0,
        hi.1 - lo.1,
        (hi.0 - lo.0) / 1000.0,
        (hi.1 - lo.1) / 1000.0,
        lo.0,
        lo.1
    ));
    for n in &imported.drawing.notes {
        report.push(format!("note: {n}"));
    }
    for w in scale_warnings(bounds) {
        report.push(format!("WARNING: {w}"));
    }
    for p in &patches {
        report.push(format!(
            "layer '{}': {} ({} piece(s))",
            p.name, p.role, p.edges
        ));
    }
    for need in ["inlet", "outlet"] {
        if !patches.iter().any(|p| p.role == need) {
            return Err(format!(
                "the drawing has no layer named '{need}': name the layers of the tunnel's edges inlet, outlet, symmetry (a symmetry plane) or anything else for a wall. Layers found: {}",
                if patches.is_empty() {
                    "none".into()
                } else {
                    patches
                        .iter()
                        .map(|p| p.name.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ));
        }
    }
    Ok((
        GeometryRecord {
            file: String::new(),
            sha256: file_sha(file)?,
            scale,
            notes: imported.drawing.notes.clone(),
            bounds_mm: bounds,
            patches,
        },
        report,
    ))
}

fn default_bodies(g: &GeometryRecord) -> Vec<String> {
    let bodies: Vec<String> = g
        .patches
        .iter()
        .filter(|p| p.role == "wall" && p.name != "wall" && p.name != "0")
        .map(|p| p.name.clone())
        .collect();
    if bodies.is_empty() {
        g.patches
            .iter()
            .filter(|p| p.role == "wall")
            .map(|p| p.name.clone())
            .collect()
    } else {
        bodies
    }
}

fn reference_and_sections(
    imported: &Imported,
    g: &GeometryRecord,
    bodies: &[String],
    thickness_mm: f64,
) -> (Reference, Vec<f64>) {
    let (lo, hi) = (
        [g.bounds_mm[0], g.bounds_mm[1]],
        [g.bounds_mm[2], g.bounds_mm[3]],
    );
    let length = hi[0] - lo[0];
    match extent(&points_of(&imported.drawing, bodies)) {
        Some((blo, bhi)) => {
            let ext_x = (bhi[0] - blo[0]).max(1e-9);
            let height = (bhi[1] - blo[1]).max(1e-9);
            let cx = 0.5 * (blo[0] + bhi[0]);
            let clamp = |x: f64| x.clamp(lo[0] + 0.02 * length, hi[0] - 0.02 * length);
            let sections = [blo[0] - ext_x, cx, bhi[0] + ext_x, bhi[0] + 3.0 * ext_x]
                .iter()
                .map(|x| (clamp(*x) * 1e-3 * 1e6).round() / 1e6)
                .collect();
            (
                Reference {
                    length_m: height * 1e-3,
                    area_m2: height * 1e-3 * thickness_mm * 1e-3,
                    centre_m: [cx * 1e-3, 0.5 * (blo[1] + bhi[1]) * 1e-3],
                },
                sections,
            )
        }
        None => (
            Reference {
                length_m: (hi[1] - lo[1]) * 1e-3,
                area_m2: (hi[1] - lo[1]) * 1e-3 * thickness_mm * 1e-3,
                centre_m: [0.0, 0.0],
            },
            [0.25, 0.5, 0.75]
                .iter()
                .map(|f| ((lo[0] + f * length) * 1e-3 * 1e6).round() / 1e6)
                .collect(),
        ),
    }
}

fn init(args: &[&str]) -> R<String> {
    let [dir, file, settings @ ..] = args else {
        return Err("study init needs a folder and a DXF file: study init DIR FILE.dxf [scale=F] [speed=F] [viscosity=F] [cell-size=MM] [refine=F] ...".into());
    };
    let dir = Path::new(dir);
    let file = Path::new(file);
    if dir.exists()
        && std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err(format!(
            "'{}' already exists and is not empty",
            dir.display()
        ));
    }
    if !file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dxf"))
    {
        return Err(format!(
            "'{}' is not a .dxf file; a study starts from a DXF drawing",
            file.display()
        ));
    }
    let mut scale = 1.0;
    let mut rest: Vec<(&str, &str)> = Vec::new();
    for s in settings {
        let (k, v) = setting(s)?;
        if k == "scale" {
            scale = positive(k, v)?;
        } else {
            rest.push((k, v));
        }
    }
    let imported = import(file, scale)?;
    let (mut geometry, report) = describe_geometry(&imported, scale, file)?;
    let name = file
        .file_stem()
        .map_or_else(|| "study".into(), |s| s.to_string_lossy().into_owned());
    let size = (geometry.bounds_mm[2] - geometry.bounds_mm[0])
        .max(geometry.bounds_mm[3] - geometry.bounds_mm[1]);
    // Air at ambient temperature, as in the tunnel: 20 °C, ν = 1.516e-5 m²/s, a = 343 m/s.
    let speed = 20.0;
    let mut m = Manifest {
        schema: SCHEMA.into(),
        name: name.clone(),
        vortia_version: env!("CARGO_PKG_VERSION").into(),
        geometry: GeometryRecord {
            file: format!("geometry/{}.dxf", name),
            ..geometry.clone()
        },
        conditions: Conditions {
            fluid: "air at 20 C and 101325 Pa, incompressible (Mach number below 0.3)".into(),
            speed,
            viscosity: 1.516e-5,
            intensity: 0.01,
            thickness_mm: 10.0,
            mach: 0.0,
            max_iterations: 3000,
        },
        mesh: MeshSettings {
            cell_size_mm: (size / 200.0).max(1e-3),
            far_cell_size_mm: 0.0,
            refine: 0.5,
        },
        sections_m: Vec::new(),
        bodies: default_bodies(&geometry),
        reference: Reference {
            length_m: 1.0,
            area_m2: 1.0,
            centre_m: [0.0, 0.0],
        },
        runs: vec![
            new_run("potential", DrawnModel::Potential, "potentialFoam"),
            new_run("rans-coarse", DrawnModel::KOmegaSst, "simpleFoam"),
            new_run("rans-fine", DrawnModel::KOmegaSst, "simpleFoam"),
        ],
        study_exports: Vec::new(),
    };
    m.mesh.far_cell_size_mm = 4.0 * m.mesh.cell_size_mm;
    let mut user_sections = false;
    for (k, v) in &rest {
        user_sections |= *k == "sections";
        apply_setting(&mut m, k, v)?;
    }
    m.conditions.mach = m.conditions.speed / 343.0;
    if m.conditions.mach >= 0.3 {
        return Err(format!(
            "the inlet speed is Mach {:.2}: the incompressible models do not apply above about Mach 0.3 (about 100 m/s in air at 20 C)",
            m.conditions.mach
        ));
    }
    let (reference, sections) =
        reference_and_sections(&imported, &geometry, &m.bodies, m.conditions.thickness_mm);
    m.reference = reference;
    if !user_sections {
        m.sections_m = sections;
    }
    sync_runs(&mut m);
    geometry.file = m.geometry.file.clone();

    std::fs::create_dir_all(dir.join("geometry")).map_err(|e| e.to_string())?;
    std::fs::copy(file, dir.join(&m.geometry.file))
        .map_err(|e| format!("cannot copy the DXF: {e}"))?;
    let mut lines = report;
    for id in ["potential", "rans-coarse", "rans-fine"] {
        let run = m.runs.iter().find(|r| r.id == id).cloned().ok_or("run")?;
        let record = build_case(dir, &m, &run)?;
        lines.push(quality_line(id, &record.quality));
        if !record.quality.ok {
            lines.push(format!(
                "WARNING: the mesh of {id} fails checks: {}",
                record.quality.failed_checks.join("; ")
            ));
        }
        if let Some(r) = m.runs.iter_mut().find(|r| r.id == id) {
            r.case = Some(record);
            r.state = "meshed".into();
        }
    }
    write_manifest(dir, &m)?;
    lines.push(format!(
        "study '{}' written to {}; run it with `vortia study run {}`",
        m.name,
        dir.display(),
        dir.display()
    ));
    Ok(lines.join("\n") + "\n")
}

fn status_text(dir: &Path, m: &Manifest) -> String {
    let mut s = format!(
        "Study '{}' (vortia {}), geometry {} sha256 {}\nConditions: {}; U = {} m/s, nu = {} m2/s, Mach {:.3}\nSections (m): {}   Body patches: {}\n",
        m.name,
        m.vortia_version,
        m.geometry.file,
        short(&m.geometry.sha256),
        m.conditions.fluid,
        m.conditions.speed,
        m.conditions.viscosity,
        m.conditions.mach,
        m.sections_m
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(", "),
        m.bodies.join(", ")
    );
    for r in &m.runs {
        s.push_str(&format!(
            "\n{} [{}]  {}\n    solver {}, cell size {} mm",
            r.id,
            r.state.to_uppercase(),
            r.label,
            r.application,
            r.cell_size_mm
        ));
        if let Some(c) = &r.case {
            s.push_str(&format!(
                ", {} cells\n    mesh: {}",
                c.quality.cells,
                quality_line(&r.id, &c.quality)
                    .split_once(": ")
                    .map_or("", |x| x.1)
            ));
        }
        if let Some(e) = &r.execution {
            s.push_str(&format!(
                "\n    ended: {} - {}\n    mass imbalance {:.2e} %, {} iteration(s), {:.1} s",
                e.termination, e.detail, e.mass_imbalance_percent, e.iterations, e.seconds
            ));
            if !e.stability.is_empty() {
                s.push_str(&format!(
                    "\n    stability over the last write interval: {}",
                    e.stability
                        .iter()
                        .map(|(k, v)| format!("{k} {:+.2e}", v))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        for reason in &r.stale_reasons {
            s.push_str(&format!("\n    STALE: {reason}"));
        }
        for (key, label) in [
            ("cd", "Cd"),
            ("cl", "Cl"),
            ("u_max_m_s", "Umax"),
            ("cp_min_on_body", "Cp min"),
        ] {
            if let Some(v) = r.metrics.get(key) {
                s.push_str(&format!("\n    {label} {v:.5}"));
            }
        }
        if !r.history.is_empty() {
            s.push_str(&format!(
                "\n    history: {} earlier version(s) kept in archive/",
                r.history.len()
            ));
        }
        for x in &r.exports {
            let outdated =
                r.state == "stale" || x.runs.get(&r.id).is_some_and(|d| *d != digest_of(r));
            s.push_str(&format!(
                "\n    export {} {}{}",
                x.path,
                short(&x.sha256),
                if outdated { "  (OUTDATED)" } else { "" }
            ));
        }
    }
    if !m.study_exports.is_empty() {
        s.push_str("\n\nStudy exports:");
        for x in &m.study_exports {
            let outdated = x.runs.iter().any(|(id, d)| {
                m.runs
                    .iter()
                    .find(|r| &r.id == id)
                    .is_none_or(|r| r.state != "current" || digest_of(r) != *d)
            });
            s.push_str(&format!(
                "\n    {} {}{}",
                x.path,
                short(&x.sha256),
                if outdated { "  (OUTDATED)" } else { "" }
            ));
        }
    }
    let _ = dir;
    s.push('\n');
    s
}

fn load_refreshed(dir: &Path) -> R<Manifest> {
    let mut m = read_manifest(dir)?;
    if refresh(dir, &mut m) {
        write_manifest(dir, &m)?;
    }
    Ok(m)
}

fn run_cmd(args: &[&str]) -> R<String> {
    let [dir, ids @ ..] = args else {
        return Err("study run needs a study folder: study run DIR [RUN...]".into());
    };
    let dir = Path::new(dir);
    let mut m = load_refreshed(dir)?;
    let wanted: Vec<String> = if ids.is_empty() {
        m.runs
            .iter()
            .filter(|r| r.state != "current")
            .map(|r| r.id.clone())
            .collect()
    } else {
        ids.iter().map(|s| (*s).to_owned()).collect()
    };
    if wanted.is_empty() {
        return Ok("every run is current; name a run to make it again\n".into());
    }
    let mut out = String::new();
    for id in &wanted {
        let mut log = |l: &str| {
            let _ = write!(out, "{l}");
        };
        let _ = writeln!(std::io::stderr(), "running {id} ...");
        run_one(dir, &mut m, id, &mut log)?;
        write_manifest(dir, &m)?;
        let r = m.runs.iter().find(|r| &r.id == id).ok_or("run")?;
        let e = r.execution.as_ref().ok_or("no execution")?;
        let _ = writeln!(
            out,
            "{id}: {} - {} ({:.1} s)",
            e.termination, e.detail, e.seconds
        );
    }
    Ok(out)
}

fn export_cmd(args: &[&str]) -> R<String> {
    let [dir] = args else {
        return Err("study export needs a study folder".into());
    };
    let dir = Path::new(dir);
    let mut m = load_refreshed(dir)?;
    let mut out = String::new();
    let ids: Vec<String> = m.runs.iter().map(|r| r.id.clone()).collect();
    for id in &ids {
        let Some(run) = m.runs.iter().find(|r| &r.id == id).cloned() else {
            continue;
        };
        if run.execution.is_none() {
            out.push_str(&format!("{id}: not run yet, nothing to export\n"));
            continue;
        }
        if run.state == "stale" {
            out.push_str(&format!(
                "{id}: STALE ({}); its earlier exports stay as they are, run it again to export\n",
                run.stale_reasons.join("; ")
            ));
            continue;
        }
        if run.state != "current" {
            out.push_str(&format!("{id}: {} - not exported\n", run.state));
            continue;
        }
        let exports = export_run(dir, &m, &run)?;
        for x in &exports {
            out.push_str(&format!("{id}: wrote {} ({})\n", x.path, short(&x.sha256)));
        }
        if let Some(r) = m.runs.iter_mut().find(|r| &r.id == id) {
            // Exports of an older digest stay listed: they keep their provenance.
            for x in exports {
                r.exports.retain(|old| old.path != x.path);
                r.exports.push(x);
            }
        }
    }
    let current = m
        .runs
        .iter()
        .filter(|r| r.state == "current" && r.execution.is_some())
        .count();
    if current == 0 {
        out.push_str("no run is current, so there is no comparison to export\n");
        write_manifest(dir, &m)?;
        return Ok(out);
    }
    let study = export_study(dir, &m)?;
    for x in &study {
        out.push_str(&format!("study: wrote {} ({})\n", x.path, short(&x.sha256)));
    }
    for x in study {
        m.study_exports.retain(|old| old.path != x.path);
        m.study_exports.push(x);
    }
    write_manifest(dir, &m)?;
    Ok(out)
}

fn verify_cmd(args: &[&str]) -> R<(String, bool)> {
    let [dir] = args else {
        return Err("study verify needs a study folder".into());
    };
    let dir = Path::new(dir);
    let m = load_refreshed(dir)?;
    let mut out = String::new();
    let mut ok = true;
    for r in &m.runs {
        let Some(c) = &r.case else {
            out.push_str(&format!("{}: no case\n", r.id));
            ok = false;
            continue;
        };
        let case = dir.join(&c.dir);
        let mesh = tree_sha(&case, &["constant/polyMesh"]).unwrap_or_default();
        let mesh_ok = mesh == c.mesh_sha256;
        let (results_ok, opens) = match &r.execution {
            Some(e) => (
                results_sha(&case).ok().as_deref() == Some(e.results_sha256.as_str()),
                Post::open(&case).is_ok_and(|p| p.latest_time().is_ok()),
            ),
            None => (true, true),
        };
        out.push_str(&format!(
            "{}: mesh {}, results {}, readable {}, state {}\n",
            r.id,
            if mesh_ok { "matches" } else { "DIFFERS" },
            if r.execution.is_none() {
                "none"
            } else if results_ok {
                "match"
            } else {
                "DIFFER"
            },
            if opens { "yes" } else { "NO" },
            r.state
        ));
        ok &= mesh_ok && results_ok && opens;
        for x in &r.exports {
            let same = file_sha(&dir.join(&x.path)).is_ok_and(|s| s == x.sha256);
            out.push_str(&format!(
                "    {} {}\n",
                x.path,
                if same { "ok" } else { "MISSING OR CHANGED" }
            ));
            ok &= same;
        }
    }
    for x in &m.study_exports {
        let same = file_sha(&dir.join(&x.path)).is_ok_and(|s| s == x.sha256);
        out.push_str(&format!(
            "study: {} {}\n",
            x.path,
            if same { "ok" } else { "MISSING OR CHANGED" }
        ));
        ok &= same;
    }
    out.push_str(if ok {
        "Study verified: everything recorded can be recovered.\n"
    } else {
        "Study NOT verified.\n"
    });
    Ok((out, ok))
}

fn set_cmd(args: &[&str]) -> R<String> {
    let [dir, settings @ ..] = args else {
        return Err("study set needs a folder and NAME=VALUE settings".into());
    };
    if settings.is_empty() {
        return Err("study set needs at least one NAME=VALUE".into());
    }
    let dir = Path::new(dir);
    let mut m = read_manifest(dir)?;
    for s in settings {
        let (k, v) = setting(s)?;
        apply_setting(&mut m, k, v)?;
    }
    m.conditions.mach = m.conditions.speed / 343.0;
    if m.conditions.mach >= 0.3 {
        return Err("that speed is above Mach 0.3, outside the incompressible models".into());
    }
    sync_runs(&mut m);
    refresh(dir, &mut m);
    write_manifest(dir, &m)?;
    Ok(status_text(dir, &m))
}

/// Replaces the study's DXF. The old file is kept under `geometry/previous/`.
fn geometry_cmd(args: &[&str]) -> R<String> {
    let [dir, file, settings @ ..] = args else {
        return Err(
            "study geometry needs a folder and a DXF: study geometry DIR FILE.dxf [scale=F]".into(),
        );
    };
    let dir = Path::new(dir);
    let mut m = read_manifest(dir)?;
    let mut scale = m.geometry.scale;
    for s in settings {
        let (k, v) = setting(s)?;
        if k == "scale" {
            scale = positive(k, v)?;
        } else {
            return Err(format!("study geometry takes only scale=, not '{k}'"));
        }
    }
    let imported = import(Path::new(file), scale)?;
    let (mut g, report) = describe_geometry(&imported, scale, Path::new(file))?;
    let old = dir.join(&m.geometry.file);
    let keep = format!(
        "geometry/previous/{}-{}.dxf",
        short(&m.geometry.sha256),
        m.name
    );
    if old.is_file() && file_sha(&old).is_ok_and(|s| s == m.geometry.sha256) {
        std::fs::create_dir_all(dir.join("geometry/previous")).map_err(|e| e.to_string())?;
        std::fs::copy(&old, dir.join(&keep)).map_err(|e| e.to_string())?;
    }
    std::fs::copy(file, &old).map_err(|e| format!("cannot copy the DXF: {e}"))?;
    g.file = m.geometry.file.clone();
    m.geometry = g.clone();
    m.bodies = default_bodies(&g);
    let (reference, sections) =
        reference_and_sections(&imported, &g, &m.bodies, m.conditions.thickness_mm);
    m.reference = reference;
    m.sections_m = sections;
    refresh(dir, &mut m);
    write_manifest(dir, &m)?;
    Ok(format!("{}\n{}", report.join("\n"), status_text(dir, &m)))
}

const USAGE: &str = "usage: vortia study init DIR FILE.dxf [scale=F] [speed=F] [viscosity=F] [intensity=F] [thickness=MM]\n\
             [cell-size=MM] [far-cell-size=MM] [refine=F] [max-iterations=N] [sections=X,X,..] [bodies=LAYER,..]\n\
       vortia study run DIR [RUN...]\n\
       vortia study status DIR\n\
       vortia study export DIR\n\
       vortia study verify DIR\n\
       vortia study set DIR NAME=VALUE...\n\
       vortia study geometry DIR FILE.dxf [scale=F]";

/// `vortia study ...`.
pub fn run(args: &[&str]) -> ExitCode {
    let result: R<(String, bool)> = match args {
        ["init", rest @ ..] => init(rest).map(|s| (s, true)),
        ["run", rest @ ..] => run_cmd(rest).map(|s| (s, true)),
        ["status", dir] => {
            load_refreshed(Path::new(dir)).map(|m| (status_text(Path::new(dir), &m), true))
        }
        ["export", rest @ ..] => export_cmd(rest).map(|s| (s, true)),
        ["verify", rest @ ..] => verify_cmd(rest),
        ["set", rest @ ..] => set_cmd(rest).map(|s| (s, true)),
        ["geometry", rest @ ..] => geometry_cmd(rest).map(|s| (s, true)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok((text, ok)) => {
            let _ = write!(std::io::stdout(), "{text}");
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("vortia: {e}");
            ExitCode::FAILURE
        }
    }
}
