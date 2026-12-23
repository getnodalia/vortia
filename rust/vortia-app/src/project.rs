// SPDX-License-Identifier: GPL-3.0-or-later
//! The project file of a study that is not a flow case: a plate in heat or stress, or a solid.
//! One JSON document says which module it belongs to and what the person chose. Results are not
//! kept: the same choices give the same answer. A mesh imported from a deck stays in its deck.

use std::path::Path;

use serde_json::{Map, Value, json};
use vortia_fem::{
    Condition as HeatCondition, ElasticCondition as StressCondition, ElasticKind, ElasticMaterial,
    Material as HeatMaterial,
};
use vortia_sketch::Sketch;

use crate::heat::{self, Fineness, Hole};
use crate::solids;
use crate::stress;

const FORMAT: &str = "vortia-study";
const VERSION: u64 = 1;
/// The most a project file may weigh; a drawing is far below it.
const MAX_BYTES: u64 = 4 << 20;

/// The extension of each module's study files, so a list can tell them apart without reading them.
pub const EXTENSIONS: [(&str, &str); 3] = [
    ("heat", "vheat"),
    ("stress", "vstress"),
    ("solids", "vsolid"),
];

/// The extension of a module's study files.
pub fn extension(module: &str) -> &'static str {
    EXTENSIONS
        .iter()
        .find(|(m, _)| *m == module)
        .map_or("vheat", |(_, e)| e)
}

/// Whether the path names a study file of any module.
pub fn is_study(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|(_, x)| e.eq_ignore_ascii_case(x)))
}

/// What a study file holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Study {
    Heat(heat::Setup),
    Stress(stress::Setup),
    Solids(solids::Setup),
}

impl Study {
    pub fn module(&self) -> &'static str {
        match self {
            Study::Heat(_) => "heat",
            Study::Stress(_) => "stress",
            Study::Solids(_) => "solids",
        }
    }

    pub fn to_json(&self) -> Result<Value, String> {
        let setup = match self {
            Study::Heat(s) => heat_to(s),
            Study::Stress(s) => stress_to(s),
            Study::Solids(s) => solids_to(s)?,
        };
        Ok(json!({
            "format": FORMAT,
            "version": VERSION,
            "module": self.module(),
            "setup": setup,
        }))
    }

    pub fn from_json(v: &Value) -> Result<Self, String> {
        if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
            return Err("this is not a Vortia study".to_owned());
        }
        if v.get("version").and_then(Value::as_u64) != Some(VERSION) {
            return Err("this study was written by another version of Vortia".to_owned());
        }
        let setup = object(v, "setup")?;
        match v.get("module").and_then(Value::as_str) {
            Some("heat") => heat_from(setup).map(Study::Heat),
            Some("stress") => stress_from(setup).map(Study::Stress),
            Some("solids") => solids_from(setup).map(Study::Solids),
            _ => Err("the study names no module Vortia has".to_owned()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.to_json()?).map_err(|e| e.to_string())?;
        vortia_foamfile::write::atomic(path, format!("{text}\n").as_bytes())
            .map_err(|e| e.to_string())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if size > MAX_BYTES {
            return Err("the file is too large to be a study".to_owned());
        }
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        Self::from_json(&value)
    }
}

fn object<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key)
        .filter(|x| x.is_object())
        .ok_or_else(|| format!("\"{key}\" is missing"))
}

fn number(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("\"{key}\" is not a number"))
}

fn flag(v: &Value, key: &str) -> Result<bool, String> {
    v.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("\"{key}\" is not true or false"))
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("\"{key}\" is not a word"))
}

fn index(v: &Value, key: &str) -> Result<usize, String> {
    v.get(key)
        .and_then(Value::as_u64)
        .and_then(|x| usize::try_from(x).ok())
        .ok_or_else(|| format!("\"{key}\" is not a whole number"))
}

fn numbers<const N: usize>(v: &Value, key: &str) -> Result<[f64; N], String> {
    let list: Vec<f64> = v
        .get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    <[f64; N]>::try_from(list).map_err(|_| format!("\"{key}\" needs {N} numbers"))
}

/// Reads exactly `N` entries of the list `key`.
fn list<const N: usize, T>(
    v: &Value,
    key: &str,
    read: impl Fn(&Value) -> Result<T, String>,
) -> Result<[T; N], String> {
    let items = v
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("\"{key}\" is missing"))?;
    let read: Vec<T> = items.iter().map(read).collect::<Result<_, _>>()?;
    <[T; N]>::try_from(read).map_err(|_| format!("\"{key}\" needs {N} entries"))
}

/// Reads the conditions that go with the names of a drawing's edges.
fn named<T>(
    v: &Value,
    key: &str,
    read: impl Fn(&Value) -> Result<T, String>,
) -> Result<Vec<(String, T)>, String> {
    let Some(items) = v.get(key).and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    items
        .iter()
        .map(|item| {
            Ok((
                text(item, "line")?.to_owned(),
                read(object(item, "condition")?)?,
            ))
        })
        .collect()
}

fn named_to<T: Copy>(lines: &[(String, T)], write: impl Fn(T) -> Value) -> Value {
    lines
        .iter()
        .map(|(line, c)| json!({"line": line, "condition": write(*c)}))
        .collect()
}

fn sketch_to(sketch: Option<&Sketch>) -> Value {
    sketch.map_or(Value::Null, Sketch::to_json)
}

fn sketch_from(v: &Value, key: &str) -> Result<Option<Sketch>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(s) => Sketch::from_json(s).map(Some).map_err(|e| e.to_string()),
    }
}

fn hole_to(h: Hole) -> &'static str {
    match h {
        Hole::None => "none",
        Hole::Round => "round",
        Hole::Square => "square",
    }
}

fn hole_from(v: &Value) -> Result<Hole, String> {
    match text(v, "hole")? {
        "none" => Ok(Hole::None),
        "round" => Ok(Hole::Round),
        "square" => Ok(Hole::Square),
        other => Err(format!("unknown hole \"{other}\"")),
    }
}

fn fineness_to(f: Fineness) -> &'static str {
    match f {
        Fineness::Coarse => "coarse",
        Fineness::Medium => "medium",
        Fineness::Fine => "fine",
    }
}

fn fineness_from(v: &Value) -> Result<Fineness, String> {
    match text(v, "fineness")? {
        "coarse" => Ok(Fineness::Coarse),
        "medium" => Ok(Fineness::Medium),
        "fine" => Ok(Fineness::Fine),
        other => Err(format!("unknown fineness \"{other}\"")),
    }
}

fn heat_condition_to(c: HeatCondition) -> Value {
    match c {
        HeatCondition::Insulated => json!({"kind": "insulated"}),
        HeatCondition::Temperature(t) => json!({"kind": "temperature", "value": t}),
        HeatCondition::Flux(q) => json!({"kind": "flux", "value": q}),
        HeatCondition::Convection { h, ambient } => {
            json!({"kind": "convection", "h": h, "ambient": ambient})
        }
    }
}

pub(crate) fn heat_condition_from(v: &Value) -> Result<HeatCondition, String> {
    Ok(match text(v, "kind")? {
        "insulated" => HeatCondition::Insulated,
        "temperature" => HeatCondition::Temperature(number(v, "value")?),
        "flux" => HeatCondition::Flux(number(v, "value")?),
        "convection" => HeatCondition::Convection {
            h: number(v, "h")?,
            ambient: number(v, "ambient")?,
        },
        other => return Err(format!("unknown condition \"{other}\"")),
    })
}

fn heat_to(s: &heat::Setup) -> Value {
    json!({
        "width": s.width,
        "height": s.height,
        "thickness": s.thickness,
        "hole": hole_to(s.hole),
        "holeAt": s.hole_at,
        "holeSize": s.hole_size,
        "material": s.material,
        "custom": {
            "conductivity": s.custom.conductivity,
            "density": s.custom.density,
            "specificHeat": s.custom.specific_heat,
        },
        "source": s.source,
        "conditions": s.conditions.map(heat_condition_to),
        "drawn": sketch_to(s.drawn.as_ref()),
        "lines": named_to(&s.line_conditions, heat_condition_to),
        "fineness": fineness_to(s.fineness),
        "transient": s.transient,
        "initial": s.initial,
        "duration": s.duration,
        "steps": s.steps,
    })
}

fn heat_from(v: &Value) -> Result<heat::Setup, String> {
    let custom = object(v, "custom")?;
    let mut setup = heat::Setup {
        width: number(v, "width")?,
        height: number(v, "height")?,
        thickness: number(v, "thickness")?,
        hole: hole_from(v)?,
        hole_at: numbers(v, "holeAt")?,
        hole_size: number(v, "holeSize")?,
        material: index(v, "material")?,
        custom: HeatMaterial {
            conductivity: number(custom, "conductivity")?,
            density: number(custom, "density")?,
            specific_heat: number(custom, "specificHeat")?,
        },
        source: number(v, "source")?,
        conditions: list(v, "conditions", heat_condition_from)?,
        drawn: sketch_from(v, "drawn")?,
        line_conditions: named(v, "lines", heat_condition_from)?,
        fineness: fineness_from(v)?,
        transient: flag(v, "transient")?,
        initial: number(v, "initial")?,
        duration: number(v, "duration")?,
        steps: index(v, "steps")?,
    };
    setup.normalise();
    Ok(setup)
}

fn stress_condition_to(c: StressCondition) -> Value {
    match c {
        StressCondition::Free => json!({"kind": "free"}),
        StressCondition::Support { ux, uy } => json!({"kind": "support", "ux": ux, "uy": uy}),
        StressCondition::Traction { tx, ty } => json!({"kind": "traction", "tx": tx, "ty": ty}),
        StressCondition::Pressure(p) => json!({"kind": "pressure", "value": p}),
    }
}

pub(crate) fn stress_condition_from(v: &Value) -> Result<StressCondition, String> {
    let held = |key: &str| match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => number(v, key).map(Some),
    };
    Ok(match text(v, "kind")? {
        "free" => StressCondition::Free,
        "support" => StressCondition::Support {
            ux: held("ux")?,
            uy: held("uy")?,
        },
        "traction" => StressCondition::Traction {
            tx: number(v, "tx")?,
            ty: number(v, "ty")?,
        },
        "pressure" => StressCondition::Pressure(number(v, "value")?),
        other => return Err(format!("unknown condition \"{other}\"")),
    })
}

fn elastic_to(m: ElasticMaterial) -> Value {
    json!({"young": m.young, "poisson": m.poisson, "density": m.density})
}

pub(crate) fn elastic_from(v: &Value) -> Result<ElasticMaterial, String> {
    Ok(ElasticMaterial {
        young: number(v, "young")?,
        poisson: number(v, "poisson")?,
        density: number(v, "density")?,
    })
}

fn stress_to(s: &stress::Setup) -> Value {
    json!({
        "width": s.width,
        "height": s.height,
        "thickness": s.thickness,
        "hole": hole_to(s.hole),
        "holeAt": s.hole_at,
        "holeSize": s.hole_size,
        "material": s.material,
        "custom": elastic_to(s.custom),
        "customYield": s.custom_yield,
        "planeStrain": s.kind == ElasticKind::PlaneStrain,
        "gravity": s.gravity,
        "conditions": s.conditions.map(stress_condition_to),
        "drawn": sketch_to(s.drawn.as_ref()),
        "lines": named_to(&s.line_conditions, stress_condition_to),
        "fineness": fineness_to(s.fineness),
    })
}

fn stress_from(v: &Value) -> Result<stress::Setup, String> {
    let mut setup = stress::Setup {
        width: number(v, "width")?,
        height: number(v, "height")?,
        thickness: number(v, "thickness")?,
        hole: hole_from(v)?,
        hole_at: numbers(v, "holeAt")?,
        hole_size: number(v, "holeSize")?,
        material: index(v, "material")?,
        custom: elastic_from(object(v, "custom")?)?,
        custom_yield: number(v, "customYield")?,
        kind: if flag(v, "planeStrain")? {
            ElasticKind::PlaneStrain
        } else {
            ElasticKind::PlaneStress
        },
        gravity: flag(v, "gravity")?,
        conditions: list(v, "conditions", stress_condition_from)?,
        drawn: sketch_from(v, "drawn")?,
        line_conditions: named(v, "lines", stress_condition_from)?,
        fineness: fineness_from(v)?,
    };
    setup.normalise();
    Ok(setup)
}

fn face_condition_to(c: solids::Condition) -> Value {
    use solids::Condition;
    match c {
        Condition::Free => json!({"kind": "free"}),
        Condition::Fixed => json!({"kind": "fixed"}),
        Condition::Roller => json!({"kind": "roller"}),
        Condition::Pressure(p) => json!({"kind": "pressure", "value": p}),
        Condition::Traction(t) => json!({"kind": "traction", "value": t}),
    }
}

pub(crate) fn face_condition_from(v: &Value) -> Result<solids::Condition, String> {
    use solids::Condition;
    Ok(match text(v, "kind")? {
        "free" => Condition::Free,
        "fixed" => Condition::Fixed,
        "roller" => Condition::Roller,
        "pressure" => Condition::Pressure(number(v, "value")?),
        "traction" => Condition::Traction(numbers(v, "value")?),
        other => return Err(format!("unknown condition \"{other}\"")),
    })
}

fn solids_to(s: &solids::Setup) -> Result<Value, String> {
    if s.imported.is_some() {
        return Err("an imported mesh is saved in its own deck, not in a study".to_owned());
    }
    let piece = s.piece.as_ref().map_or(Value::Null, |p| {
        json!({
            "sketch": p.sketch.to_json(),
            "depth": p.depth,
            "lines": named_to(&p.conditions, face_condition_to),
        })
    });
    Ok(json!({
        "size": s.size,
        "material": s.material,
        "custom": elastic_to(s.custom),
        "customYield": s.custom_yield,
        "gravity": s.gravity,
        "faces": s.faces.map(face_condition_to),
        "fineness": fineness_to(s.fineness),
        "quadratic": s.quadratic,
        "piece": piece,
    }))
}

fn solids_from(v: &Value) -> Result<solids::Setup, String> {
    let piece = match v.get("piece").and_then(Value::as_object) {
        None => None,
        Some(map) => {
            let p = Value::Object(Map::clone(map));
            Some(solids::Piece {
                sketch: sketch_from(&p, "sketch")?.ok_or("the piece has no outline")?,
                depth: number(&p, "depth")?,
                conditions: named(&p, "lines", face_condition_from)?,
            })
        }
    };
    let mut setup = solids::Setup {
        size: numbers(v, "size")?,
        material: index(v, "material")?,
        custom: elastic_from(object(v, "custom")?)?,
        custom_yield: number(v, "customYield")?,
        gravity: flag(v, "gravity")?,
        faces: list(v, "faces", face_condition_from)?,
        fineness: fineness_from(v)?,
        quadratic: flag(v, "quadratic")?,
        piece,
        imported: None,
    };
    setup.normalise();
    Ok(setup)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(study: Study) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("a")
            .with_extension(extension(study.module()));
        study.save(&path).unwrap();
        assert_eq!(Study::load(&path).unwrap(), study);
    }

    #[test]
    fn every_example_of_every_module_comes_back_as_it_was_saved() {
        for e in heat::EXAMPLES.iter() {
            round(Study::Heat(heat::Heat::new(e.id).setup));
        }
        for e in stress::EXAMPLES.iter() {
            round(Study::Stress(stress::Stress::new(e.id).setup));
        }
        for e in solids::EXAMPLES.iter() {
            round(Study::Solids(solids::Solids::new(e.id).setup));
        }
    }

    #[test]
    fn a_drawn_plate_keeps_its_outline_and_the_condition_of_each_line() {
        let mut page = heat::Heat::new("");
        page.demo_drawn(false);
        round(Study::Heat(page.setup));
    }

    #[test]
    fn a_file_that_is_not_a_study_is_refused() {
        assert!(Study::from_json(&json!({"format": "vortia-sketch"})).is_err());
        let newer = json!({"format": FORMAT, "version": VERSION + 1});
        assert!(Study::from_json(&newer).is_err());
    }
}
