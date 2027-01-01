//! What a run records as it goes, from the `functions` of `controlDict`:
//! `forces`, `forceCoeffs`, `probes` and `fieldAverage`, with OpenFOAM's
//! entries and files (`postProcessing/<name>/<start time>/…`).
//!
//! The force on a wall is the one `vortia forces` works out from a written
//! time: `Σ p S_f` and the wall's shear stress. Entries of a kind the engine
//! does not have are named in the log and left out, as they do not change
//! the flow.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use vortia_core::Vec3;
use vortia_fields::{
    Data, Field, FieldValue, PatchField, ScalarField, SymmTensorField, VectorField,
};
use vortia_foamfile::{Dictionary, FoamFile, Value};
use vortia_fv::{Boundary, FvGeometry, VectorBoundary};
use vortia_mesh::{PatchKind, PolyMesh};

use crate::case::{Case, key_matches};
use crate::error::{Result, SolverError};
use crate::frames::Frames;
use crate::heat::Heat;
use crate::ico::switch;
use crate::mean_flow::MeanFlow;

/// The most points all the probes of a case may have.
const MAX_PROBES: usize = 10_000;

/// The flow at the end of a step.
pub(crate) struct Snapshot<'a> {
    pub(crate) mesh: &'a PolyMesh,
    pub(crate) fv: &'a FvGeometry,
    pub(crate) u: &'a [Vec3],
    pub(crate) p: &'a [f64],
    pub(crate) u_bc: &'a VectorBoundary,
    pub(crate) p_bc: &'a Boundary,
    /// Whether the density is solved: the pressure and the viscosity are then a pressure and a
    /// dynamic viscosity, and otherwise both are over the density.
    pub(crate) compressible: bool,
    /// The viscosity on every boundary face, `None` on empty ones.
    pub(crate) nu_boundary: &'a [Option<f64>],
    /// The temperature, in the cells and on every boundary face, when it is solved.
    pub(crate) t: Option<(&'a [f64], &'a [Option<f64>])>,
    /// The numbers of a periodic flow, by the name its averages keep them under.
    pub(crate) numbers: &'a [(&'static str, f64)],
    /// The zones that turn, if any.
    pub(crate) frames: Option<&'a Frames>,
}

/// The numbers a [`Snapshot`] of a periodic flow gives.
pub(crate) fn periodic_numbers(
    force: Option<&MeanFlow>,
    heat: Option<&Heat>,
) -> Vec<(&'static str, f64)> {
    let force = force.map(|f| (GRADIENT, f.force()));
    let bulk = heat.and_then(Heat::bulk).map(|t| (BULK, t));
    force.into_iter().chain(bulk).collect()
}

/// When a monitor records.
#[derive(Debug, Clone, Copy, PartialEq)]
enum When {
    Steps(u64),
    /// Every so much simulated time.
    Interval(f64),
}

/// A time series on disk.
#[derive(Debug)]
struct Series {
    path: PathBuf,
    text: String,
}

impl Series {
    /// Starts `file` over: a run from the same time replaces its records.
    fn new(dir: &Path, file: &str, header: &str) -> Result<Self> {
        std::fs::create_dir_all(dir)
            .map_err(|e| SolverError::Setup(format!("cannot create {}: {e}", dir.display())))?;
        let path = dir.join(file);
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            return Err(SolverError::Setup(format!(
                "{} is a link; the records are not written through it",
                path.display()
            )));
        }
        std::fs::write(&path, header)
            .map_err(|e| SolverError::Setup(format!("cannot write {}: {e}", path.display())))?;
        Ok(Self {
            path,
            text: String::new(),
        })
    }

    fn line(&mut self, time: f64, values: &str) -> Result<()> {
        let _ = writeln!(self.text, "{time:e}\t{values}");
        // A run that is stopped loses at most this much.
        if self.text.len() > 16 * 1024 {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        use std::io::Write as _;
        if self.text.is_empty() {
            return Ok(());
        }
        std::fs::OpenOptions::new()
            .append(true)
            .open(&self.path)
            .and_then(|mut f| f.write_all(self.text.as_bytes()))
            .map_err(|e| {
                SolverError::Setup(format!("cannot write {}: {e}", self.path.display()))
            })?;
        self.text.clear();
        Ok(())
    }
}

/// What the coefficients are made of.
#[derive(Debug)]
struct Coefficients {
    drag: Vec3,
    lift: Vec3,
    side: Vec3,
    pitch: Vec3,
    speed: f64,
    length: f64,
    area: f64,
}

#[derive(Debug)]
struct Forces {
    patches: Vec<usize>,
    density: f64,
    centre: Vec3,
    coefficients: Option<Coefficients>,
    /// The drag, lift and moment coefficients last recorded.
    last: Option<[f64; 3]>,
    /// The coefficients, or the force and then the moment.
    out: Vec<Series>,
}

#[derive(Debug)]
struct Probes {
    points: Vec<Vec3>,
    cells: Vec<Option<usize>>,
    u: Option<Series>,
    p: Option<Series>,
}

#[derive(Debug, Default)]
struct Average {
    u: Option<Vec<Vec3>>,
    p: Option<Vec<f64>>,
    /// `⟨u'u'⟩` as `xx xy xz yy yz zz`, and `⟨p'²⟩`.
    uu: Option<Vec<[f64; 6]>>,
    pp: Option<Vec<f64>>,
    /// `⟨T⟩` in the cells and on the boundary faces.
    t: Option<(Vec<f64>, Vec<Option<f64>>)>,
    /// The means of [`Snapshot::numbers`].
    numbers: Vec<(&'static str, f64)>,
    /// The time averaged over so far.
    total: f64,
}

#[derive(Debug)]
enum Kind {
    Forces(Forces),
    Probes(Probes),
    Average(Average),
}

#[derive(Debug)]
struct Monitor {
    name: String,
    when: When,
    /// Nothing is recorded before this time.
    from: f64,
    recorded: f64,
    kind: Kind,
}

/// Every monitor of a run.
#[derive(Debug, Default)]
pub(crate) struct Monitors {
    all: Vec<Monitor>,
    steps: u64,
}

fn bad(name: &str, what: impl std::fmt::Display) -> SolverError {
    SolverError::Setup(format!("functions {name}: {what}"))
}

fn vector(d: &Dictionary, key: &str) -> Option<Vec3> {
    d.value(key).and_then(Vec3::from_value)
}

fn words(d: &Dictionary, key: &str) -> Vec<String> {
    let one = |v: &Value| match v {
        Value::Word(w) | Value::Str(w) => Some(w.clone()),
        _ => None,
    };
    match d.value(key) {
        Some(Value::List(items)) => items.iter().filter_map(one).collect(),
        Some(v) => one(v).into_iter().collect(),
        None => Vec::new(),
    }
}

impl Monitors {
    /// The monitors `controlDict` asks for in a run that starts at the time
    /// named `start`.
    pub(crate) fn read(
        case: &Case,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        start: &str,
        mut log: impl FnMut(&str),
    ) -> Result<Self> {
        let mut all = Vec::new();
        let Some(functions) = case.control.dict("functions") else {
            return Ok(Self::default());
        };
        for (name, _) in functions.entries() {
            let Some(d) = functions.dict(name) else {
                continue;
            };
            if switch(d, "enabled") == Some(false) {
                continue;
            }
            // It names a directory.
            let plain = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '(' | ')');
            if !name.chars().all(plain) || name.starts_with('.') {
                return Err(bad(name, "the name cannot be a directory's"));
            }
            let dir = case.dir.join("postProcessing").join(name).join(start);
            let kind = match d.word("type") {
                Some("forces") => Kind::Forces(Forces::read(name, d, mesh, &dir, false)?),
                Some("forceCoeffs") => Kind::Forces(Forces::read(name, d, mesh, &dir, true)?),
                Some("probes") => Kind::Probes(Probes::read(name, d, (mesh, fv), &dir)?),
                Some("fieldAverage")
                    if all
                        .iter()
                        .any(|m: &Monitor| matches!(m.kind, Kind::Average(_))) =>
                {
                    return Err(bad(name, "a run can have one fieldAverage"));
                }
                Some("fieldAverage") => {
                    Kind::Average(Average::read(name, d, mesh, &case.dir.join(start))?)
                }
                other => {
                    log(&format!(
                        "functions {name}: the engine has no '{}'; it is left out\n",
                        other.unwrap_or("type")
                    ));
                    continue;
                }
            };
            // The average takes every step in, whatever its writes are.
            let when = if matches!(kind, Kind::Average(_)) {
                When::Steps(1)
            } else {
                When::read(name, d)?
            };
            let from = d
                .scalar("timeStart")
                .or_else(|| d.scalar("startTime"))
                .unwrap_or(f64::NEG_INFINITY);
            all.push(Monitor {
                name: name.to_owned(),
                when,
                from,
                recorded: f64::NEG_INFINITY,
                kind,
            });
        }
        Ok(Self { all, steps: 0 })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Finds again what each probe is in, in a mesh that has moved.
    pub(crate) fn moved(&mut self, mesh: &PolyMesh, fv: &FvGeometry) {
        for m in &mut self.all {
            if let Kind::Probes(probes) = &mut m.kind {
                probes.cells = containing(mesh, fv, &probes.points);
            }
        }
    }

    /// The drag, lift and moment coefficients last recorded by the first `forceCoeffs`.
    pub(crate) fn coefficients(&self) -> Option<[f64; 3]> {
        self.every_coefficient().find_map(|c| c)
    }

    /// The same of every `forceCoeffs`.
    pub(crate) fn every_coefficient(&self) -> impl Iterator<Item = Option<[f64; 3]>> {
        self.all.iter().filter_map(|m| match &m.kind {
            Kind::Forces(f) if f.coefficients.is_some() => Some(f.last),
            _ => None,
        })
    }

    /// The lift last recorded by the first `forceCoeffs`, a force over the density.
    pub(crate) fn lift(&self) -> Option<f64> {
        self.all.iter().find_map(|m| match &m.kind {
            Kind::Forces(f) => f.coefficients.as_ref().map(|c| {
                let [_, lift, _] = f.last.unwrap_or_default();
                0.5 * lift * c.speed * c.speed * c.area
            }),
            _ => None,
        })
    }

    /// Records the flow at `time`, reached with a step of `delta_t`.
    pub(crate) fn record(&mut self, flow: &Snapshot, time: f64, delta_t: f64) -> Result<()> {
        self.steps += 1;
        let steps = self.steps;
        for m in &mut self.all {
            // A start within the step's rounding counts.
            if time < m.from - 1e-9 * delta_t {
                continue;
            }
            let due = match m.when {
                When::Steps(n) => steps.is_multiple_of(n),
                When::Interval(dt) => {
                    ((time + 1e-6 * delta_t) / dt).floor() > (m.recorded / dt).floor()
                }
            };
            if !due {
                continue;
            }
            m.recorded = time + 1e-6 * delta_t;
            match &mut m.kind {
                Kind::Forces(f) => f.record(flow, time)?,
                Kind::Probes(p) => p.record(flow, time)?,
                Kind::Average(a) => a.record(flow, delta_t),
            }
        }
        Ok(())
    }

    /// Writes the averages beside the time `name`, and what the series hold.
    pub(crate) fn write(
        &mut self,
        flow: &Snapshot,
        case: &Path,
        name: &str,
        (u_field, p_field): (&VectorField, &ScalarField),
    ) -> Result<()> {
        for m in &mut self.all {
            if let Kind::Average(a) = &m.kind {
                a.write(&m.name, flow, case, name, (u_field, p_field))?;
            }
        }
        self.flush()
    }

    /// Writes what the series still hold.
    pub(crate) fn flush(&mut self) -> Result<()> {
        for m in &mut self.all {
            match &mut m.kind {
                Kind::Forces(f) => f.out.iter_mut().try_for_each(Series::flush)?,
                Kind::Probes(p) => {
                    p.u.iter_mut()
                        .chain(p.p.iter_mut())
                        .try_for_each(Series::flush)?
                }
                Kind::Average(_) => {}
            }
        }
        Ok(())
    }
}

impl When {
    fn read(name: &str, d: &Dictionary) -> Result<Self> {
        let interval = d.scalar("writeInterval");
        match d.word("writeControl").unwrap_or("timeStep") {
            "timeStep" => match interval.unwrap_or(1.0) {
                n if (1.0..1e15).contains(&n) => Ok(Self::Steps(n.round() as u64)),
                _ => Err(bad(name, "writeInterval must be one step or more")),
            },
            "runTime" | "adjustableRunTime" => interval
                .filter(|v| *v > 0.0 && v.is_finite())
                .map(Self::Interval)
                .ok_or_else(|| bad(name, "writeInterval must be a positive time")),
            other => Err(bad(
                name,
                format!("writeControl '{other}' is not timeStep, runTime or adjustableRunTime"),
            )),
        }
    }
}

impl Forces {
    fn read(
        name: &str,
        d: &Dictionary,
        mesh: &PolyMesh,
        dir: &Path,
        coefficients: bool,
    ) -> Result<Self> {
        let wanted = words(d, "patches");
        if wanted.is_empty() {
            return Err(bad(name, "it needs 'patches'"));
        }
        let mut patches = Vec::new();
        for w in &wanted {
            let found: Vec<usize> = mesh
                .patches()
                .iter()
                .enumerate()
                .filter(|(_, p)| &p.name == w || key_matches(w, &p.name))
                .map(|(i, _)| i)
                .collect();
            if found.is_empty() {
                return Err(bad(name, format!("no patch '{w}'")));
            }
            patches.extend(found);
        }
        patches.sort_unstable();
        patches.dedup();

        let density = d.scalar("rhoInf").unwrap_or(1.0);
        if !(density > 0.0 && density.is_finite()) {
            return Err(bad(name, "rhoInf must be positive"));
        }
        let centre = vector(d, "CofR").unwrap_or_default();
        let coefficients = coefficients
            .then(|| Coefficients::read(name, d))
            .transpose()?;
        let v = |v: Vec3| format!("({:e} {:e} {:e})", v.x, v.y, v.z);
        let out = match &coefficients {
            Some(c) => vec![Series::new(
                dir,
                "coefficient.dat",
                &format!(
                    "# Force coefficients\n# dragDir   : {}\n# sideDir   : {}\n\
                     # liftDir   : {}\n# pitchAxis : {}\n# magUInf   : {:e}\n\
                     # lRef      : {:e}\n# Aref      : {:e}\n# CofR      : {}\n#\n\
                     # Time\tCd\tCs\tCl\tCmPitch\n",
                    v(c.drag),
                    v(c.side),
                    v(c.lift),
                    v(c.pitch),
                    c.speed,
                    c.length,
                    c.area,
                    v(centre)
                ),
            )?],
            None => {
                let columns = |what: &str| {
                    format!(
                        "# {what}\n# CofR      : {}\n#\n# Time\ttotal_x\ttotal_y\ttotal_z\t\
                         pressure_x\tpressure_y\tpressure_z\tviscous_x\tviscous_y\tviscous_z\n",
                        v(centre)
                    )
                };
                vec![
                    Series::new(dir, "force.dat", &columns("Force"))?,
                    Series::new(dir, "moment.dat", &columns("Moment"))?,
                ]
            }
        };
        Ok(Self {
            patches,
            density,
            centre,
            coefficients,
            last: None,
            out,
        })
    }

    fn record(&mut self, flow: &Snapshot, time: f64) -> Result<()> {
        let scale = if flow.compressible { 1.0 } else { self.density };
        let [pressure, viscous, pressure_moment, viscous_moment] =
            wall_force(flow, &self.patches, self.centre).map(|v| v * scale);
        let (force, moment) = (pressure + viscous, pressure_moment + viscous_moment);
        let mut out = self.out.iter_mut();
        match &self.coefficients {
            Some(c) => {
                let dynamic = 0.5 * self.density * c.speed * c.speed * c.area;
                let drag = force.dot(c.drag) / dynamic;
                let lift = force.dot(c.lift) / dynamic;
                let pitch = moment.dot(c.pitch) / (dynamic * c.length);
                self.last = Some([drag, lift, pitch]);
                if let Some(s) = out.next() {
                    let side = force.dot(c.side) / dynamic;
                    s.line(time, &format!("{drag:e}\t{side:e}\t{lift:e}\t{pitch:e}"))?;
                }
            }
            None => {
                for (s, parts) in out.zip([
                    [force, pressure, viscous],
                    [moment, pressure_moment, viscous_moment],
                ]) {
                    let parts: Vec<String> = parts
                        .iter()
                        .map(|v| format!("{:e}\t{:e}\t{:e}", v.x, v.y, v.z))
                        .collect();
                    s.line(time, &parts.join("\t"))?;
                }
            }
        }
        Ok(())
    }
}

/// The pressure's and the friction's force on `patches` per unit density,
/// and their moments about `centre`.
fn wall_force(flow: &Snapshot, patches: &[usize], centre: Vec3) -> [Vec3; 4] {
    let (mesh, geo) = (flow.mesh, &flow.fv.geo);
    let u_wall = flow.u_bc.face_values(mesh, flow.u);
    let p_wall = flow.p_bc.face_values(mesh, flow.p, &flow.fv.delta_coeffs);
    let n_internal = mesh.n_internal_faces();
    let mut out = [Vec3::default(); 4];
    for (i, patch) in patches
        .iter()
        .filter_map(|&i| Some((i, mesh.patches().get(i)?)))
    {
        let turn = flow.u_bc.turn(i);
        for f in patch.faces() {
            let k = f.saturating_sub(n_internal);
            let (Some(&sf), Some(&fc), Some(&cell)) = (
                geo.face_areas.get(f),
                geo.face_centres.get(f),
                mesh.owner().get(f),
            ) else {
                continue;
            };
            let (Some(&cc), Some(&uc)) = (geo.cell_centres.get(cell), flow.u.get(cell)) else {
                continue;
            };
            let arm = fc - centre;
            let (area, p) = (sf.norm(), p_wall.get(k).copied().flatten().unwrap_or(0.0));
            let pressure = sf * p;
            let mut viscous = Vec3::default();
            if let (Some(uw), Some(nu)) = (
                u_wall.get(k).copied().flatten(),
                flow.nu_boundary.get(k).copied().flatten(),
            ) && area > 0.0
            {
                let n = sf / area;
                let d = (fc - cc).dot(n);
                // A wall that turns carries what is by it along without friction: what counts is
                // how much faster it goes than the wall would there.
                let beside = flow.frames.and_then(|t| t.beside(f));
                let slip = uc - beside.or(turn.map(|t| t.velocity(cc))).unwrap_or(uw);
                if d > 0.0 {
                    viscous = (slip - n * slip.dot(n)) * (nu / d * area);
                }
            }
            for (total, part) in
                out.iter_mut()
                    .zip([pressure, viscous, arm.cross(pressure), arm.cross(viscous)])
            {
                *total = *total + part;
            }
        }
    }
    out
}

impl Coefficients {
    fn read(name: &str, d: &Dictionary) -> Result<Self> {
        let unit = |key: &str| {
            vector(d, key)
                .filter(|v| v.norm() > 1e-12 && v.norm().is_finite())
                .map(|v| v / v.norm())
                .ok_or_else(|| bad(name, format!("it needs '{key}' (a direction)")))
        };
        let positive = |key: &str| {
            d.scalar(key)
                .filter(|v| *v > 0.0 && v.is_finite())
                .ok_or_else(|| bad(name, format!("it needs '{key}' (a positive number)")))
        };
        let (drag, lift) = (unit("dragDir")?, unit("liftDir")?);
        if drag.dot(lift).abs() > 1e-6 {
            return Err(bad(name, "dragDir and liftDir must be perpendicular"));
        }
        let side = lift.cross(drag);
        Ok(Self {
            drag,
            lift,
            side,
            pitch: if d.get("pitchAxis").is_some() {
                unit("pitchAxis")?
            } else {
                side
            },
            speed: positive("magUInf")?,
            length: positive("lRef")?,
            area: positive("Aref")?,
        })
    }
}

impl Probes {
    fn read(
        name: &str,
        d: &Dictionary,
        (mesh, fv): (&PolyMesh, &FvGeometry),
        dir: &Path,
    ) -> Result<Self> {
        let points: Option<Vec<Vec3>> = match d.value("probeLocations") {
            Some(Value::List(items)) => items.iter().map(Vec3::from_value).collect(),
            _ => None,
        };
        let points = points
            .filter(|p| !p.is_empty() && p.len() <= MAX_PROBES)
            .ok_or_else(|| {
                bad(
                    name,
                    format!("it needs 'probeLocations', up to {MAX_PROBES} points"),
                )
            })?;
        let cells = containing(mesh, fv, &points);
        if cells.iter().all(Option::is_none) {
            return Err(bad(name, "no probe is inside the mesh"));
        }
        let mut header = String::new();
        for (i, (x, cell)) in points.iter().zip(&cells).enumerate() {
            let outside = if cell.is_some() { "" } else { "  # Not Found" };
            let _ = writeln!(
                header,
                "# Probe {i} ({:e} {:e} {:e}){outside}",
                x.x, x.y, x.z
            );
        }
        header.push_str("# Time\n");
        let fields = words(d, "fields");
        if let Some(other) = fields.iter().find(|f| !matches!(f.as_str(), "U" | "p")) {
            return Err(bad(name, format!("it can record U and p, not '{other}'")));
        }
        let series = |field: &str| {
            fields
                .iter()
                .any(|f| f == field)
                .then(|| Series::new(dir, field, &header))
                .transpose()
        };
        let (u, p) = (series("U")?, series("p")?);
        if u.is_none() && p.is_none() {
            return Err(bad(name, "it needs 'fields' (U, p)"));
        }
        Ok(Self {
            points,
            cells,
            u,
            p,
        })
    }

    fn record(&mut self, flow: &Snapshot, time: f64) -> Result<()> {
        // OpenFOAM's mark for a probe outside the mesh.
        const OUTSIDE: f64 = -1e300;
        fn row<T: FieldValue>(cells: &[Option<usize>], v: &[T], outside: T) -> String {
            let parts: Vec<String> = cells
                .iter()
                .map(|c| c.and_then(|c| v.get(c)).copied().unwrap_or(outside))
                .map(vortia_fields::value::format)
                .collect();
            parts.join("\t")
        }
        if let Some(s) = &mut self.u {
            let outside = Vec3::new(OUTSIDE, OUTSIDE, OUTSIDE);
            s.line(time, &row(&self.cells, flow.u, outside))?;
        }
        if let Some(s) = &mut self.p {
            s.line(time, &row(&self.cells, flow.p, OUTSIDE))?;
        }
        Ok(())
    }
}

/// The cell each point is in.
fn containing(mesh: &PolyMesh, fv: &FvGeometry, points: &[Vec3]) -> Vec<Option<usize>> {
    // For each point, the cells some face of which it is on the wrong side
    // of are out.
    let mut inside = vec![vec![true; mesh.n_cells()]; 1];
    let mut out = Vec::with_capacity(points.len());
    for &x in points {
        let Some(open) = inside.first_mut() else {
            break;
        };
        open.fill(true);
        for (f, &o) in mesh.owner().iter().enumerate() {
            let (Some(&fc), Some(&sf)) = (fv.geo.face_centres.get(f), fv.geo.face_areas.get(f))
            else {
                continue;
            };
            let side = (x - fc).dot(sf);
            let slack = 1e-9 * sf.norm() * sf.norm().sqrt();
            if side > slack
                && let Some(c) = open.get_mut(o)
            {
                *c = false;
            }
            if side < -slack
                && let Some(c) = mesh.neighbour().get(f).and_then(|&n| open.get_mut(n))
            {
                *c = false;
            }
        }
        out.push(open.iter().position(|&c| c));
    }
    out
}

/// Where a time keeps how long its averages are.
const AVERAGES: &str = "fieldAverage";

/// The force that keeps a periodic flow going, over the density.
pub(crate) const GRADIENT: &str = "gradient";
/// The bulk temperature of a heated periodic flow where it enters the period.
pub(crate) const BULK: &str = "bulkTemperature";
const NUMBERS: [&str; 2] = [GRADIENT, BULK];

impl Average {
    fn read(name: &str, d: &Dictionary, mesh: &PolyMesh, start: &Path) -> Result<Self> {
        let n = mesh.n_cells();
        let mut out = Self::default();
        // `fields ( U { mean on; prime2Mean on; base time; } … )`, which the
        // reader gives as named dictionaries or as a word and its dictionary.
        let none = Dictionary::new();
        let mut entries: Vec<(&str, &Dictionary)> = Vec::new();
        if let Some(Value::List(items)) = d.value("fields") {
            for (i, item) in items.iter().enumerate() {
                match item {
                    Value::Keyed(field, settings) => entries.push((field, settings)),
                    Value::Word(field) => match items.get(i + 1) {
                        Some(Value::Dict(settings)) => entries.push((field, settings)),
                        _ => entries.push((field, &none)),
                    },
                    _ => {}
                }
            }
        }
        if entries.is_empty() {
            return Err(bad(name, "it needs 'fields'"));
        }
        for (field, settings) in entries {
            if settings.word("base").is_some_and(|b| b != "time") {
                return Err(bad(name, "only 'base time' is supported"));
            }
            let fluctuations = switch(settings, "prime2Mean").unwrap_or(false);
            match field {
                "U" => {
                    out.u = Some(vec![Vec3::default(); n]);
                    out.uu = fluctuations.then(|| vec![[0.0; 6]; n]);
                }
                "p" => {
                    out.p = Some(vec![0.0; n]);
                    out.pp = fluctuations.then(|| vec![0.0; n]);
                }
                "T" if fluctuations => {
                    return Err(bad(name, "prime2Mean is for U and p, not T"));
                }
                "T" => {
                    let faces = mesh.n_faces() - mesh.n_internal_faces();
                    out.t = Some((vec![0.0; n], vec![None; faces]));
                }
                other => {
                    return Err(bad(
                        name,
                        format!("it can average U, p and T, not '{other}'"),
                    ));
                }
            }
        }
        if switch(d, "restartOnRestart") != Some(true) {
            out.resume(name, start, mesh)?;
        }
        Ok(out)
    }

    /// Takes the averages the start time has, when it has all of them.
    fn resume(&mut self, name: &str, start: &Path, mesh: &PolyMesh) -> Result<()> {
        let kept = FoamFile::open(start.join("uniform").join(AVERAGES))
            .ok()
            .and_then(|f| f.dictionary().ok())
            .and_then(|(_, d)| d.dict(name).cloned());
        let number = |key: &str| {
            let d = kept.as_ref()?;
            d.scalar(key).filter(|t| t.is_finite())
        };
        let Some(total) = number("totalTime").filter(|t| *t > 0.0) else {
            return Ok(());
        };
        fn load<T: FieldValue>(start: &Path, name: &str, into: &mut Option<Vec<T>>) -> Result<()> {
            if let Some(v) = into {
                let f = Field::<T>::read(start.join(name))?;
                *v = f
                    .internal
                    .expand(v.len())
                    .ok_or_else(|| SolverError::Setup(format!("{name} does not fit the mesh")))?;
            }
            Ok(())
        }
        load(start, "UMean", &mut self.u)?;
        load(start, "pMean", &mut self.p)?;
        load(start, "UPrime2Mean", &mut self.uu)?;
        load(start, "pPrime2Mean", &mut self.pp)?;
        if let Some((cells, faces)) = &mut self.t {
            let f = ScalarField::read(start.join("TMean"))?;
            let misfit = || SolverError::Setup("TMean does not fit the mesh".into());
            *cells = f.internal.expand(cells.len()).ok_or_else(misfit)?;
            let first = mesh.n_internal_faces();
            for patch in mesh.patches() {
                let Some(value) = f.patch_field(patch).and_then(|p| p.value.as_ref()) else {
                    continue;
                };
                let values = value.expand(patch.size).ok_or_else(misfit)?;
                let slots = faces.iter_mut().skip(patch.start.saturating_sub(first));
                for (slot, v) in slots.zip(values) {
                    *slot = Some(v);
                }
            }
        }
        for key in NUMBERS {
            if let Some(value) = number(key) {
                self.numbers.push((key, value));
            }
        }
        self.total = total;
        Ok(())
    }

    /// Takes in a step's flow, by its length in time.
    fn record(&mut self, flow: &Snapshot, delta_t: f64) {
        self.total += delta_t;
        let new = delta_t / self.total;
        let old = 1.0 - new;
        // The mean moves by `new · δ` and the variance to
        // `old · (s² + new · δ²)`, with δ the distance to the mean before.
        if let Some(mean) = &mut self.u {
            for (c, (m, &u)) in mean.iter_mut().zip(flow.u).enumerate() {
                let d = u - *m;
                if let Some(s) = self.uu.as_mut().and_then(|v| v.get_mut(c)) {
                    let dd = [
                        d.x * d.x,
                        d.x * d.y,
                        d.x * d.z,
                        d.y * d.y,
                        d.y * d.z,
                        d.z * d.z,
                    ];
                    for (s, dd) in s.iter_mut().zip(dd) {
                        *s = old * (*s + new * dd);
                    }
                }
                *m = *m + d * new;
            }
        }
        if let (Some((cells, faces)), Some((t, on_faces))) = (&mut self.t, flow.t) {
            for (m, &t) in cells.iter_mut().zip(t) {
                *m += (t - *m) * new;
            }
            for (m, &t) in faces.iter_mut().zip(on_faces) {
                *m = t.map(|t| m.map_or(t, |m| m + (t - m) * new));
            }
        }
        for &(key, value) in flow.numbers {
            match self.numbers.iter_mut().find(|(k, _)| *k == key) {
                Some((_, mean)) => *mean += (value - *mean) * new,
                None => self.numbers.push((key, value)),
            }
        }
        if let Some(mean) = &mut self.p {
            for (c, (m, &p)) in mean.iter_mut().zip(flow.p).enumerate() {
                let d = p - *m;
                if let Some(s) = self.pp.as_mut().and_then(|v| v.get_mut(c)) {
                    *s = old * (*s + new * d * d);
                }
                *m += d * new;
            }
        }
    }

    fn write(
        &self,
        monitor: &str,
        flow: &Snapshot,
        case: &Path,
        name: &str,
        (u_field, p_field): (&VectorField, &ScalarField),
    ) -> Result<()> {
        if self.total <= 0.0 {
            return Ok(());
        }
        let mesh = flow.mesh;
        if let Some(u) = &self.u {
            let faces = flow.u_bc.face_values(mesh, u);
            let dims = u_field.dimensions.clone();
            calculated("UMean", dims, mesh, u, &faces).write(case, name)?;
        }
        if let Some(p) = &self.p {
            let faces = flow.p_bc.face_values(mesh, p, &flow.fv.delta_coeffs);
            let dims = p_field.dimensions.clone();
            calculated("pMean", dims, mesh, p, &faces).write(case, name)?;
        }
        if let (Some((cells, faces)), Some(_)) = (&self.t, flow.t) {
            let dims = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0].map(Value::Scalar);
            let dims = Value::Dimensions(dims.to_vec());
            calculated("TMean", dims, mesh, cells, faces).write(case, name)?;
        }
        // Zero where the condition fixes the field, the cell's elsewhere:
        // the flow may still fluctuate there.
        if let Some(uu) = &self.uu {
            let faces = beside(mesh, uu, |i| flow.u_bc.fixes_value(i));
            let field: SymmTensorField = calculated(
                "UPrime2Mean",
                squared(&u_field.dimensions),
                mesh,
                uu,
                &faces,
            );
            field.write(case, name)?;
        }
        if let Some(pp) = &self.pp {
            let faces = beside(mesh, pp, |_| false);
            calculated(
                "pPrime2Mean",
                squared(&p_field.dimensions),
                mesh,
                pp,
                &faces,
            )
            .write(case, name)?;
        }
        let file = case.join(name).join("uniform").join(AVERAGES);
        let numbers: String = self
            .numbers
            .iter()
            .map(|(key, value)| format!("    {key} {value:e};\n"))
            .collect();
        let text = format!(
            "FoamFile\n{{\n    version 2.0;\n    format ascii;\n    class dictionary;\n    \
             object {AVERAGES};\n}}\n\n{monitor}\n{{\n    totalTime {:e};\n{numbers}}}\n",
            self.total
        );
        crate::marching::write_state(&file, &text)
    }
}

/// The cells' values on the faces of the patches, zero where `fixed` says so.
fn beside<T: FieldValue>(
    mesh: &PolyMesh,
    cells: &[T],
    fixed: impl Fn(usize) -> bool,
) -> Vec<Option<T>> {
    let mut out = Vec::new();
    for (i, patch) in mesh.patches().iter().enumerate() {
        for f in patch.faces() {
            out.push(if patch.kind == PatchKind::Empty {
                None
            } else if fixed(i) {
                Some(T::default())
            } else {
                mesh.owner().get(f).and_then(|&c| cells.get(c)).copied()
            });
        }
    }
    out
}

/// The dimensions of a field's square.
fn squared(dimensions: &Value) -> Value {
    let twice = |items: &[Value]| {
        items
            .iter()
            .map(|v| {
                v.as_scalar()
                    .map_or_else(|| v.clone(), |x| Value::Scalar(2.0 * x))
            })
            .collect()
    };
    match dimensions {
        Value::Dimensions(items) => Value::Dimensions(twice(items)),
        other => other.clone(),
    }
}

/// A field worked out from others, with `faces` on its patches.
fn calculated<T: FieldValue>(
    name: &str,
    dimensions: Value,
    mesh: &PolyMesh,
    cells: &[T],
    faces: &[Option<T>],
) -> Field<T> {
    let n_internal = mesh.n_internal_faces();
    let boundary = mesh
        .patches()
        .iter()
        .map(|patch| {
            let kind = match patch.kind {
                PatchKind::Empty | PatchKind::Cyclic | PatchKind::Sliding => patch.kind.name(),
                _ => "calculated",
            };
            PatchField {
                key: patch.name.clone(),
                kind: kind.to_owned(),
                value: (kind == "calculated").then(|| {
                    Data::NonUniform(
                        patch
                            .faces()
                            .map(|f| {
                                faces
                                    .get(f.saturating_sub(n_internal))
                                    .copied()
                                    .flatten()
                                    .unwrap_or_default()
                            })
                            .collect(),
                    )
                }),
                settings: Dictionary::new(),
            }
        })
        .collect();
    Field {
        name: name.to_owned(),
        location: vortia_fields::Location::Cells,
        dimensions,
        internal: Data::NonUniform(cells.to_vec()),
        boundary,
        boundary_directives: Dictionary::new(),
        extra: Dictionary::new(),
    }
}
