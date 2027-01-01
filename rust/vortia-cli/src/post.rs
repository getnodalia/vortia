//! `probe`, `sample`, `streamline`, `patch`, `flux` and `volume`: looking into a case's
//! results from the command line, with the numbers OpenFOAM's `postProcess`
//! gives for the same files.

use std::process::ExitCode;
use std::sync::Arc;

use vortia_core::Vec3;
use vortia_post::{Case, Over, PatchStats, TubeBankRead, VolumeStats, Way};

use crate::{shown, usage_error};

/// Runs one of the five; `None` when `args` is not one of them.
pub fn run(args: &[&str]) -> Option<ExitCode> {
    Some(match args {
        ["probe", case, field, x, y, z, time @ ..] if time.len() <= 1 => point(&[x, y, z])
            .map_or_else(
                || usage_error("the point needs three numbers"),
                |p| finish(probe(case, field, p, time.first().copied())),
            ),
        [what @ ("sample" | "around"), case, field, a @ .., points]
            if a.len() == 6 || a.len() == 7 =>
        {
            // The last two words are the point count and an optional time.
            let (a, count, time) = if a.len() == 7 {
                (a.get(..6)?, *a.get(6)?, Some(*points))
            } else {
                (a, *points, None)
            };
            match (
                point(a.get(..3)?),
                point(a.get(3..6)?),
                count.parse::<usize>(),
            ) {
                (Some(start), Some(end), Ok(n)) => {
                    let read = if *what == "around" { around } else { sample };
                    finish(read(case, field, start, end, n, time))
                }
                _ => usage_error("the line needs two points and a number of points"),
            }
        }
        ["export", case, format, file, rest @ ..] => {
            let (time, fields) = match rest {
                [] => (None, &[][..]),
                [t, f @ ..] => (Some(*t), f),
            };
            finish(export(case, format, file, time, fields))
        }
        ["streamline", case, field, x, y, z, rest @ ..] => {
            let (backward, time) = match rest {
                [] => (false, None),
                ["-backward"] => (true, None),
                ["-backward", t] => (true, Some(*t)),
                [t] => (false, Some(*t)),
                _ => return Some(usage_error("wrong number of arguments")),
            };
            point(&[x, y, z]).map_or_else(
                || usage_error("the point needs three numbers"),
                |p| finish(streamline(case, field, p, backward, time)),
            )
        }
        ["solid", case, time @ ..] if time.len() <= 1 => finish(solid(case, time.first().copied())),
        ["patch", case, patch, field, time @ ..] if time.len() <= 1 => {
            finish(patch_stats(case, patch, field, time.first().copied()))
        }
        ["flux", case, patch, time @ ..] if time.len() <= 1 => {
            finish(flux(case, patch, time.first().copied()))
        }
        ["section", rest @ ..] => crate::section::run(rest),
        ["history", rest @ ..] => crate::forces::history(rest),
        ["forces", rest @ ..] => crate::forces::forces(rest),
        ["airfoil", rest @ ..] => crate::forces::airfoil(rest),
        ["convergence", rest @ ..] => crate::convergence::run(rest),
        ["compare", rest @ ..] => crate::forces::compare_reports(rest),
        ["balance", case, rest @ ..] if rest.len() <= 1 => {
            let window = match rest.first() {
                None => Ok(DEFAULT_WINDOW),
                Some(w) => w.parse::<usize>().ok().filter(|w| *w > 0).ok_or(()),
            };
            window.map_or_else(
                |_| usage_error("the window is a whole number of times above zero"),
                |window| finish(balance(case, window)),
            )
        }
        ["volume", case, field, time @ ..] if time.len() <= 1 => {
            finish(volume(case, field, time.first().copied()))
        }
        ["wall", case, patch, time @ ..] if time.len() <= 1 => {
            finish(wall(case, patch, time.first().copied()))
        }
        ["duct", case, patch, rest @ ..] => {
            let (time, csv) = match rest {
                [] => (None, None),
                ["-csv", file] => (None, Some(*file)),
                [time] if *time != "-csv" => (Some(*time), None),
                [time, "-csv", file] => (Some(*time), Some(*file)),
                _ => return Some(usage_error("wrong number of arguments")),
            };
            finish(duct(case, patch, time, csv))
        }
        ["openings", case, rest @ ..] => {
            let (time, csv) = match rest {
                [] => (None, None),
                ["-csv", file] => (None, Some(*file)),
                [time] if *time != "-csv" => (Some(*time), None),
                [time, "-csv", file] => (Some(*time), Some(*file)),
                _ => return Some(usage_error("wrong number of arguments")),
            };
            finish(openings(case, time, csv))
        }
        ["tube-bank", case, rest @ ..] => {
            let (time, csv) = match rest {
                [] => (None, None),
                ["-csv", file] => (None, Some(*file)),
                [time] if *time != "-csv" => (Some(*time), None),
                [time, "-csv", file] => (Some(*time), Some(*file)),
                _ => return Some(usage_error("wrong number of arguments")),
            };
            finish(tube_bank(case, time, csv))
        }
        ["rotor", case, rest @ ..] => {
            let mut wants = (None, None, None);
            let mut rest = rest.iter();
            while let Some(word) = rest.next() {
                match *word {
                    "-csv" => wants.1 = rest.next().copied(),
                    "-density" => match rest.next().and_then(|v| v.parse().ok()) {
                        Some(rho) => wants.2 = Some(rho),
                        None => return Some(usage_error("-density needs a number, in kg/m3")),
                    },
                    time if wants.0.is_none() && !time.starts_with('-') => wants.0 = Some(time),
                    _ => return Some(usage_error("wrong number of arguments")),
                }
            }
            finish(rotor(case, wants))
        }
        [
            "duct" | "openings" | "tube-bank" | "rotor" | "probe" | "sample" | "streamline"
            | "around" | "export" | "patch" | "flux" | "balance" | "volume" | "wall",
            ..,
        ] => usage_error("wrong number of arguments"),
        _ => return None,
    })
}

fn point(words: &[&str]) -> Option<Vec3> {
    let n: Vec<f64> = words
        .iter()
        .map(|w| w.parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()?;
    match n.as_slice() {
        [x, y, z] => Some(Vec3::new(*x, *y, *z)),
        _ => None,
    }
}

fn finish(result: Result<String, String>) -> ExitCode {
    match result {
        Ok(text) => {
            let _ = std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes());
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{}", shown(&e));
            ExitCode::FAILURE
        }
    }
}

fn open(case: &str, time: Option<&str>) -> Result<(Arc<Case>, String), String> {
    let case = Case::open(case).map_err(|e| e.to_string())?;
    let time = match time {
        Some(t) => t.to_owned(),
        None => case.latest_time().map_err(|e| e.to_string())?,
    };
    let case = Arc::new(case).at_time(&time).map_err(|e| e.to_string())?;
    Ok((case, time))
}

fn numbers(values: &[f64]) -> String {
    let parts: Vec<String> = values.iter().map(|v| format!("{:e}", v + 0.0)).collect();
    if let [one] = parts.as_slice() {
        one.clone()
    } else {
        format!("({})", parts.join(" "))
    }
}

fn probe(case: &str, field: &str, at: Vec3, time: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let s = case.probe(&time, field, at).map_err(|e| e.to_string())?;
    match s.cell {
        Some(cell) => Ok(format!(
            "Time {}  {}  cell {cell}  {}\n",
            shown(&time),
            shown(field),
            numbers(&s.value)
        )),
        None => Err(format!(
            "the point ({:e} {:e} {:e}) is outside the mesh",
            at.x, at.y, at.z
        )),
    }
}

fn sample(
    case: &str,
    field: &str,
    start: Vec3,
    end: Vec3,
    points: usize,
    time: Option<&str>,
) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let (values, samples) = case
        .sample_line(&time, field, start, end, points)
        .map_err(|e| e.to_string())?;
    Ok(vortia_post::line_csv(field, &values, &samples))
}

fn around(
    case: &str,
    field: &str,
    start: Vec3,
    end: Vec3,
    points: usize,
    time: Option<&str>,
) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let means = case
        .around_axis(&time, field, start, end, points)
        .map_err(|e| e.to_string())?;
    Ok(means.csv(field))
}

fn streamline(
    case: &str,
    field: &str,
    seed: Vec3,
    backward: bool,
    time: Option<&str>,
) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let line = case
        .streamline(&time, field, seed, backward, 10_000)
        .map_err(|e| e.to_string())?;
    let mut out = String::from("x,y,z,speed\n");
    for (p, s) in line.points.iter().zip(&line.speeds) {
        out.push_str(&format!("{:e},{:e},{:e},{:e}\n", p.x, p.y, p.z, s));
    }
    fail!("the line ended at {}", end_name(line.end));
    Ok(out)
}

fn export(
    case: &str,
    format: &str,
    file: &str,
    time: Option<&str>,
    fields: &[&str],
) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let fields: Vec<String> = fields.iter().map(|f| (*f).to_owned()).collect();
    let text = match format {
        "csv" => case.cells_csv(&time, &fields),
        "vtu" => case.vtu(&time, &fields),
        other => {
            return Err(format!("the format is csv or vtu, not '{}'", shown(other)));
        }
    }
    .map_err(|e| e.to_string())?;
    std::fs::write(file, &text).map_err(|e| format!("could not write {}: {e}", shown(file)))?;
    Ok(format!(
        "Wrote {} ({} bytes) from time {}\n",
        shown(file),
        text.len(),
        shown(&time)
    ))
}

fn end_name(end: vortia_post::StreamlineEnd) -> &'static str {
    match end {
        vortia_post::StreamlineEnd::Boundary => "the boundary",
        vortia_post::StreamlineEnd::Stagnation => "a stagnation point",
        vortia_post::StreamlineEnd::Length => "its length limit",
    }
}

fn patch_stats(case: &str, patch: &str, field: &str, time: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let s: PatchStats = case
        .patch_stats(&time, field, patch)
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "Time {}  patch {}  {}\n    faces    {}\n    area     {:e}\n    integral {}\n    average  {}\n    min      {}\n    max      {}\n",
        shown(&time),
        shown(patch),
        shown(field),
        s.faces,
        s.area,
        numbers(&s.integral),
        numbers(&s.average),
        numbers(&s.min),
        numbers(&s.max),
    ))
}

fn flux(case: &str, patch: &str, time: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let q = case.flux(&time, patch).map_err(|e| e.to_string())?;
    Ok(format!(
        "Time {}  patch {}  flux {q:e}  (positive out of the domain)\n",
        shown(&time),
        shown(patch)
    ))
}

/// How many of the last times `balance` looks at unless told.
const DEFAULT_WINDOW: usize = 10;

fn balance(case: &str, window: usize) -> Result<String, String> {
    let case = Case::open(case).map_err(|e| e.to_string())?;
    let h = case
        .mass_balance_history(window)
        .map_err(|e| e.to_string())?;
    let mut text = format!(
        "Mass balance over {} time(s), {} to {}\n  mean |net| {:.4} %   worst {:.4} %\n  at {}: in {:e}  out {:e}  net {:e} ({:+.4} %)\n",
        h.samples,
        shown(&h.first),
        shown(&h.last),
        h.mean_abs_percent,
        h.max_abs_percent,
        shown(&h.latest.time),
        h.latest.inflow(),
        h.latest.outflow(),
        h.latest.net(),
        h.latest.percent(),
    );
    for (patch, q) in &h.latest.patches {
        text.push_str(&format!("    {} {q:e}\n", shown(patch)));
    }
    Ok(text)
}

fn volume(case: &str, field: &str, time: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let s: VolumeStats = case.volume_stats(&time, field).map_err(|e| e.to_string())?;
    Ok(format!(
        "Time {}  {}\n    cells    {}\n    volume   {:e}\n    integral {}\n    average  {}\n    min      {}\n    max      {}\n",
        shown(&time),
        shown(field),
        s.cells,
        s.volume,
        numbers(&s.integral),
        numbers(&s.average),
        numbers(&s.min),
        numbers(&s.max),
    ))
}

/// The solid of a conjugate heat transfer case: its temperatures and the heat through its wall.
fn solid(case: &str, time: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let r = vortia_solvers::conjugate::report(case.path(), &time).map_err(|e| e.to_string())?;
    Ok(format!(
        "Time {}  solid ({} cells, {:e} m3, k {} W/mK)\n    temperature     min {:.4} mean {:.4} max {:.4} K\n    wall            area {:e} m2, mean temperature {:.4} K\n    heat generated  {:e} W\n    heat out        {:e} W through the wall\n",
        shown(&time),
        r.cells,
        r.volume,
        r.conductivity,
        r.t_min,
        r.t_mean,
        r.t_max,
        r.wall_area,
        r.wall_mean,
        r.generated,
        r.heat_out,
    ))
}

fn wall(case: &str, patch: &str, time: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    let w = case.wall(&time, patch).map_err(|e| e.to_string())?;
    let (stress, force) = if w.kinematic {
        ("m2/s2, per unit density", "m3/s2, per unit density")
    } else {
        ("Pa", "N")
    };
    let mut out = format!(
        "Time {}  patch {}\n    area            {:e}\n    mean shear      {} {stress}\n    viscous force   {} {force}\n",
        shown(&time),
        shown(patch),
        w.area,
        numbers(&[w.mean_shear().x, w.mean_shear().y, w.mean_shear().z]),
        numbers(&[w.viscous_force.x, w.viscous_force.y, w.viscous_force.z]),
    );
    if let Some(f) = w.pressure_force {
        out.push_str(&format!(
            "    pressure force  {} {force}\n",
            numbers(&[f.x, f.y, f.z])
        ));
    }
    if let Some((low, mean, high)) = w.y_plus_range() {
        out.push_str(&format!(
            "    y+              min {low:.4} mean {mean:.4} max {high:.4}\n"
        ));
    }
    if let (Some(rate), Some(q)) = (w.heat_rate(), &w.heat_flux) {
        let (lo, hi) = q
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), v| {
                (l.min(*v), h.max(*v))
            });
        // An incompressible flow carries heat per unit of ρ Cp.
        let (power, flux) = if w.kinematic {
            ("K m3/s", "K m/s")
        } else {
            ("W", "W/m2")
        };
        out.push_str(&format!(
            "    heat into fluid {rate:e} {power}  (flux {lo:e} to {hi:e} {flux})\n"
        ));
    }
    Ok(out)
}

/// The Nusselt number and the friction along a duct, and beside them what the correlations of a
/// developed flow give.
fn duct(case: &str, patch: &str, time: Option<&str>, csv: Option<&str>) -> Result<String, String> {
    const ROWS: usize = 10;
    let (case, time) = open(case, time)?;
    if time.as_str() == "0" {
        return Err(format!(
            "{} holds only its starting fields: solve it first",
            case.path().display()
        ));
    }
    let d = case.duct(&time, patch).map_err(|e| e.to_string())?;
    let mut out = format!(
        "Time {}  patch {}\n    hydraulic diameter {:.6} m, Reynolds number {:.4e}, Prandtl number {}, y+ up to {:.3}\n    {:>10}  {:>10}  {:>10}  {:>10}  {:>10}\n",
        shown(&time),
        shown(patch),
        d.hydraulic_diameter,
        d.reynolds,
        d.prandtl,
        d.y_plus,
        "x/D",
        "T fluid",
        "T wall",
        "Nu",
        "f"
    );
    let start = case.bounds().min.x;
    let mut row = |s: &vortia_post::DuctStation| {
        out.push_str(&format!(
            "    {:>10.3}  {:>10.3}  {:>10.3}  {:>10.3}  {:>10.5}\n",
            (s.x - start) / d.hydraulic_diameter,
            s.bulk_temperature,
            s.wall_temperature,
            s.nusselt,
            s.friction
        ));
    };
    let every = d.stations.len().div_ceil(ROWS).max(1);
    d.stations.iter().step_by(every).for_each(&mut row);
    if let Some(end) = d.developed() {
        out.push_str(&format!(
            "Developed, at x/D = {:.1}: Nu {:.3}, f {:.5}\n",
            (end.x - start) / d.hydraulic_diameter,
            end.nusselt,
            end.friction,
        ));
        out.push_str(&match reference(&d) {
            Some((settled, source)) => {
                let off = |found: f64, value: f64| 100.0 * (found / value - 1.0);
                let nusselt = settled.nusselt.map_or_else(String::new, |nu| {
                    format!("Nu {nu:.3} ({:+.1} %), ", off(end.nusselt, nu))
                });
                format!(
                    "{source}: {nusselt}f {:.5} ({:+.1} %)\n",
                    settled.friction,
                    off(end.friction, settled.friction)
                )
            }
            None => "Between Reynolds numbers of 2300 and 3000 a duct is neither laminar nor turbulent: no correlation holds there\n".to_owned(),
        });
    }
    if d.is_between_wall_treatments() {
        out.push_str("The first cells are neither inside the layer at the wall (y+ up to 5) nor beyond it (30 or more): the heat and the friction can read 20 % low\n");
    }
    if let Some((nu, f)) = d.still_changing()
        && !(nu.abs() < 0.02 && f.abs() < 0.02)
    {
        out.push_str(&format!(
            "The flow has not settled along the duct: over the last part Nu still changes by {:.1} % and f by {:.1} %; a longer duct is needed to compare\n",
            100.0 * nu.abs(),
            100.0 * f.abs()
        ));
    }
    if let Some(file) = csv {
        std::fs::write(file, d.csv()).map_err(|e| format!("{file}: {e}"))?;
        out.push_str(&format!("Wrote {file}\n"));
    }
    Ok(out)
}

/// The heat transfer and the pressure drop of a bank of tubes, and beside them what the
/// correlations give.
fn tube_bank(case: &str, time: Option<&str>, csv: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    if time.as_str() == "0" {
        return Err(format!(
            "{} holds only its starting fields: solve it first",
            case.path().display()
        ));
    }
    let tubes = case.tube_bank_wall().ok_or_else(|| {
        "this case is not one period of a bank of tubes: it needs a round wall, two cyclic sides \
         and two more that are cyclic or symmetry planes"
            .to_owned()
    })?;
    let b = case.tube_bank(&time, tubes).map_err(|e| e.to_string())?;
    let (across, along) = b.pitch_ratios();
    let arrangement = if b.staggered { "staggered" } else { "in line" };
    let mut out = format!(
        "Time {}  {arrangement}, pitches {across:.3} x {along:.3} diameters of {:.6} m, rows in the period: {}\n    speed {:.5e} m/s, between the tubes {:.5e} m/s, Reynolds number {:.4e}, y+ up to {:.3}\n",
        shown(&time),
        b.diameter,
        b.rows,
        b.speeds.0,
        b.speeds.1,
        b.reynolds,
        b.y_plus,
    );
    let prandtl = b.heat.map_or(f64::NAN, |h| h.prandtl);
    let known = vortia_eng::tube_bank::tube_bank(b.reynolds, prandtl, (across, along), b.staggered);
    let off = |found: f64, value: f64| 100.0 * (found / value - 1.0);
    if let Some(h) = b.heat {
        out.push_str(&format!(
            "    fluid {:.3} K in, {:.3} K out, tubes {:.3} K, Prandtl number {}\nNu {:.3}\n",
            h.bulk.0, h.bulk.1, h.wall_temperature, h.prandtl, h.nusselt
        ));
        for (name, value) in [("Zukauskas", known.zukauskas), ("ESDU 73031", known.esdu)] {
            if let Some(nu) = value {
                out.push_str(&format!(
                    "    {name}: {nu:.3} ({:+.1} %)\n",
                    off(h.nusselt, nu)
                ));
            }
        }
    }
    out.push_str(&format!(
        "Pressure drop of a row: {:.4} of rho U^2/2\n",
        b.pressure_drop
    ));
    if let Some(drop) = known.pressure {
        out.push_str(&format!(
            "    Gaddis and Gnielinski: {drop:.4} ({:+.1} %)\n",
            off(b.pressure_drop, drop)
        ));
    }
    match b.read {
        TubeBankRead::Mean(time) => {
            out.push_str(&format!("Mean over {time:.4} s of the flow\n"));
        }
        TubeBankRead::Moment => out.push_str(MOMENT),
        TubeBankRead::Steady if !b.staggered => out.push_str(IN_LINE),
        TubeBankRead::Steady => {}
    }
    if b.is_beyond_what_time_mends() {
        out.push_str("Tubes in line above a Reynolds number of about 50 000: even followed in time, the heat can read a third low and the pressure drop half of what is measured\n");
    }
    if b.y_plus > 5.0 {
        out.push_str(WALL_FUNCTIONS);
    }
    if let Some(file) = csv {
        std::fs::write(file, b.csv()).map_err(|e| format!("{file}: {e}"))?;
        out.push_str(&format!("Wrote {file}\n"));
    }
    Ok(out)
}

/// The torque and the power of what turns.
fn rotor(
    case: &str,
    (time, csv, density): (Option<&str>, Option<&str>, Option<f64>),
) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    if time.as_str() == "0" {
        return Err(format!(
            "{} holds only its starting fields: solve it first",
            case.path().display()
        ));
    }
    let rotors = case.rotors(&time, density).map_err(|e| e.to_string())?;
    if rotors.is_empty() {
        return Err(
            "nothing turns in this case: no zone of cells does, nor any wall by itself".into(),
        );
    }
    let mut out = format!("Time {}\n", shown(&time));
    for r in &rotors {
        let turns = r.speed * 30.0 / std::f64::consts::PI;
        out.push_str(&format!(
            "{}  {turns:.6} rpm, diameter {:.6} m",
            r.zone, r.diameter
        ));
        if let Some(reynolds) = r.reynolds() {
            out.push_str(&format!(", Reynolds number {reynolds:.4e}"));
        }
        if r.passages > 1 {
            out.push_str(&format!(
                "\n    one part of {} is solved, and it repeats round the axis: the figures are those of all of them",
                r.passages
            ));
        }
        let (torque, power) = match (r.per_unit_density, r.is_two_dimensional()) {
            (false, false) => ("N m", "W"),
            (false, true) => ("N m per metre", "W per metre"),
            (true, false) => ("m5/s2 (over the density)", "m5/s3 (over the density)"),
            (true, true) => (
                "m4/s2 (a metre, over the density)",
                "m4/s3 (a metre, over the density)",
            ),
        };
        out.push_str(&format!(
            "\n    torque to turn it {:.6e} {torque}\n    power {:.6e} {power}\n",
            r.torque(),
            r.power()
        ));
        if let Some(s) = r.swinging {
            let over = match s.over {
                Over::Iterations(n) => format!("{n} iterations"),
                Over::Turn => "turn".to_owned(),
            };
            out.push_str(&format!(
                "    a mean of the last {over}, in which the torque went from {:.4e} to {:.4e}\n",
                s.least, s.most
            ));
        }
        if let Some(number) = r.power_number() {
            let over = if r.is_two_dimensional() {
                "rho N^3 D^4"
            } else {
                "rho N^3 D^5"
            };
            out.push_str(&format!("    power number {number:.5} (over {over})\n"));
        }
        if let (Some(p), Some(number)) = (r.pumped, r.flow_number()) {
            let way = match p.way {
                Way::Outwards => "outwards",
                Way::Down => "downwards",
                Way::Up => "upwards",
                Way::Along => "along its axis",
            };
            out.push_str(&format!(
                "    it pushes {:.5e} m3/s {way}, a flow number of {number:.5} (over N D^3)\n",
                p.flow
            ));
        }
        if let Some(t) = r.through {
            let (flow, rise, gain) = (
                if r.is_two_dimensional() {
                    "m2/s (a metre)"
                } else {
                    "m3/s"
                },
                r.density.filter(|_| !r.per_unit_density),
                if t.rise < 0.0 { "falls" } else { "rises" },
            );
            let (rise, unit) = match rise {
                Some(density) => (t.rise * density, "Pa"),
                None => (t.rise, "m2/s2"),
            };
            out.push_str(&format!(
                "    {:.5e} {flow} go through and their total pressure {gain} {:.5e} {unit}, a head of {:.4} m\n",
                t.flow,
                rise.abs(),
                t.head().abs()
            ));
            if let Some(part) = r.efficiency() {
                out.push_str(&format!(
                    "    hydraulic efficiency {:.1} %, without what leaks or rubs outside the case\n",
                    100.0 * part
                ));
            }
        }
        for (walls, does) in [(&r.turning, "turns"), (&r.still, "stands still")] {
            for w in walls {
                out.push_str(&format!(
                    "    {} {does}: pressure {:.5e}, friction {:.5e}\n",
                    w.patch, w.pressure, w.friction
                ));
            }
        }
        if let Some(exact) = r.exact {
            out.push_str(&format!(
                "    exact between two cylinders: {exact:.6e} ({:+.1} %)\n",
                100.0 * (r.torque() / exact - 1.0)
            ));
        }
        if let Some(off) = r.imbalance() {
            out.push_str(&format!(
                "    what stands still takes {:.2} % {} than what the rotor gives\n",
                100.0 * off.abs(),
                if off < 0.0 { "less" } else { "more" }
            ));
        }
    }
    if let Some(file) = csv {
        let table: String = rotors
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let csv = r.csv();
                let head = csv.find('\n').filter(|_| i > 0).map_or(0, |n| n + 1);
                csv.get(head..).unwrap_or_default().to_owned()
            })
            .collect();
        std::fs::write(file, table).map_err(|e| format!("{file}: {e}"))?;
        out.push_str(&format!("Wrote {file}\n"));
    }
    Ok(out)
}

/// What goes through each inlet and outlet.
fn openings(case: &str, time: Option<&str>, csv: Option<&str>) -> Result<String, String> {
    let (case, time) = open(case, time)?;
    if time.as_str() == "0" {
        return Err(format!(
            "{} holds only its starting fields: solve it first",
            case.path().display()
        ));
    }
    let report = case.openings(&time).map_err(|e| e.to_string())?;
    let (flow, pressure) = if report.kinematic {
        ("m3/s", "m2/s2")
    } else {
        ("kg/s", "Pa")
    };
    let mut out = format!("Time {}\n", shown(&time));
    for o in &report.openings {
        let way = if o.flux < 0.0 { "in" } else { "out" };
        out.push_str(&format!(
            "{}\n    {way}: {:.5e} {flow} at {:.4} m/s through {:.5e} m2\n    pressure {:.5e} {pressure}\n",
            o.name,
            o.flux.abs(),
            o.speed.abs(),
            o.area,
            o.pressure
        ));
        if let Some(total) = o.total_pressure {
            out.push_str(&format!("    total pressure {total:.5e} {pressure}\n"));
        }
        if let Some(t) = o.temperature {
            out.push_str(&format!(
                "    temperature {:.3} K, from {:.3} to {:.3}, spread {:.3}\n",
                t.mean, t.min, t.max, t.spread
            ));
        }
    }
    out.push_str(&format!("In against out: {:+.4} %\n", report.imbalance));
    if let (Some(mixed), Some(left)) = (report.mixed_inflow(), report.mean_outflow()) {
        out.push_str(&format!(
            "What comes in would mix to {mixed:.3} K and what leaves is at {left:.3} K\n"
        ));
    }
    if let Some(file) = csv {
        std::fs::write(file, report.csv()).map_err(|e| format!("{file}: {e}"))?;
        out.push_str(&format!("Wrote {file}\n"));
    }
    Ok(out)
}

/// Why the results of tubes with wall functions are off.
const WALL_FUNCTIONS: &str = "Wall functions do not find well where the flow leaves a round tube: the heat can read 40 % low and the pressure drop 40 % high. Use y-plus=1\n";

/// Why the results of tubes in line read low.
const IN_LINE: &str = "Tubes in line: a steady flow runs straight between them and leaves still fluid behind each. In a real bank it swings and mixes, so the heat and the pressure drop can read half of what is measured. `unsteady=1` follows the flow in time\n";

/// Why one moment of a flow in time is no result.
const MOMENT: &str = "This is one moment of a flow that changes with time, not its mean: solve it for longer, until it averages\n";

/// The settled duct `d` is compared with, and whose numbers they are.
fn reference(d: &vortia_post::DuctReport) -> Option<(vortia_eng::thermal::DuctReference, &str)> {
    use vortia_eng::thermal::{WallCondition, settled_duct};
    let wall = if d.wall_is_isothermal() {
        WallCondition::ConstantTemperature
    } else {
        WallCondition::ConstantFlux
    };
    let found = settled_duct(d.reynolds, d.prandtl, d.round, wall)?;
    let source = match (found.exact, d.round) {
        (true, true) => "Laminar in a round pipe, exact",
        (true, false) => "Laminar between plates, exact",
        (false, _) => "Gnielinski and Petukhov, smooth pipe",
    };
    Some((found, source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_needs_three_finite_numbers() {
        assert_eq!(point(&["1", "2", "3"]), Some(Vec3::new(1.0, 2.0, 3.0)));
        assert_eq!(point(&["1", "2"]), None);
        assert_eq!(point(&["1", "nan", "3"]), None);
        assert_eq!(point(&["1", "inf", "3"]), None);
    }

    #[test]
    fn other_commands_are_not_taken() {
        assert!(run(&["solve", "case"]).is_none());
    }
}
