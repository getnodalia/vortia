//! Making and running the cases of a study, checking them, and writing what comes out.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vortia_cad::dxf;
use vortia_cases::{Drawn, Geometry, Physics};
use vortia_post::{Case as PostCase, Sealed, seal, sha256_hex};

use crate::hash::{self, CaseHashes};
use crate::measure::{Measures, measure, stability};
use crate::plot::{Chart, Series};
use crate::storage;
use crate::{
    Import, MANIFEST_FILE, Result, SCHEMA, SETTINGS_FILE, Settings, StudyError, drawing_path,
    io_err,
};

static NULL: Value = Value::Null;

/// The value at a JSON pointer (`/a/b`), `null` when it is not there.
pub(crate) fn pt<'a>(v: &'a Value, pointer: &str) -> &'a Value {
    v.pointer(pointer).unwrap_or(&NULL)
}

fn err(x: impl std::fmt::Display) -> StudyError {
    StudyError(x.to_string())
}

/// The cases of a study: name, physics, and whether the mesh is the finer one.
pub(crate) const CASES: [(&str, Physics, bool); 3] = [
    ("potential", Physics::Potential, false),
    ("rans", Physics::Rans, false),
    ("rans-fine", Physics::Rans, true),
];

/// What a run did, for the person running it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunSummary {
    /// The text of `results/summary.md`.
    pub summary: String,
    /// Checks that did not pass, each in words.
    pub warnings: Vec<String>,
    /// The folder of an earlier run that was set aside because its inputs changed.
    pub archived: Option<PathBuf>,
}

/// The file a case's solver log is kept in, beside its fields.
const LOG_FILE: &str = "log.vortia";

fn build_case(
    dir: &Path,
    bytes: &[u8],
    s: &Settings,
    physics: Physics,
    fine: bool,
) -> Result<(usize, usize)> {
    let mut drawing = dxf::parse(bytes).map_err(err)?;
    drawing.scale(s.scale).map_err(err)?;
    let k = if fine { s.refinement } else { 1.0 };
    let drawn = Drawn {
        sketch: drawing.sketch().map_err(err)?,
        cell_size: s.cell_size / k,
        far_cell_size: Some(s.far_cell_size / k),
        thickness: s.thickness,
        speed: s.speed,
        viscosity: s.viscosity,
        physics,
        intensity: s.intensity,
        ..Drawn::default()
    };
    let made = vortia_cases::create(dir, &Geometry::Drawn(drawn)).map_err(err)?;
    Ok((made.cells, made.points))
}

/// Residuals and the end of a run, read from the solver's log lines.
#[derive(Default)]
struct Log {
    iteration: u64,
    residuals: Vec<(u64, String, f64)>,
    converged_at: Option<u64>,
    text: String,
}

impl Log {
    fn feed(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        for line in chunk.lines() {
            if let Some(rest) = line.strip_prefix("Time = ") {
                if rest.trim().parse::<f64>().is_ok() {
                    self.iteration += 1;
                }
            } else if let Some((_, rest)) = line.split_once("Solving for ")
                && let Some((field, tail)) = rest.split_once(", Initial residual = ")
                && let Some(value) = tail
                    .split(',')
                    .next()
                    .and_then(|v| v.trim().parse::<f64>().ok())
            {
                self.residuals
                    .push((self.iteration, field.trim().to_owned(), value));
            } else if let Some(rest) = line.split_once("solution converged in ").map(|x| x.1) {
                self.converged_at = rest.split_whitespace().next().and_then(|n| n.parse().ok());
            }
        }
    }

    /// The largest initial residual of the fields in `names` at each iteration.
    fn series(&self, names: &[&str]) -> Vec<(f64, f64)> {
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (it, field, v) in &self.residuals {
            if !names.contains(&field.as_str()) {
                continue;
            }
            match out.last_mut() {
                Some((i, m)) if *i == *it as f64 => *m = m.max(*v),
                _ => out.push((*it as f64, *v)),
            }
        }
        out
    }

    fn last(&self, field: &str) -> Option<f64> {
        self.residuals
            .iter()
            .rev()
            .find(|(_, f, _)| f == field)
            .map(|x| x.2)
    }
}

struct Done {
    name: &'static str,
    physics: Physics,
    dir: PathBuf,
    cells: usize,
    application: String,
    end_time: f64,
    log: Log,
    measures: Measures,
    hashes: CaseHashes,
    mesh_checks_ok: bool,
}

fn pct(value: f64, base: f64) -> Option<f64> {
    (base.abs() > 1e-300).then(|| 100.0 * (value - base) / base.abs())
}

fn csv_number(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.9e}")
    } else {
        String::new()
    }
}

fn opt(v: Option<f64>) -> String {
    v.map_or_else(String::new, |x| format!("{x:.4}"))
}

/// Runs every case of the study in `dir`, checks them and writes `results/` and `study.json`.
/// `log` receives progress lines. If the drawing or the settings changed since the last run, that
/// run's cases, results and record are moved to `archive/NNN` and its record is kept as stale
/// history in the new one.
pub fn run(dir: &Path, log: &mut dyn FnMut(&str)) -> Result<RunSummary> {
    let _lock = storage::lock(dir)?;
    let drawing_file = drawing_path(dir)?;
    let bytes = std::fs::read(&drawing_file).map_err(|e| io_err("read", &drawing_file, e))?;
    let settings_path = dir.join(SETTINGS_FILE);
    let settings_text =
        std::fs::read_to_string(&settings_path).map_err(|e| io_err("read", &settings_path, e))?;
    let settings = Settings::from_json(&settings_text)?;
    let found = crate::inspect(&bytes, settings.scale)?;
    if !found.problems.is_empty() {
        return Err(StudyError(format!(
            "the drawing is not ready to be a study:\n{}",
            found.text(settings.scale)
        )));
    }
    let inputs = json!({
        "drawing": drawing_file.file_name().map(|n| n.to_string_lossy().into_owned()),
        "drawing_sha256": sha256_hex(&bytes),
        "settings_sha256": sha256_hex(settings_text.as_bytes()),
        "settings": settings.to_json(),
    });

    // Record the previous run's history. Move its files only after the new run succeeds.
    let mut history: Vec<Value> = Vec::new();
    let mut archived = None;
    let manifest_path = dir.join(MANIFEST_FILE);
    if manifest_path.is_file() || dir.join("cases").exists() || dir.join("results").exists() {
        let old = std::fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|t| Sealed::open(&t).ok());
        if let Some(old) = &old {
            history = old
                .payload
                .get("history")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
        }
        let same = old
            .as_ref()
            .is_some_and(|o| o.payload.get("inputs") == Some(&inputs));
        if !same {
            let n = history.len() + 1;
            let target = dir.join("archive").join(format!("{n:03}"));
            let mut entry = json!({
                "run": n,
                "state": "stale",
                "stale_reason": if old.is_some() {
                    "the drawing or the settings changed after this run"
                } else {
                    "the files of this attempt have no readable study record"
                },
                "archive": format!("archive/{n:03}"),
            });
            if let (Some(old), Some(map)) = (&old, entry.as_object_mut()) {
                map.insert(
                    "inputs".into(),
                    old.payload.get("inputs").cloned().unwrap_or(Value::Null),
                );
                map.insert(
                    "cases".into(),
                    old.payload.get("cases").cloned().unwrap_or(Value::Null),
                );
                map.insert(
                    "comparison".into(),
                    old.payload
                        .get("comparison")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
            } else if let Some(map) = entry.as_object_mut() {
                map.insert(
                    "note".into(),
                    json!("its record could not be read back; the files are kept as they were"),
                );
            }
            history.push(entry);
            archived = Some(target);
        }
    }

    let staged = tempfile::Builder::new()
        .prefix(".vortia-run-")
        .tempdir_in(dir)
        .map_err(|e| io_err("stage run in", dir, e))?;
    let attempt = (|| {
        let report = compute(
            staged.path(),
            &bytes,
            settings,
            found,
            &inputs,
            history,
            log,
        )?;
        let current_drawing = drawing_path(dir)?;
        if current_drawing != drawing_file
            || hash::file(&current_drawing)?
                != pt(&inputs, "/drawing_sha256").as_str().unwrap_or("")
            || hash::file(&settings_path)? != pt(&inputs, "/settings_sha256").as_str().unwrap_or("")
        {
            return Err(StudyError(
                "the inputs changed while the study was running".into(),
            ));
        }
        storage::publish(dir, staged.path(), archived.as_deref())?;
        Ok(report)
    })();
    let (summary, warnings) = match attempt {
        Ok(report) => report,
        Err(e) => {
            let kept = staged.keep();
            return Err(StudyError(format!(
                "{e}. Incomplete attempt kept at {}",
                kept.display()
            )));
        }
    };
    if let Some(target) = &archived {
        log(&format!(
            "The previous study files were kept in {}\n",
            target.display()
        ));
    }
    Ok(RunSummary {
        summary,
        warnings,
        archived,
    })
}

fn compute(
    dir: &Path,
    bytes: &[u8],
    settings: Settings,
    found: Import,
    inputs: &Value,
    history: Vec<Value>,
    log: &mut dyn FnMut(&str),
) -> Result<(String, Vec<String>)> {
    let mut done: Vec<Done> = Vec::new();
    for (name, physics, fine) in CASES {
        let cdir = dir.join("cases").join(name);
        log(&format!("== {name}: {}\n", physics.label()));
        let (cells, _points) = build_case(&cdir, bytes, &settings, physics, fine)?;
        log(&format!("   mesh of {cells} cells\n"));
        let case = vortia_solvers::Case::open(&cdir).map_err(err)?;
        let end_time = case.scalar("endTime").unwrap_or(0.0);
        let application = case.application().unwrap_or("").to_owned();
        let mut parsed = Log::default();
        let outcome = vortia_solvers::run(&case, |l| parsed.feed(l));
        let log_path = cdir.join(LOG_FILE);
        std::fs::write(&log_path, &parsed.text).map_err(|e| io_err("write", &log_path, e))?;
        outcome.map_err(|e| {
            StudyError(format!(
                "{name}: the solver stopped: {e}. Its log is {}",
                log_path.display()
            ))
        })?;
        let walls: Vec<String> = if physics == Physics::Rans {
            found
                .boundaries
                .iter()
                .filter(|b| b.role == crate::Role::Wall)
                .map(|b| b.name.clone())
                .collect()
        } else {
            Vec::new()
        };
        let measures = measure(&cdir, &settings.sections, settings.monitor, &walls)?;
        let hashes = hash::case(&cdir, &measures.time)?;
        let mesh_checks_ok = measures
            .quality
            .get("failed_checks")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty);
        log(&format!(
            "   done at time {} (mass balance {:+.2e} %)\n",
            measures.time, measures.mass_balance_percent
        ));
        done.push(Done {
            name,
            physics,
            dir: cdir,
            cells,
            application,
            end_time,
            log: parsed,
            measures,
            hashes,
            mesh_checks_ok,
        });
    }

    let results = dir.join("results");
    std::fs::create_dir_all(&results).map_err(|e| io_err("create", &results, e))?;
    let write = |name: &str, text: &str| -> Result<String> {
        let path = results.join(name);
        std::fs::write(&path, text).map_err(|e| io_err("write", &path, e))?;
        crate::hash::file(&path)
    };
    let mut exports: Vec<Value> = Vec::new();
    let mut note = |file: &str, sha: String, what: &str| {
        exports.push(json!({"file": format!("results/{file}"), "sha256": sha, "what": what}))
    };

    // Tables: profiles, sections, axis, residuals, monitored values.
    let mut profiles =
        String::from("case,physics,section,x_m,y_m,speed_m_s,ux_m_s,uy_m_s,p_kinematic_m2_s2\n");
    let mut sections = String::from(
        "case,physics,section,x_m,y_lo_m,y_hi_m,area_m2,volume_flow_m3_s,mean_velocity_m_s,mean_p_kinematic_m2_s2\n",
    );
    let mut axis = String::from("case,physics,x_m,speed_m_s,p_kinematic_m2_s2\n");
    for d in &done {
        for (i, (s, rows)) in d
            .measures
            .sections
            .iter()
            .zip(&d.measures.profiles)
            .enumerate()
        {
            let _ = writeln!(
                sections,
                "{},{},{},{},{},{},{},{},{},{}",
                d.name,
                d.physics.word(),
                i + 1,
                csv_number(s.x),
                csv_number(s.y_lo),
                csv_number(s.y_hi),
                csv_number(s.area),
                csv_number(s.volume_flow),
                csv_number(s.mean_velocity),
                csv_number(s.mean_pressure)
            );
            for r in rows {
                let _ = writeln!(
                    profiles,
                    "{},{},{},{},{},{},{},{},{}",
                    d.name,
                    d.physics.word(),
                    i + 1,
                    csv_number(s.x),
                    csv_number(r[0]),
                    csv_number(r[1]),
                    csv_number(r[2]),
                    csv_number(r[3]),
                    csv_number(r[4])
                );
            }
        }
        for r in &d.measures.axis {
            let _ = writeln!(
                axis,
                "{},{},{},{},{}",
                d.name,
                d.physics.word(),
                csv_number(r[0]),
                csv_number(r[1]),
                csv_number(r[2])
            );
        }
    }
    note(
        "profiles.csv",
        write("profiles.csv", &profiles)?,
        "pressure and velocity profiles across the common sections",
    );
    note(
        "sections.csv",
        write("sections.csv", &sections)?,
        "flow, mean velocity and mean pressure through the common sections",
    );
    note(
        "axis.csv",
        write("axis.csv", &axis)?,
        "speed and pressure along the lowest edge of the domain",
    );

    for d in done.iter().filter(|d| d.physics == Physics::Rans) {
        let mut csv = String::from("iteration,field,initial_residual\n");
        for (it, f, v) in &d.log.residuals {
            let _ = writeln!(csv, "{it},{f},{}", csv_number(*v));
        }
        let name = format!("residuals-{}.csv", d.name);
        note(
            &name,
            write(&name, &csv)?,
            "initial residual of every equation at every iteration",
        );
    }
    for d in &done {
        let mut csv = String::from("time,mean_speed_m_s,mean_p_kinematic_m2_s2\n");
        for (t, u, p) in &d.measures.monitor {
            let _ = writeln!(csv, "{t},{},{}", csv_number(*u), csv_number(*p));
        }
        let name = format!("monitor-{}.csv", d.name);
        note(
            &name,
            write(&name, &csv)?,
            "mean speed and pressure on the monitored section at each written time",
        );
    }

    // The comparison: the same numbers from each case, and how far apart they are.
    let by = |n: &str| done.iter().find(|d| d.name == n);
    let (Some(pot), Some(rans), Some(fine)) = (by("potential"), by("rans"), by("rans-fine")) else {
        return Err(StudyError("a case of the study is missing".into()));
    };
    let mut quantities: Vec<(String, &str, [f64; 3])> = Vec::new();
    let pick = |d: &Done, f: &dyn Fn(&crate::measure::Section) -> f64| -> Vec<f64> {
        d.measures.sections.iter().map(f).collect()
    };
    let flow = [
        pick(pot, &|s| s.volume_flow),
        pick(rans, &|s| s.volume_flow),
        pick(fine, &|s| s.volume_flow),
    ];
    let vel = [
        pick(pot, &|s| s.mean_velocity),
        pick(rans, &|s| s.mean_velocity),
        pick(fine, &|s| s.mean_velocity),
    ];
    let pre = [
        pick(pot, &|s| s.mean_pressure),
        pick(rans, &|s| s.mean_pressure),
        pick(fine, &|s| s.mean_pressure),
    ];
    for (i, s) in pot.measures.sections.iter().enumerate() {
        let g = |t: &[Vec<f64>; 3]| {
            [
                t.first()
                    .and_then(|v| v.get(i))
                    .copied()
                    .unwrap_or(f64::NAN),
                t.get(1).and_then(|v| v.get(i)).copied().unwrap_or(f64::NAN),
                t.get(2).and_then(|v| v.get(i)).copied().unwrap_or(f64::NAN),
            ]
        };
        quantities.push((
            format!("volume flow, section {} (x = {:.3} m)", i + 1, s.x),
            "m3/s",
            g(&flow),
        ));
        quantities.push((
            format!("mean velocity, section {} (x = {:.3} m)", i + 1, s.x),
            "m/s",
            g(&vel),
        ));
        quantities.push((
            format!(
                "mean kinematic pressure, section {} (x = {:.3} m)",
                i + 1,
                s.x
            ),
            "m2/s2",
            g(&pre),
        ));
    }
    let drop = |t: &Vec<f64>| match (t.first(), t.last()) {
        (Some(a), Some(b)) => a - b,
        _ => f64::NAN,
    };
    quantities.push((
        "pressure drop, first to last section".into(),
        "m2/s2",
        [
            drop(pre.first().unwrap_or(&vec![])),
            drop(pre.get(1).unwrap_or(&vec![])),
            drop(pre.get(2).unwrap_or(&vec![])),
        ],
    ));
    let peak = |d: &Done| {
        d.measures
            .profiles
            .iter()
            .flatten()
            .map(|r| r[1])
            .fold(f64::NAN, f64::max)
    };
    quantities.push((
        "peak speed over the profiles".into(),
        "m/s",
        [peak(pot), peak(rans), peak(fine)],
    ));

    let mut comparison = String::from(
        "quantity,unit,potential,rans,rans_fine,potential_vs_rans_percent,fine_vs_base_percent\n",
    );
    let mut q_json = Vec::new();
    for (name, unit, v) in &quantities {
        let (p_r, f_b) = (pct(v[0], v[1]), pct(v[2], v[1]));
        let _ = writeln!(
            comparison,
            "\"{name}\",{unit},{},{},{},{},{}",
            csv_number(v[0]),
            csv_number(v[1]),
            csv_number(v[2]),
            opt(p_r),
            opt(f_b)
        );
        q_json.push(json!({
            "quantity": name, "unit": unit,
            "potential": v[0], "rans": v[1], "rans_fine": v[2],
            "potential_vs_rans_percent": p_r, "fine_vs_base_percent": f_b,
        }));
    }
    note(
        "comparison.csv",
        write("comparison.csv", &comparison)?,
        "the same quantities from every case and the differences between them",
    );

    // Figures that survive a black-and-white print.
    let labels = |d: &str| match d {
        "potential" => "potential flow",
        "rans" => "RANS, base mesh",
        _ => "RANS, fine mesh",
    };
    let curve = |d: &Done, f: &dyn Fn(&[f64]) -> (f64, f64), rows: &[Vec<f64>]| Series {
        label: labels(d.name).into(),
        points: rows.iter().map(|r| f(r)).collect(),
    };
    let mut figures: Vec<(String, String)> = Vec::new();
    for (i, s) in pot.measures.sections.iter().enumerate() {
        for (what, col, unit, file) in [
            ("Speed", 1usize, "m/s", "speed"),
            ("Kinematic pressure", 4usize, "m²/s²", "pressure"),
        ] {
            let series = done
                .iter()
                .map(|d| {
                    let rows: Vec<Vec<f64>> = d
                        .measures
                        .profiles
                        .get(i)
                        .map(|p| p.iter().map(|r| r.to_vec()).collect())
                        .unwrap_or_default();
                    curve(
                        d,
                        &|r| {
                            (
                                r.get(col).copied().unwrap_or(f64::NAN),
                                r.first().copied().unwrap_or(f64::NAN),
                            )
                        },
                        &rows,
                    )
                })
                .collect();
            let chart = Chart {
                title: format!("{what} profile, section {} (x = {:.3} m)", i + 1, s.x),
                x_label: format!("{what} ({unit})"),
                y_label: "height y (m)".into(),
                log_y: false,
                series,
            };
            figures.push((format!("profile-{file}-section-{}.svg", i + 1), chart.svg()));
        }
    }
    for (what, col, unit, file) in [
        ("Speed", 1usize, "m/s", "speed"),
        ("Kinematic pressure", 2usize, "m²/s²", "pressure"),
    ] {
        let series = done
            .iter()
            .map(|d| {
                curve(
                    d,
                    &|r| {
                        (
                            r.first().copied().unwrap_or(f64::NAN),
                            r.get(1).copied().unwrap_or(f64::NAN),
                        )
                    },
                    &d.measures
                        .axis
                        .iter()
                        .map(|r| {
                            vec![
                                r.first().copied().unwrap_or(f64::NAN),
                                r.get(col).copied().unwrap_or(f64::NAN),
                            ]
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        let chart = Chart {
            title: format!("{what} along the lowest edge of the domain"),
            x_label: "x (m)".into(),
            y_label: format!("{what} ({unit})"),
            log_y: false,
            series,
        };
        figures.push((format!("axis-{file}.svg"), chart.svg()));
    }
    for d in done.iter().filter(|d| d.physics == Physics::Rans) {
        let groups: [(&str, &[&str]); 4] = [
            ("p", &["p"]),
            ("U", &["Ux", "Uy"]),
            ("k", &["k"]),
            ("omega", &["omega"]),
        ];
        let chart = Chart {
            title: format!("Residuals, {}", labels(d.name)),
            x_label: "iteration".into(),
            y_label: "initial residual".into(),
            log_y: true,
            series: groups
                .iter()
                .map(|(l, f)| Series {
                    label: (*l).into(),
                    points: d.log.series(f),
                })
                .collect(),
        };
        figures.push((format!("residuals-{}.svg", d.name), chart.svg()));
    }
    for d in done.iter().filter(|d| d.physics == Physics::Rans) {
        let t0 = d.measures.monitor.first().map_or(0.0, |m| m.1);
        let chart = Chart {
            title: format!("Mean speed on the monitored section, {}", labels(d.name)),
            x_label: "iteration".into(),
            y_label: "mean speed (m/s)".into(),
            log_y: false,
            series: vec![Series {
                label: format!("x = {:.3} m", d.measures.monitor_x),
                points: d.measures.monitor.iter().map(|m| (m.0, m.1)).collect(),
            }],
        };
        let _ = t0;
        figures.push((format!("monitor-{}.svg", d.name), chart.svg()));
    }
    for (file, svg) in &figures {
        note(
            file,
            write(file, svg)?,
            "figure (black and white, series told apart by dash and marker)",
        );
    }

    // Fields for ParaView.
    for d in &done {
        let case = PostCase::open(&d.dir).map_err(err)?;
        let vtu = case.vtu(&d.measures.time, &[]).map_err(err)?;
        let file = format!("{}.vtu", d.name);
        note(
            &file,
            write(&file, &vtu)?,
            "mesh and fields at the last time, for ParaView",
        );
    }

    // The checks, per case.
    let mut warnings: Vec<String> = Vec::new();
    let mut cases_json = Vec::new();
    for d in &done {
        let m = &d.measures;
        let series: Vec<f64> = m.monitor.iter().map(|x| x.1).collect();
        let stab = stability(&series);
        let direct = d.physics == Physics::Potential;
        let ran_to = d.log.iteration;
        let (stop, converged) = if direct {
            (
                "direct solution: one linear solve of the potential, to a residual below 1e-12"
                    .to_owned(),
                true,
            )
        } else if d.log.converged_at.is_some() {
            (
                format!(
                    "residual controls met at iteration {}",
                    d.log.converged_at.unwrap_or(ran_to)
                ),
                true,
            )
        } else {
            (
                format!(
                    "iteration limit reached: {ran_to} iterations (endTime {}) without meeting the residual controls",
                    d.end_time
                ),
                false,
            )
        };
        if !converged {
            warnings.push(format!("{}: {stop}", d.name));
        }
        if m.mass_balance_percent.abs() > 0.1 {
            warnings.push(format!(
                "{}: mass balance {:+.3} % of the flow (above 0.1 %)",
                d.name, m.mass_balance_percent
            ));
        }
        if let Some((last, _)) = stab
            && last > 1.0e-3
        {
            warnings.push(format!("{}: the monitored speed was still changing {:.2e} (relative) between the last two writes", d.name, last));
        }
        let flow_error = m
            .sections
            .iter()
            .map(|s| {
                100.0 * (s.volume_flow.abs() - m.inflow.abs()).abs() / m.inflow.abs().max(1e-300)
            })
            .fold(0.0, f64::max);
        if flow_error > 5.0 {
            warnings.push(format!("{}: the flow through a section differs {flow_error:.1} % from the inflow (the section integrals use cell values; a finer mesh reduces it)", d.name));
        }
        if let Some((lo, mean, hi)) = m.y_plus
            && (lo < 30.0 || hi > 300.0)
        {
            warnings.push(format!("{}: wall y+ ranges from {lo:.1} to {hi:.1} (mean {mean:.1}); some faces are outside the 30 to 300 wall-function range", d.name));
        }
        if !d.mesh_checks_ok {
            warnings.push(format!(
                "{}: the mesh fails checks (see its quality block)",
                d.name
            ));
        }
        let final_residuals: serde_json::Map<String, Value> =
            ["p", "Ux", "Uy", "k", "omega", "Phi"]
                .iter()
                .filter_map(|f| d.log.last(f).map(|v| ((*f).to_owned(), json!(v))))
                .collect();
        cases_json.push(json!({
            "name": d.name,
            "physics": d.physics.word(),
            "model": d.physics.label(),
            "application": d.application,
            "cells": d.cells,
            "mesh": { "sha256": d.hashes.mesh, "quality": m.quality },
            "configuration_sha256": d.hashes.config,
            "run": {
                "iterations": ran_to,
                "end_time_limit": d.end_time,
                "stop_reason": stop,
                "converged": converged,
                "final_initial_residuals": final_residuals,
                "log": format!("cases/{}/{LOG_FILE}", d.name),
            },
            "verification": {
                "mass_balance_percent": m.mass_balance_percent,
                "inflow_m3_s": m.inflow,
                "monitored_section_x_m": m.monitor_x,
                "monitored_samples": series.len(),
                "monitored_last_change_relative": stab.map(|s| s.0),
                "monitored_last5_spread_relative": stab.map(|s| s.1),
                "monitored_stable": stab.map(|s| s.0 <= 1.0e-3),
                "section_flow_error_percent_max": flow_error,
                "y_plus": m.y_plus.map(|(a, b, c)| json!({"min": a, "mean": b, "max": c})),
            },
            "result": { "time": m.time, "sha256": d.hashes.result },
        }));
    }
    let shared_mesh = pot.hashes.mesh == rans.hashes.mesh;
    if !shared_mesh {
        warnings.push("the potential and RANS cases are not on the same mesh".into());
    }
    let refinement: Vec<Value> = quantities
        .iter()
        .filter(|(n, _, _)| n.contains("mean velocity") || n.contains("pressure drop") || n.contains("peak speed"))
        .map(|(n, u, v)| json!({"quantity": n, "unit": u, "base": v[1], "fine": v[2], "change_percent": pct(v[2], v[1])}))
        .collect();
    let largest = refinement
        .iter()
        .filter_map(|r| r.get("change_percent").and_then(Value::as_f64))
        .fold(0.0, |a: f64, b| a.max(b.abs()));
    let payload = json!({
        "engine": { "name": "vortia-study", "version": env!("CARGO_PKG_VERSION") },
        "state": "current",
        "inputs": inputs,
        "geometry": {
            "extent_mm": [found.extent_mm.0, found.extent_mm.1],
            "boundaries": found.boundaries.iter().map(|b| json!({"name": b.name, "role": b.role.word(), "length_mm": b.length_mm, "edges": b.edges})).collect::<Vec<_>>(),
            "notes": found.notes,
        },
        "shared_mesh_potential_rans": shared_mesh,
        "cases": cases_json,
        "comparison": { "quantities": q_json, "common_sections_m": pot.measures.sections.iter().map(|s| s.x).collect::<Vec<_>>() },
        "mesh_refinement": {
            "base_cells": rans.cells, "fine_cells": fine.cells, "cell_size_ratio": settings.refinement,
            "largest_change_percent": largest,
            "quantities": refinement,
            "note": "two meshes give the change between them, not a grid convergence index (that needs three)",
        },
        "warnings": warnings,
        "exports": exports,
        "history": history,
    });
    let summary = summary_text(&payload, &done);
    note_summary(&results, &summary)?;
    // The manifest records the summary's digest too, so the record covers every file it names.
    let mut payload = payload;
    if let Some(map) = payload.as_object_mut() {
        let sum = hash::file(&results.join("summary.md"))?;
        if let Some(Value::Array(ex)) = map.get_mut("exports") {
            ex.push(json!({"file": "results/summary.md", "sha256": sum, "what": "the results in words, with the limits of the study"}));
        }
    }
    let text = seal(SCHEMA, payload);
    let manifest_path = dir.join(MANIFEST_FILE);
    std::fs::write(&manifest_path, text + "\n").map_err(|e| io_err("write", &manifest_path, e))?;
    Ok((summary, warnings))
}

fn note_summary(results: &Path, text: &str) -> Result<()> {
    let path = results.join("summary.md");
    std::fs::write(&path, text).map_err(|e| io_err("write", &path, e))
}

fn summary_text(p: &Value, done: &[Done]) -> String {
    let mut s = String::from("# Vortia CFD study\n\n");
    let num = |v: &Value| v.as_f64().map_or("n/a".to_owned(), |x| format!("{x:.4}"));
    let _ = writeln!(
        s,
        "Drawing `{}` (sha256 `{}`), speed {} m/s, kinematic viscosity {} m²/s.\n",
        pt(p, "/inputs/drawing").as_str().unwrap_or("?"),
        pt(p, "/inputs/drawing_sha256").as_str().unwrap_or("?"),
        num(pt(p, "/inputs/settings/speed")),
        pt(p, "/inputs/settings/viscosity")
    );
    s.push_str("## What was solved\n\n| Case | Physics (what actually ran) | Solver | Cells | Stopped because |\n|---|---|---|---|---|\n");
    for c in pt(p, "/cases").as_array().into_iter().flatten() {
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} |",
            pt(c, "/name").as_str().unwrap_or(""),
            pt(c, "/model").as_str().unwrap_or(""),
            pt(c, "/application").as_str().unwrap_or(""),
            pt(c, "/cells"),
            pt(c, "/run/stop_reason").as_str().unwrap_or("")
        );
    }
    s.push_str("\nThe potential-flow case is inviscid and irrotational, with pressure recovered from Bernoulli's equation. The RANS case includes viscous stresses, wall functions and turbulence. The comparison uses the base mesh and common sampling sections for both models.\n\n## Checks\n\n| Case | Mass balance | Monitored speed, last change | Mesh checks |\n|---|---|---|---|\n");
    for (c, d) in pt(p, "/cases").as_array().into_iter().flatten().zip(done) {
        let stable = pt(c, "/verification/monitored_last_change_relative")
            .as_f64()
            .map_or("n/a (direct solution)".to_owned(), |v| format!("{v:.2e}"));
        let _ = writeln!(
            s,
            "| {} | {:+.2e} % | {} | {} |",
            d.name,
            pt(c, "/verification/mass_balance_percent")
                .as_f64()
                .unwrap_or(f64::NAN),
            stable,
            if d.mesh_checks_ok { "pass" } else { "FAIL" }
        );
    }
    let _ = writeln!(
        s,
        "\n## Mesh refinement (RANS, {} → {} cells)\n",
        pt(p, "/mesh_refinement/base_cells"),
        pt(p, "/mesh_refinement/fine_cells")
    );
    s.push_str("| Quantity | Base mesh | Fine mesh | Change |\n|---|---|---|---|\n");
    for r in pt(p, "/mesh_refinement/quantities")
        .as_array()
        .into_iter()
        .flatten()
    {
        let _ = writeln!(
            s,
            "| {} ({}) | {} | {} | {} % |",
            r["quantity"].as_str().unwrap_or(""),
            r["unit"].as_str().unwrap_or(""),
            num(&r["base"]),
            num(&r["fine"]),
            r["change_percent"]
                .as_f64()
                .map_or("n/a".into(), |v| format!("{v:+.2}"))
        );
    }
    s.push_str("\nTwo meshes give the change between them. They do not give a grid convergence index, which needs three.\n");
    if let Some(w) = pt(p, "/warnings").as_array().filter(|w| !w.is_empty()) {
        s.push_str("\n## Warnings\n\n");
        for x in w {
            let _ = writeln!(s, "- {}", x.as_str().unwrap_or(""));
        }
    }
    s.push_str("\n## Limits\n\n- 2D, one cell deep; section integrals use cell-centred values, so they differ a little from the face fluxes the mass balance uses; the viscous run uses wall functions, so the first cell off a wall should sit at y+ above about 30 (its range is in each case's verification block).\n- Incompressible: the speed is kept below 100 m/s (Mach 0.3).\n- The potential solution has sharp-corner speed peaks that real flow does not have.\n- The digest in `study.json` detects a change to a file; it is not a signature or an approval.\n");
    s
}
