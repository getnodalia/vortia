// SPDX-License-Identifier: GPL-3.0-or-later
//! What a flow case gave: how its run went, and the numbers of its last time.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use vortia_core::Vec3;
use vortia_post::{Case, FieldValues, ForceReference, Over, TubeBankRead, Way};

use super::Done;
use super::input::{add, list, maybe_number, maybe_numbers, maybe_text, numbers, text};
use crate::app::CaseView;
use crate::residuals::Trouble;
use crate::session::Outcome;

/// How the run of a case stands.
pub(super) fn status(case: &CaseView) -> Value {
    let last: serde_json::Map<String, Value> = case
        .residuals
        .series
        .iter()
        .filter_map(|s| s.points.last().map(|(_, r)| (s.field.clone(), json!(r))))
        .collect();
    let run = if case.running() {
        json!(if case.stopping { "stopping" } else { "running" })
    } else {
        match &case.outcome {
            None => json!("not run since it was opened"),
            Some(Outcome::Done) => json!("finished"),
            Some(Outcome::Stopped) => json!("stopped"),
            Some(Outcome::Failed(why)) => json!({"failed": why}),
        }
    };
    let mut out = json!({"run": run, "residuals": last});
    if let Some(r) = &case.report {
        add(
            &mut out,
            "convergence",
            json!({
                "converged": r.is_converged(), "status": r.status, "iteration": r.time,
                "mass_error": r.global_mass, "equation_error": r.equation_error,
                "field_change": r.field_change,
            }),
        );
    }
    if let Some(trouble) = case.residuals.trouble() {
        add(&mut out, "trouble", json!(trouble_text(&trouble)));
    }
    if matches!(case.outcome, Some(Outcome::Failed(_))) {
        let tail: Vec<&String> = case.log.iter().rev().take(12).collect();
        add(
            &mut out,
            "log",
            json!(tail.into_iter().rev().collect::<Vec<_>>()),
        );
    }
    out
}

pub(super) fn trouble_text(trouble: &Trouble) -> String {
    match trouble {
        Trouble::NotANumber { field, step } => {
            format!("the residual of {field} is not a number at step {step}: the run is lost")
        }
        Trouble::Growing {
            field,
            step,
            residual,
            lowest,
        } => format!(
            "the residual of {field} is growing: {residual:.3e} at step {step}, after {lowest:.3e}"
        ),
    }
}

fn point(input: &Value, key: &str) -> Result<Vec3, String> {
    let [x, y, z] =
        maybe_numbers::<3>(input, key)?.ok_or_else(|| format!("\"{key}\" is missing"))?;
    Ok(Vec3::new(x, y, z))
}

fn said<E: ToString>(e: E) -> String {
    e.to_string()
}

/// Reads the results of `dir`. Slow on a large mesh: called off the UI thread.
pub(super) fn read(dir: &Path, input: &Value, status: Value) -> Result<Done, String> {
    let mut out = json!({"case": dir.display().to_string(), "status": status});
    let case = Case::open(dir).map_err(said)?;
    let time = match maybe_text(input, "time")? {
        Some(t) => t.to_owned(),
        None => case.latest_time().map_err(said)?,
    };
    let case = Arc::new(case).at_time(&time).map_err(said)?;
    add(&mut out, "time", json!(time));
    fields(&case, &time, input, &mut out)?;
    if let Ok(b) = case.mass_balance(&time) {
        let patches: Vec<Value> = b
            .patches
            .iter()
            .map(|(n, f)| json!({"patch": n, "out": f}))
            .collect();
        add(
            &mut out,
            "mass_balance",
            json!({"in": b.inflow(), "out": b.outflow(), "percent_off": b.percent(), "patches": patches}),
        );
    }
    if let Ok(a) = case.airfoil(&time) {
        add(
            &mut out,
            "airfoil",
            json!({"cl": a.cl, "cd": a.cd, "cm": a.cm,
            "cd_pressure": a.cd_pressure, "cd_viscous": a.cd_viscous}),
        );
    }
    if dir.join("constant").join("solid").is_dir()
        && let Ok(s) = vortia_solvers::conjugate::report(dir, &time)
    {
        add(
            &mut out,
            "solid",
            json!({"t_min": s.t_min, "t_mean": s.t_mean, "t_max": s.t_max,
            "wall_mean": s.wall_mean, "generated_w": s.generated, "heat_out_w": s.heat_out}),
        );
    }
    walls(&case, &time, input, &mut out)?;
    duct(&case, &time, &mut out);
    tube_bank(&case, &time, &mut out);
    rotors(&case, &time, &mut out);
    openings(&case, &time, &mut out);
    forces(&case, &time, input, &mut out)?;
    points(&case, &time, input, &mut out)?;
    Ok(Done {
        folder: None,
        value: out,
    })
}

fn fields(case: &Case, time: &str, input: &Value, out: &mut Value) -> Result<(), String> {
    let there = case.field_names(time).map_err(said)?;
    let asked = list(input, "fields")?;
    let wanted: Vec<&str> = if asked.is_empty() {
        ["U", "p", "T", "Ma", "k", "nut"]
            .into_iter()
            .filter(|f| there.iter().any(|t| t == f))
            .collect()
    } else {
        asked
            .iter()
            .map(|f| f.as_str().ok_or("\"fields\" is a list of names"))
            .collect::<Result<_, _>>()?
    };
    let mut told = serde_json::Map::new();
    for name in wanted.into_iter().take(20) {
        let r = case
            .report(time, name)
            .map_err(|e| format!("{name}: {e}. The fields written are {}", there.join(", ")))?;
        let patches: Vec<Value> = r
            .patches
            .iter()
            .take(40)
            .map(|p| {
                json!({"patch": p.name, "kind": p.kind, "average": p.stats.average,
                            "min": p.stats.min, "max": p.stats.max})
            })
            .collect();
        told.insert(
            name.to_owned(),
            json!({"average": r.volume.average, "min": r.volume.min, "max": r.volume.max,
                   "patches": patches}),
        );
    }
    add(out, "fields", Value::Object(told));
    add(out, "fields_written", json!(there));
    Ok(())
}

fn walls(case: &Case, time: &str, input: &Value, out: &mut Value) -> Result<(), String> {
    let asked = list(input, "walls")?;
    let mut told = Vec::new();
    for name in asked.iter().take(20) {
        let name = name.as_str().ok_or("\"walls\" is a list of patch names")?;
        let w = case.wall(time, name).map_err(said)?;
        let v = |v: Vec3| [v.x, v.y, v.z];
        told.push(json!({
            "patch": w.patch, "area_m2": w.area, "per_unit_density": w.kinematic,
            "y_plus": w.y_plus_range().map(|(lo, mean, hi)| json!({"min": lo, "mean": mean, "max": hi})),
            "mean_shear": v(w.mean_shear()), "viscous_force": v(w.viscous_force),
            "pressure_force": w.pressure_force.map(v), "heat_rate": w.heat_rate(),
        }));
    }
    if !told.is_empty() {
        add(out, "walls", json!(told));
    }
    Ok(())
}

/// The settled heat transfer and friction of a case that is a heated duct, beside the reference.
fn duct(case: &Case, time: &str, out: &mut Value) {
    use vortia_eng::thermal::{WallCondition, settled_duct};
    if time == "0" {
        return;
    }
    let Some(d) = case.duct_wall().and_then(|w| case.duct(time, w).ok()) else {
        return;
    };
    let Some(end) = d.developed() else {
        return;
    };
    let wall = if d.wall_is_isothermal() {
        WallCondition::ConstantTemperature
    } else {
        WallCondition::ConstantFlux
    };
    let reference = settled_duct(d.reynolds, d.prandtl, d.round, wall).map(|r| {
        json!({"nusselt": r.nusselt, "darcy_friction": r.friction,
            "from": if r.exact { "exact laminar solution" } else { "Gnielinski and Petukhov, smooth pipe" }})
    });
    add(
        out,
        "duct",
        json!({"reynolds": d.reynolds, "prandtl": d.prandtl, "y_plus_max": d.y_plus,
            "x": end.x, "nusselt": end.nusselt, "darcy_friction": end.friction,
            "bulk_temperature": end.bulk_temperature, "wall_temperature": end.wall_temperature,
            "reference": reference}),
    );
}

/// The heat transfer and the pressure drop of a case that is a bank of tubes, beside the
/// correlations.
fn tube_bank(case: &Case, time: &str, out: &mut Value) {
    if time == "0" {
        return;
    }
    let Some(b) = case
        .tube_bank_wall()
        .and_then(|w| case.tube_bank(time, w).ok())
    else {
        return;
    };
    let prandtl = b.heat.map(|h| h.prandtl);
    let known = vortia_eng::tube_bank::tube_bank(
        b.reynolds,
        prandtl.unwrap_or(f64::NAN),
        b.pitch_ratios(),
        b.staggered,
    );
    add(
        out,
        "tube_bank",
        json!({"staggered": b.staggered, "pitches_over_diameter": [b.pitch_ratios().0, b.pitch_ratios().1],
            "reynolds": b.reynolds, "speed_between_tubes": b.speeds.1, "y_plus_max": b.y_plus,
            "pressure_drop_per_row_over_dynamic": b.pressure_drop,
            "heat": b.heat.map(|h| json!({"nusselt": h.nusselt, "prandtl": h.prandtl,
                "bulk_in": h.bulk.0, "bulk_out": h.bulk.1, "tubes": h.wall_temperature})),
            "reference": {"nusselt_zukauskas": known.zukauskas, "nusselt_esdu": known.esdu,
                "pressure_drop_gaddis_gnielinski": known.pressure},
            "mean_over_seconds": match b.read { TubeBankRead::Mean(t) => Some(t), _ => None },
            "note": match b.read {
                TubeBankRead::Moment => "One moment of a flow that changes with time, not its mean: solve it for longer.",
                TubeBankRead::Steady if !b.staggered => "The references scatter by 15 to 25 %. In line, a steady flow reads low, down to half of them: unsteady 1 follows it in time.",
                _ if b.is_beyond_what_time_mends() => "The references scatter by 15 to 25 %. In line above a Reynolds number of about 50 000 the heat reads up to a third low and the pressure drop half, even followed in time.",
                _ => "The references scatter by 15 to 25 %." }}),
    );
}

/// The torque and the power of what turns.
fn rotors(case: &Case, time: &str, out: &mut Value) {
    if time == "0" {
        return;
    }
    let Ok(rotors) = case.rotors(time, None) else {
        return;
    };
    if rotors.is_empty() {
        return;
    }
    let walls = |walls: &[vortia_post::WallTorque]| -> Vec<Value> {
        let one = |w: &vortia_post::WallTorque| json!({"wall": w.patch, "pressure": w.pressure, "friction": w.friction});
        walls.iter().map(one).collect()
    };
    let told: Vec<Value> = rotors
        .iter()
        .map(|r| {
            json!({"zone": r.zone, "rad_per_s": r.speed, "diameter": r.diameter, "reynolds": r.reynolds(),
                "torque": r.torque(), "power": r.power(), "power_number": r.power_number(),
                "units": match (r.per_unit_density, r.is_two_dimensional()) {
                    (false, false) => "N m and W",
                    (false, true) => "N m and W for each metre along the axis",
                    (true, false) => "divided by the density, which the case does not say",
                    (true, true) => "for each metre along the axis, divided by the density, which the case does not say",
                },
                "torque_on_turning_walls": walls(&r.turning), "torque_on_still_walls": walls(&r.still),
                "exact_torque_between_cylinders": r.exact, "passages_the_mesh_stands_for": r.passages,
                "through": r.through.map(|t| json!({"flow_m3_per_s": t.flow, "total_pressure_rise_over_density": t.rise, "head_m": t.head(), "hydraulic_efficiency": r.efficiency()})),
                "pushed": r.pumped.map(|p| json!({"flow_m3_per_s": p.flow, "flow_number": r.flow_number(), "way": match p.way {
                    Way::Outwards => "outwards",
                    Way::Down => "down",
                    Way::Up => "up",
                    Way::Along => "along the axis",
                }})),
                "still_walls_take_more_than_the_rotor_gives_by": r.imbalance(),
                "torque_swings": r.swinging.map(|s| json!({"mean_of": match s.over {
                    Over::Iterations(n) => format!("the last {n} iterations"),
                    Over::Turn => "the last turn".to_owned(),
                }, "from": s.least, "to": s.most})),
                "note": "The blades stay where they are drawn (frozen rotor). A 2D section leaves out what a real impeller draws in from above and below, so its power is not that of the whole one."})
        })
        .collect();
    add(out, "rotors", json!(told));
}

/// What goes through each inlet and outlet.
fn openings(case: &Case, time: &str, out: &mut Value) {
    if time == "0" {
        return;
    }
    let Ok(r) = case.openings(time) else {
        return;
    };
    if r.openings.len() < 2 {
        return;
    }
    let each: Vec<Value> = r
        .openings
        .iter()
        .take(40)
        .map(|o| {
            json!({"name": o.name, "area": o.area, "flow_out": o.flux, "speed_out": o.speed,
                "pressure": o.pressure, "total_pressure": o.total_pressure,
                "temperature": o.temperature.map(|t| json!({"mean": t.mean, "min": t.min,
                    "max": t.max, "standard_deviation": t.spread}))})
        })
        .collect();
    add(
        out,
        "openings",
        json!({"each": each, "flow_in": if r.kinematic { "m³/s" } else { "kg/s" },
            "imbalance_percent": r.imbalance, "inflow_once_mixed": r.mixed_inflow(),
            "outflow_mean_temperature": r.mean_outflow()}),
    );
}

fn forces(case: &Case, time: &str, input: &Value, out: &mut Value) -> Result<(), String> {
    let Some(asked) = input.get("forces").filter(|f| !f.is_null()) else {
        return Ok(());
    };
    let patches: Vec<String> = list(asked, "patches")?
        .iter()
        .map(|p| {
            p.as_str()
                .map(str::to_owned)
                .ok_or("\"patches\" is a list of names")
        })
        .collect::<Result<_, _>>()?;
    if patches.is_empty() {
        return Err("\"forces\" needs its \"patches\"".to_owned());
    }
    let mut r = ForceReference {
        density: maybe_number(asked, "density")?,
        ..ForceReference::default()
    };
    for (key, slot) in [
        ("speed", &mut r.speed),
        ("area", &mut r.area),
        ("length", &mut r.length),
    ] {
        if let Some(v) = maybe_number(asked, key)? {
            *slot = v;
        }
    }
    for (key, slot) in [
        ("centre", &mut r.centre),
        ("drag", &mut r.drag),
        ("lift", &mut r.lift),
    ] {
        if asked.get(key).is_some_and(|v| !v.is_null()) {
            *slot = point(asked, key)?;
        }
    }
    let report = case.forces(time, &patches, &r).map_err(said)?;
    let told: Vec<Value> = report
        .metrics()
        .iter()
        .map(|m| json!({"what": m.title, "value": m.value, "unit": m.unit}))
        .collect();
    add(out, "forces", json!(told));
    Ok(())
}

fn points(case: &Case, time: &str, input: &Value, out: &mut Value) -> Result<(), String> {
    let mut told = Vec::new();
    for probe in list(input, "probes")?.iter().take(60) {
        let field = text(probe, "field")?;
        let at = point(probe, "at")?;
        let s = case.probe(time, field, at).map_err(said)?;
        told.push(json!({"field": field, "at": [at.x, at.y, at.z],
                         "inside": s.cell.is_some(), "value": s.value}));
    }
    if !told.is_empty() {
        add(out, "probes", json!(told));
    }
    if let Some(line) = input.get("line").filter(|l| !l.is_null()) {
        let field = text(line, "field")?;
        let (from, to) = (point(line, "from")?, point(line, "to")?);
        let count = maybe_number(line, "points")?
            .unwrap_or(21.0)
            .clamp(2.0, 200.0) as usize;
        if line.get("around").and_then(Value::as_bool) == Some(true) {
            let means = case
                .around_axis(time, field, from, to, count)
                .map_err(said)?;
            let row = |r: &vortia_post::Ring| json!({"distance": r.distance, "radius": r.radius, "height": r.height, "value": r.value});
            add(
                out,
                "line",
                json!({"field": field, "kind": if means.vector { "vector" } else { "scalar" },
                       "means": means.rings.iter().map(row).collect::<Vec<_>>()}),
            );
            return Ok(());
        }
        let (values, samples) = case
            .sample_line(time, field, from, to, count)
            .map_err(said)?;
        let kind = match values {
            FieldValues::Scalar(_) => "scalar",
            FieldValues::Vector(_) => "vector",
        };
        let row = |s: &vortia_post::Sample| json!({"distance": s.distance, "at": [s.point.x, s.point.y, s.point.z], "value": s.value});
        add(
            out,
            "line",
            json!({"field": field, "kind": kind,
                             "samples": samples.iter().map(row).collect::<Vec<_>>()}),
        );
    }
    Ok(())
}

/// The folder whose results are read, after checking what was asked for that needs no reading.
pub(super) fn folder(case: &CaseView, input: &Value) -> Result<PathBuf, String> {
    for probe in list(input, "probes")? {
        text(probe, "field")?;
        numbers::<3>(probe.get("at").unwrap_or(&Value::Null), "\"at\" of a probe")?;
    }
    Ok(case.dir.clone())
}
