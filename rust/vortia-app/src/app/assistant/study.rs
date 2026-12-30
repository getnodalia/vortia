// SPDX-License-Identifier: GPL-3.0-or-later
//! Heat, stress and solid studies as tools: a plate or a piece described in millimetres, solved
//! on the page of its module, and the numbers it gave.

use eframe::egui::Context;
use serde_json::{Value, json};
use vortia_fem::prism;

use super::input::{
    MM, entries, flag, maybe_mm, maybe_number, maybe_numbers, maybe_text, number, numbers, sketch,
    text,
};
use crate::app::VortiaApp;
use crate::drawn_plate::{self, MAX_LINES};
use crate::heat::Fineness;
use crate::project::{self, Study};
use crate::{heat, solids, stress};

/// What can be asked of the page on screen: a study of a plate or of a solid.
pub(super) fn plate(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
    let study = match text(input, "kind")? {
        "heat" => Study::Heat(heat_setup(input)?),
        "stress" => Study::Stress(stress_setup(input)?),
        _ => return Err("\"kind\" is heat or stress".to_owned()),
    };
    app.show_study(study, None);
    Ok(json!({"solving": true, "next": "study_results gives the numbers when it is solved"}))
}

pub(super) fn solid(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
    let setup = solid_setup(input)?;
    app.show_study(Study::Solids(setup), None);
    Ok(json!({"solving": true, "next": "study_results gives the numbers when it is solved"}))
}

fn fineness(input: &Value) -> Result<Fineness, String> {
    match maybe_text(input, "fineness")? {
        None | Some("medium") => Ok(Fineness::Medium),
        Some("coarse") => Ok(Fineness::Coarse),
        Some("fine") => Ok(Fineness::Fine),
        Some(_) => Err("\"fineness\" is coarse, medium or fine".to_owned()),
    }
}

/// The place of a material in a table by its name, or the end of it for one of its own.
fn material(input: &Value, names: &[&str]) -> Result<usize, String> {
    match input.get("material") {
        None | Some(Value::Null) => Err(format!(
            "\"material\" is missing: {}, or an object with its properties",
            names.join(", ")
        )),
        Some(Value::Object(_)) => Ok(names.len()),
        Some(Value::String(word)) => names
            .iter()
            .position(|n| n.eq_ignore_ascii_case(word.trim()))
            .ok_or_else(|| {
                format!(
                    "there is no material \"{word}\": {}, or an object with its properties",
                    names.join(", ")
                )
            }),
        Some(_) => Err("\"material\" is a name or an object".to_owned()),
    }
}

/// An elastic material of the engineer's own, in GPa and MPa, and its yield.
fn elastic(input: &Value) -> Result<Option<(vortia_fem::elasticity::Material, f64)>, String> {
    let Some(own) = input.get("material").filter(|m| m.is_object()) else {
        return Ok(None);
    };
    let material = vortia_fem::elasticity::Material {
        young: number(own, "young_gpa")? * 1e9,
        poisson: number(own, "poisson")?,
        density: number(own, "density")?,
    };
    Ok(Some((material, number(own, "yield_mpa")? * 1e6)))
}

/// The rectangle of a call, or the drawing it brings.
struct Shape {
    width: f64,
    height: f64,
    hole: heat::Hole,
    hole_at: [f64; 2],
    hole_size: f64,
    drawn: Option<vortia_sketch::Sketch>,
    /// Each line's name and its length in metres.
    lines: Vec<(String, f64)>,
}

fn lengths(loops: &vortia_sketch::Loops) -> Vec<(String, f64)> {
    drawn_plate::names(loops)
        .into_iter()
        .map(|name| {
            let long: f64 = loops
                .iter()
                .flatten()
                .filter(|e| e.patch == name)
                .flat_map(|e| e.points.iter().zip(e.points.iter().skip(1)))
                .map(|(a, b)| (b.0 - a.0).hypot(b.1 - a.1) * MM)
                .sum();
            (name, long)
        })
        .collect()
}

fn few_lines(lines: &[(String, f64)]) -> Result<(), String> {
    if lines.len() > MAX_LINES {
        return Err(format!(
            "the outline has {} names and a study takes {MAX_LINES}: give the edges with the same \
             condition the same name",
            lines.len()
        ));
    }
    Ok(())
}

fn shape(input: &Value) -> Result<Shape, String> {
    if let Some(drawn) = sketch(input)? {
        let loops = drawn_plate::loops(&drawn)?;
        let lines = lengths(&loops);
        few_lines(&lines)?;
        let [x0, y0, x1, y1] = drawn_plate::bounds(&loops).ok_or("the outline is empty")?;
        return Ok(Shape {
            width: x1 - x0,
            height: y1 - y0,
            hole: heat::Hole::None,
            hole_at: [0.0; 2],
            hole_size: 0.0,
            drawn: Some(drawn),
            lines,
        });
    }
    let side = |key: &str| {
        maybe_mm(input, key)?
            .ok_or_else(|| "give \"width_mm\" and \"height_mm\", or an \"outline\"".to_owned())
    };
    let (width, height) = (side("width_mm")?, side("height_mm")?);
    let mut out = Shape {
        width,
        height,
        hole: heat::Hole::None,
        hole_at: [width / 2.0, height / 2.0],
        hole_size: width.min(height) / 8.0,
        drawn: None,
        lines: heat::EDGES
            .iter()
            .zip([width, height, width, height])
            .map(|(name, long)| ((*name).to_owned(), long))
            .collect(),
    };
    if let Some(hole) = input.get("hole").filter(|h| !h.is_null()) {
        let across = maybe_mm(hole, "size_mm")?.ok_or("the hole needs \"size_mm\"")?;
        out.hole_size = across / 2.0;
        if let Some([x, y]) = maybe_numbers(hole, "centre_mm")? {
            out.hole_at = [x * MM, y * MM];
        }
        let around = match maybe_text(hole, "shape")? {
            None | Some("round") => {
                out.hole = heat::Hole::Round;
                std::f64::consts::PI * across
            }
            Some("square") => {
                out.hole = heat::Hole::Square;
                4.0 * across
            }
            Some(_) => return Err("the \"shape\" of the hole is round or square".to_owned()),
        };
        out.lines.push((heat::HOLE.to_owned(), around));
    }
    Ok(out)
}

/// The condition the call gives each line, `default` for the ones it leaves out. `read` is given
/// the area of the line, for a force to be spread over.
fn conditions<T: Copy>(
    input: &Value,
    lines: &[(String, f64)],
    default: T,
    read: impl Fn(&Value, f64) -> Result<T, String>,
) -> Result<Vec<(String, T)>, String> {
    let mut out: Vec<(String, T)> = lines.iter().map(|(n, _)| (n.clone(), default)).collect();
    for (name, value) in entries(input, "conditions")? {
        let area = lines.iter().find(|(n, _)| n == name).map(|(_, a)| *a);
        let slot = out.iter_mut().find(|(n, _)| n == name);
        let (Some(area), Some((_, slot))) = (area, slot) else {
            let names: Vec<&str> = lines.iter().map(|(n, _)| n.as_str()).collect();
            return Err(format!(
                "there is no \"{name}\" to put a condition on: there are {}",
                names.join(", ")
            ));
        };
        *slot = read(value, area).map_err(|why| format!("the condition of \"{name}\": {why}"))?;
    }
    Ok(out)
}

/// The five conditions of the rectangle, in the page's order.
fn five<T: Copy>(lines: &[(String, T)], default: T) -> [T; 5] {
    std::array::from_fn(|i| lines.get(i).map_or(default, |(_, c)| *c))
}

/// Whether the page took the setup as it was given: it moves a number it cannot take to the
/// nearest one it can, and a study of something else than what was asked would be a wrong answer.
fn taken(pairs: &[(&str, f64, f64)], conditions: bool) -> Result<(), String> {
    for (what, asked, kept) in pairs {
        if (asked - kept).abs() > 1e-9 * asked.abs().max(1e-9) {
            return Err(format!(
                "{what} is {asked} and the study can only take {kept}"
            ));
        }
    }
    if conditions {
        Ok(())
    } else {
        Err("a condition has a number out of the range the study takes".to_owned())
    }
}

/// Whether two lists give each name the same condition.
fn same<T: PartialEq>(a: &[(String, T)], b: &[(String, T)]) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(n, c)| b.iter().any(|(m, d)| n == m && c == d))
}

fn heat_setup(input: &Value) -> Result<heat::Setup, String> {
    let shape = shape(input)?;
    let thickness = maybe_mm(input, "thickness_mm")?.ok_or("\"thickness_mm\" is missing")?;
    let names: Vec<&str> = heat::MATERIALS.iter().map(|(n, _)| *n).collect();
    let mut setup = heat::Setup {
        thickness,
        material: material(input, &names)?,
        fineness: fineness(input)?,
        source: maybe_number(input, "source_w_m3")?.unwrap_or(0.0),
        ..heat::Setup::default()
    };
    if let Some(own) = input.get("material").filter(|m| m.is_object()) {
        setup.custom = vortia_fem::heat::Material {
            conductivity: number(own, "conductivity")?,
            density: number(own, "density")?,
            specific_heat: number(own, "specific_heat")?,
        };
    }
    setup.transient = false;
    if let Some(run) = input.get("transient").filter(|t| !t.is_null()) {
        setup.transient = true;
        setup.initial = number(run, "initial")?;
        setup.duration = number(run, "duration_s")?;
        if let Some(steps) = maybe_number(run, "steps")? {
            setup.steps = steps.clamp(1.0, 10_000.0) as usize;
        }
    }
    let spread: Vec<(String, f64)> = shape
        .lines
        .iter()
        .map(|(n, l)| (n.clone(), l * thickness))
        .collect();
    let insulated = vortia_fem::heat::Condition::Insulated;
    let lines = conditions(input, &spread, insulated, |v, area| {
        if text(v, "kind")? == "power" {
            let watts = number(v, "watts")?;
            return Ok(vortia_fem::heat::Condition::Flux(watts / area));
        }
        project::heat_condition_from(v)
    })?;
    (setup.width, setup.height) = (shape.width, shape.height);
    (setup.hole, setup.hole_at, setup.hole_size) = (shape.hole, shape.hole_at, shape.hole_size);
    setup.conditions = five(&lines, insulated);
    setup.line_conditions = if shape.drawn.is_some() {
        lines
    } else {
        Vec::new()
    };
    setup.drawn = shape.drawn;
    let asked = setup.clone();
    setup.normalise();
    let mut pairs = vec![
        ("the thickness (m)", asked.thickness, setup.thickness),
        ("the source (W/m³)", asked.source, setup.source),
    ];
    if asked.drawn.is_none() {
        pairs.extend(plate_pairs(
            [asked.width, asked.height, asked.hole_size],
            asked.hole_at,
            [setup.width, setup.height, setup.hole_size],
            setup.hole_at,
        ));
    }
    if asked.material == heat::MATERIALS.len() {
        let (a, k) = (asked.custom, setup.custom);
        pairs.push(("the conductivity", a.conductivity, k.conductivity));
        pairs.push(("the density", a.density, k.density));
        pairs.push(("the specific heat", a.specific_heat, k.specific_heat));
    }
    if asked.transient {
        pairs.push(("the initial temperature", asked.initial, setup.initial));
        pairs.push(("the duration (s)", asked.duration, setup.duration));
        pairs.push(("the steps", asked.steps as f64, setup.steps as f64));
    }
    let kept = same(&asked.line_conditions, &setup.line_conditions)
        && asked.conditions == setup.conditions;
    taken(&pairs, kept)?;
    Ok(setup)
}

/// The sides and the hole of a rectangle, asked for and kept.
fn plate_pairs(
    asked: [f64; 3],
    asked_at: [f64; 2],
    kept: [f64; 3],
    kept_at: [f64; 2],
) -> [(&'static str, f64, f64); 5] {
    [
        ("the width (m)", asked[0], kept[0]),
        ("the height (m)", asked[1], kept[1]),
        ("half the size of the hole (m)", asked[2], kept[2]),
        ("the x of the hole (m)", asked_at[0], kept_at[0]),
        ("the y of the hole (m)", asked_at[1], kept_at[1]),
    ]
}

fn elastic_pairs(
    asked: &vortia_fem::elasticity::Material,
    kept: &vortia_fem::elasticity::Material,
    yields: (f64, f64),
) -> [(&'static str, f64, f64); 4] {
    [
        ("Young's modulus (Pa)", asked.young, kept.young),
        ("Poisson's ratio", asked.poisson, kept.poisson),
        ("the density", asked.density, kept.density),
        ("the yield (Pa)", yields.0, yields.1),
    ]
}

fn stress_setup(input: &Value) -> Result<stress::Setup, String> {
    use vortia_fem::elasticity::{Condition, Kind};
    let shape = shape(input)?;
    let thickness = maybe_mm(input, "thickness_mm")?.ok_or("\"thickness_mm\" is missing")?;
    let names: Vec<&str> = stress::MATERIALS.iter().map(|(n, _, _)| *n).collect();
    let mut setup = stress::Setup {
        thickness,
        material: material(input, &names)?,
        fineness: fineness(input)?,
        gravity: flag(input, "gravity", false)?,
        kind: if flag(input, "plane_strain", false)? {
            Kind::PlaneStrain
        } else {
            Kind::PlaneStress
        },
        ..stress::Setup::default()
    };
    if let Some((own, yields)) = elastic(input)? {
        setup.custom = own;
        setup.custom_yield = yields;
    }
    let spread: Vec<(String, f64)> = shape
        .lines
        .iter()
        .map(|(n, l)| (n.clone(), l * thickness))
        .collect();
    let lines = conditions(input, &spread, Condition::Free, |v, area| {
        match text(v, "kind")? {
            "fixed" => Ok(Condition::FIXED),
            "force" => Ok(Condition::Traction {
                tx: maybe_number(v, "fx")?.unwrap_or(0.0) / area,
                ty: maybe_number(v, "fy")?.unwrap_or(0.0) / area,
            }),
            _ => project::stress_condition_from(v),
        }
    })?;
    (setup.width, setup.height) = (shape.width, shape.height);
    (setup.hole, setup.hole_at, setup.hole_size) = (shape.hole, shape.hole_at, shape.hole_size);
    setup.conditions = five(&lines, Condition::Free);
    setup.line_conditions = if shape.drawn.is_some() {
        lines
    } else {
        Vec::new()
    };
    setup.drawn = shape.drawn;
    let asked = setup.clone();
    setup.normalise();
    let mut pairs = vec![("the thickness (m)", asked.thickness, setup.thickness)];
    if asked.drawn.is_none() {
        pairs.extend(plate_pairs(
            [asked.width, asked.height, asked.hole_size],
            asked.hole_at,
            [setup.width, setup.height, setup.hole_size],
            setup.hole_at,
        ));
    }
    if asked.material == stress::MATERIALS.len() {
        let yields = (asked.custom_yield, setup.custom_yield);
        pairs.extend(elastic_pairs(&asked.custom, &setup.custom, yields));
    }
    let kept = same(&asked.line_conditions, &setup.line_conditions)
        && asked.conditions == setup.conditions;
    taken(&pairs, kept)?;
    Ok(setup)
}

/// The names the faces of a block go by, in the page's order.
const SIDES: [&str; 6] = ["-x", "+x", "-y", "+y", "-z", "+z"];

fn solid_setup(input: &Value) -> Result<solids::Setup, String> {
    use solids::Condition;
    let names: Vec<&str> = stress::MATERIALS.iter().map(|(n, _, _)| *n).collect();
    let mut setup = solids::Setup {
        material: material(input, &names)?,
        fineness: fineness(input)?,
        gravity: flag(input, "gravity", false)?,
        quadratic: flag(input, "quadratic", true)?,
        piece: None,
        imported: None,
        ..solids::Setup::default()
    };
    if let Some((own, yields)) = elastic(input)? {
        setup.custom = own;
        setup.custom_yield = yields;
    }
    let read = |v: &Value, area: f64| {
        if text(v, "kind")? == "force" {
            let force: [f64; 3] = numbers(
                v.get("value").unwrap_or(&Value::Null),
                "the \"value\" of a force, in newtons,",
            )?;
            return Ok(Condition::Traction(force.map(|f| f / area)));
        }
        project::face_condition_from(v)
    };
    let mut pairs = Vec::new();
    let kept;
    if let Some(drawn) = sketch(input)? {
        let depth = maybe_mm(input, "depth_mm")?.ok_or("an outline needs \"depth_mm\"")?;
        let loops = drawn_plate::loops(&drawn)?;
        let mut faces: Vec<(String, f64)> = lengths(&loops)
            .into_iter()
            .map(|(n, l)| (n, l * depth))
            .collect();
        few_lines(&faces)?;
        let section = section_area(&loops);
        faces.push((prism::BOTTOM.to_owned(), section));
        faces.push((prism::TOP.to_owned(), section));
        let conditions = conditions(input, &faces, Condition::Free, read)?;
        setup.faces = [Condition::Free; 6];
        setup.piece = Some(solids::Piece {
            sketch: drawn,
            depth,
            conditions: conditions.clone(),
        });
        setup.normalise();
        let piece = setup.piece.as_ref().ok_or("the piece was not made")?;
        pairs.push(("the depth (m)", depth, piece.depth));
        kept = same(&conditions, &piece.conditions);
    } else {
        let size: [f64; 3] =
            maybe_numbers(input, "size_mm")?.ok_or("give \"size_mm\", or an \"outline\"")?;
        let size = size.map(|s| s * MM);
        let [x, y, z] = size;
        let faces: Vec<(String, f64)> = SIDES
            .iter()
            .zip([y * z, y * z, x * z, x * z, x * y, x * y])
            .map(|(n, a)| ((*n).to_owned(), a))
            .collect();
        let conditions = conditions(input, &faces, Condition::Free, read)?;
        setup.size = size;
        setup.faces =
            std::array::from_fn(|i| conditions.get(i).map_or(Condition::Free, |(_, c)| *c));
        let asked = setup.clone();
        setup.normalise();
        for (what, a, k) in [
            ("the size along x (m)", asked.size[0], setup.size[0]),
            ("the size along y (m)", asked.size[1], setup.size[1]),
            ("the size along z (m)", asked.size[2], setup.size[2]),
        ] {
            pairs.push((what, a, k));
        }
        kept = asked.faces == setup.faces;
    }
    if let Some((own, yields)) = elastic(input)? {
        pairs.extend(elastic_pairs(
            &own,
            &setup.custom,
            (yields, setup.custom_yield),
        ));
    }
    taken(&pairs, kept)?;
    Ok(setup)
}

/// The area inside the outline and outside the holes, in m².
fn section_area(loops: &vortia_sketch::Loops) -> f64 {
    let mut total = 0.0;
    for (i, ring) in loops.iter().enumerate() {
        let twice: f64 = ring
            .iter()
            .flat_map(|e| e.points.iter().zip(e.points.iter().skip(1)))
            .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
            .sum();
        let area = twice.abs() / 2.0 * MM * MM;
        total += if i == 0 { area } else { -area };
    }
    total
}

/// Runs the page a step on. True when it is no longer solving and what it says is of the study it
/// shows, so the call that reads it does not get the numbers of the one before.
pub(super) fn settled(app: &mut VortiaApp, ctx: &Context) -> bool {
    if let Some(page) = &mut app.heat {
        page.tick(ctx);
        return !page.solving();
    }
    if let Some(page) = &mut app.stress {
        page.tick(ctx);
        return !page.solving();
    }
    if let Some(page) = &mut app.solids {
        page.tick(ctx);
        return !page.solving();
    }
    true
}

fn largest(values: impl Iterator<Item = f64>) -> Option<(usize, f64)> {
    values
        .enumerate()
        .filter(|(_, v)| v.is_finite())
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

fn at_mm<const N: usize>(points: &[[f64; N]], index: usize) -> Value {
    points.get(index).map_or(Value::Null, |p| {
        json!(p.iter().map(|v| v / MM).collect::<Vec<_>>())
    })
}

fn nearest<const N: usize>(points: &[[f64; N]], q: [f64; N]) -> Option<usize> {
    let far = |p: &[f64; N]| -> f64 { p.iter().zip(&q).map(|(a, b)| (a - b) * (a - b)).sum() };
    largest(points.iter().map(|p| -far(p))).map(|(i, _)| i)
}

const UNSOLVED: &str = "there is no solved study on screen: study_plate or study_solid makes one";

/// The numbers of the study on screen, and its values at the points asked for.
pub(super) fn results(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
    let probes = super::input::list(input, "probes_mm")?;
    if probes.len() > 50 {
        return Err("ask for 50 points at most".to_owned());
    }
    if let Some(page) = &app.heat {
        return match &page.outcome {
            heat::Outcome::Solved(s) => heat_results(s, probes),
            heat::Outcome::Failed(why) => Err(why.clone()),
            _ => Err(UNSOLVED.to_owned()),
        };
    }
    if let Some(page) = &app.stress {
        return match &page.outcome {
            stress::Outcome::Solved(s) => stress_results(s, probes),
            stress::Outcome::Failed(why) => Err(why.clone()),
            _ => Err(UNSOLVED.to_owned()),
        };
    }
    if let Some(page) = &app.solids {
        return match &page.outcome {
            solids::Outcome::Solved(s) => solid_results(s, probes),
            solids::Outcome::Failed(why) => Err(why.clone()),
            _ => Err(UNSOLVED.to_owned()),
        };
    }
    Err(UNSOLVED.to_owned())
}

fn heat_results(s: &heat::Solved, probes: &[Value]) -> Result<Value, String> {
    let sol = &s.solution;
    let hot = largest(sol.temperature.iter().copied());
    let cold = largest(sol.temperature.iter().map(|t| -t));
    let mut at = Vec::new();
    for p in probes {
        let [x, y] = numbers::<2>(p, "a point of \"probes_mm\"")?;
        let value = sol.temperature_at(x * MM, y * MM);
        at.push(json!({"at_mm": [x, y], "temperature": value, "inside": value.is_some()}));
    }
    let balance = sol.balance.as_ref().map(|b| {
        let lines: Vec<Value> = b
            .boundaries
            .iter()
            .map(|b| json!({"line": b.name, "heat_in_w": b.heat}))
            .collect();
        json!({"generated_w": b.generated, "lines": lines, "imbalance_w": b.imbalance})
    });
    Ok(json!({
        "study": "heat",
        "transient": s.setup.transient,
        "time_s": s.setup.transient.then_some(s.setup.duration),
        "highest": hot.map(|(i, t)| json!({"temperature": t, "at_mm": at_mm(&sol.points, i)})),
        "lowest": cold.map(|(i, t)| json!({"temperature": -t, "at_mm": at_mm(&sol.points, i)})),
        "largest_flux_w_m2": s.flux_peak,
        "balance": balance,
        "mesh": {"points": sol.points.len(), "triangles": sol.triangles.len()},
        "probes": at,
    }))
}

fn stress_results(s: &stress::Solved, probes: &[Value]) -> Result<Value, String> {
    let sol = &s.solution;
    let centres: Vec<[f64; 2]> = sol
        .triangles
        .iter()
        .map(|t| {
            let sum = t
                .iter()
                .filter_map(|i| sol.points.get(*i))
                .fold([0.0; 2], |a, p| [a[0] + p[0], a[1] + p[1]]);
            sum.map(|v| v / 3.0)
        })
        .collect();
    let worst = largest(sol.von_mises.iter().copied());
    let moved = largest(sol.displacement.iter().map(|d| d[0].hypot(d[1])));
    let mut at = Vec::new();
    for p in probes {
        let [x, y] = numbers::<2>(p, "a point of \"probes_mm\"")?;
        let q = [x * MM, y * MM];
        let d = sol.displacement_at(q[0], q[1]);
        let near = nearest(&sol.points, q).and_then(|i| sol.nodal_von_mises.get(i));
        at.push(json!({
            "at_mm": [x, y], "inside": d.is_some(),
            "displacement_mm": d.map(|d| d.map(|v| v / MM)),
            "von_mises_mpa": d.and(near).map(|v| v / 1e6),
        }));
    }
    let held: Vec<Value> = sol
        .reactions
        .iter()
        .map(|r| json!({"line": r.name, "force_n": r.force}))
        .collect();
    Ok(json!({
        "study": "stress",
        "largest_von_mises": worst.map(|(i, v)| json!({"mpa": v / 1e6, "at_mm": at_mm(&centres, i)})),
        "principal_mpa": {"highest": sol.max_principal / 1e6, "lowest": sol.min_principal / 1e6},
        "yield_mpa": s.setup.yield_strength() / 1e6,
        "safety_factor": s.safety(),
        "largest_displacement": moved.map(|(i, v)| json!({"mm": v / MM, "at_mm": at_mm(&sol.points, i)})),
        "reactions": held,
        "imbalance_n": sol.imbalance,
        "applied_n": sol.load_scale,
        "mesh": {"points": sol.points.len(), "triangles": sol.triangles.len()},
        "probes": at,
    }))
}

fn solid_results(s: &solids::Solved, probes: &[Value]) -> Result<Value, String> {
    let sol = &s.solution;
    let length = |d: &[f64; 3]| d.iter().map(|v| v * v).sum::<f64>().sqrt();
    let centres: Vec<[f64; 3]> = sol
        .tets
        .iter()
        .map(|t| {
            let sum = t
                .iter()
                .filter_map(|i| sol.nodes.get(*i))
                .fold([0.0; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
            sum.map(|v| v / 4.0)
        })
        .collect();
    let worst = largest(sol.von_mises.iter().copied());
    let moved = largest(sol.displacement.iter().map(length));
    let mut at = Vec::new();
    for p in probes {
        let mm = numbers::<3>(p, "a point of \"probes_mm\"")?;
        let near = nearest(&sol.nodes, mm.map(|v| v * MM));
        let moved = near.and_then(|i| sol.displacement.get(i));
        let tet = nearest(&centres, mm.map(|v| v * MM)).and_then(|i| sol.von_mises.get(i));
        at.push(json!({
            "asked_mm": mm,
            "node_mm": near.map(|i| at_mm(&sol.nodes, i)),
            "displacement_mm": moved.map(|d| d.map(|v| v / MM)),
            "von_mises_mpa": tet.map(|v| v / 1e6),
        }));
    }
    Ok(json!({
        "study": "solid",
        "largest_von_mises": worst.map(|(i, v)| json!({"mpa": v / 1e6, "at_mm": at_mm(&centres, i)})),
        "principal_mpa": {"highest": s.max_tension / 1e6, "lowest": -s.max_compression.abs() / 1e6},
        "yield_mpa": s.setup.yield_strength() / 1e6,
        "safety_factor": s.safety(),
        "largest_displacement": moved.map(|(i, v)| json!({"mm": v / MM, "at_mm": at_mm(&sol.nodes, i)})),
        "applied_n": sol.applied,
        "reactions_n": sol.reactions,
        "mass_kg": s.mass(),
        "volume_m3": sol.volume,
        "mesh": {"nodes": sol.nodes.len(), "tetrahedra": sol.tets.len(), "quadratic": s.setup.quadratic},
        "probes": at,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::tests::app;
    use super::*;

    /// Runs the page until it has an answer. Two minutes at least: an unoptimised build on a busy
    /// machine takes more than twenty seconds for a solid.
    fn answer(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
        let ctx = Context::default();
        for _ in 0..12_000 {
            if settled(app, &ctx) {
                return results(app, input);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err("it did not finish".to_owned())
    }

    fn near(value: &Value, expected: f64, share: f64) {
        let v = value.as_f64().unwrap_or(f64::NAN);
        assert!(
            (v - expected).abs() <= share * expected.abs(),
            "{v} against {expected}"
        );
    }

    #[test]
    fn a_force_on_a_plate_is_the_reaction_of_its_support() {
        let mut app = app();
        plate(
            &mut app,
            &json!({"kind": "stress", "width_mm": 200, "height_mm": 50, "thickness_mm": 5,
                    "material": "steel", "conditions": {
                        "left": {"kind": "fixed"},
                        "right": {"kind": "force", "fx": 25_000}}}),
        )
        .unwrap();
        let out = answer(&mut app, &json!({"probes_mm": [[100, 25], [900, 0]]})).unwrap();
        near(&out["reactions"][0]["force_n"][0], -25_000.0, 1e-6);
        // 25 kN over 250 mm² is 100 MPa away from the wall.
        near(&out["probes"][0]["von_mises_mpa"], 100.0, 0.02);
        assert_eq!(out["probes"][1]["inside"], false);
        assert!(out["safety_factor"].as_f64().unwrap() > 1.0);
    }

    #[test]
    fn a_drawn_plate_conducts_what_goes_in() {
        let mut app = app();
        plate(
            &mut app,
            &json!({"kind": "heat", "thickness_mm": 10,
                    "outline": [{"at": [0, 0], "name": "base"}, {"at": [100, 0], "name": "hot"},
                                {"at": [100, 40], "name": "base2"}, {"at": [0, 40], "name": "cold"}],
                    "material": {"conductivity": 50, "density": 7800, "specific_heat": 460},
                    "conditions": {"hot": {"kind": "power", "watts": 20},
                                   "cold": {"kind": "temperature", "value": 20}}}),
        )
        .unwrap();
        let out = answer(&mut app, &json!({})).unwrap();
        // q L / k with q = 20 W over 400 mm²: 50000 * 0.1 / 50 = 100 K.
        near(&out["highest"]["temperature"], 120.0, 1e-3);
        assert_eq!(app.heat.as_ref().unwrap().setup.line_conditions.len(), 4);
    }

    #[test]
    fn a_solid_carries_its_force_and_says_what_it_weighs() {
        let mut app = app();
        solid(
            &mut app,
            &json!({"size_mm": [300, 40, 40], "material": "Steel", "fineness": "coarse",
                    "conditions": {"-x": {"kind": "fixed"},
                                   "+x": {"kind": "force", "value": [0, 0, -1000]}}}),
        )
        .unwrap();
        let out = answer(&mut app, &json!({"probes_mm": [[300, 20, 20]]})).unwrap();
        near(&out["reactions_n"][2], 1000.0, 1e-4);
        // P L³ / 3 E I, with I = 40⁴/12 mm⁴, and a little shear.
        let bend = 1000.0 * 300f64.powi(3) / (3.0 * 210e3 * 40f64.powi(4) / 12.0);
        near(&out["largest_displacement"]["mm"], bend, 0.05);
    }

    #[test]
    fn a_drawn_piece_takes_a_force_on_an_edge_and_on_its_top() {
        let mut app = app();
        let piece = json!({"outline": [{"at": [0, 0], "name": "side"}, [60, 0], [60, 40], [0, 40]],
            "holes": [{"centre": [30, 20], "radius": 8}], "depth_mm": 20, "material": "steel",
            "fineness": "coarse", "conditions": {
                "@bottom": {"kind": "fixed"}, "@top": {"kind": "force", "value": [0, 0, -5000]}}});
        solid(&mut app, &piece).unwrap();
        let out = answer(&mut app, &json!({})).unwrap();
        near(&out["reactions_n"][2], 5000.0, 0.01);
        near(
            &out["volume_m3"],
            (2400.0 - std::f64::consts::PI * 64.0) * 20.0 * 1e-9,
            0.01,
        );
    }

    #[test]
    fn what_a_study_cannot_take_is_an_error_and_changes_nothing() {
        let mut app = app();
        let good = json!({"kind": "stress", "width_mm": 200, "height_mm": 50, "thickness_mm": 5,
                          "material": "steel"});
        for (key, value, words) in [
            ("kind", json!("magic"), "heat or stress"),
            ("material", json!("cheese"), "Steel, Aluminium"),
            ("material", json!({"young_gpa": 1}), "poisson"),
            ("width_mm", json!(1e9), "can only take"),
            ("width_mm", json!(-1), "above zero"),
            ("hole", json!({"size_mm": 400}), "can only take"),
            (
                "conditions",
                json!({"top left": {"kind": "fixed"}}),
                "there are bottom",
            ),
            (
                "conditions",
                json!({"top": {"kind": "glue"}}),
                "unknown condition",
            ),
            (
                "conditions",
                json!({"top": {"kind": "pressure", "value": 1e40}}),
                "out of the range",
            ),
        ] {
            let mut input = good.clone();
            input[key] = value;
            let message = plate(&mut app, &input).unwrap_err();
            assert!(message.contains(words), "{key}: {message}");
        }
        assert!(app.stress.is_none() && app.heat.is_none());
        assert!(solid(&mut app, &json!({"material": "steel"})).is_err());
        assert!(
            results(&mut app, &json!({}))
                .unwrap_err()
                .contains("study_plate")
        );
        // With nothing holding it, the solver says so.
        plate(&mut app, &good).unwrap();
        assert!(answer(&mut app, &json!({})).is_err());
    }
}
