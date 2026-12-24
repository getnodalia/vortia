//! What a Fluent case (`.cas.h5`) says about its physics: the models, the gas of the fluid zone
//! and the numbers of each boundary zone. Fluent stores them as text (lists in Scheme syntax)
//! in the `settings` group; this module reads the few entries a density-based ideal-gas case
//! needs and nothing else. The text is input like any other: every lookup is bounded and a
//! missing entry is `None`, never a guess.

use std::path::Path;

use vortia_h5::File;

use crate::error::{MeshError, Result};

/// The longest list this reader follows, in bytes: a case's whole settings text is a few
/// megabytes, and no single entry it needs comes near this.
const MAX_LIST: usize = 4 << 20;

fn invalid<T>(message: impl Into<String>) -> Result<T> {
    Err(MeshError::Invalid(message.into()))
}

/// How the case models viscosity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viscous {
    Inviscid,
    Laminar,
    SpalartAllmaras,
    /// A turbulence model this reader does not name.
    OtherTurbulence,
}

/// The gas of the fluid zone.
#[derive(Debug, Clone, PartialEq)]
pub struct Gas {
    pub name: String,
    /// Whether its density follows the ideal-gas law.
    pub ideal_gas: bool,
    /// kg/kmol.
    pub mol_weight: Option<f64>,
    /// Constant specific heat, J/(kg K).
    pub cp: Option<f64>,
    /// Constant viscosity, Pa s.
    pub viscosity: Option<f64>,
    /// Constant thermal conductivity, W/(m K).
    pub conductivity: Option<f64>,
}

/// One zone of the case with the numbers it sets.
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    pub id: i64,
    /// `pressure-inlet`, `pressure-outlet`, `wall`, `axis`, `fluid`, `interior`…
    pub kind: String,
    pub name: String,
    /// Gauge total pressure, Pa.
    pub total_pressure: Option<f64>,
    /// Gauge static pressure, Pa.
    pub pressure: Option<f64>,
    /// Total temperature, K.
    pub total_temperature: Option<f64>,
    /// Ratio of turbulent to laminar viscosity of what comes in.
    pub viscosity_ratio: Option<f64>,
    /// Turbulent intensity of what comes in, over 1.
    pub turbulent_intensity: Option<f64>,
    /// What a `wall` does; `None` for any other kind.
    pub wall: Option<Wall>,
}

/// What a wall does to the gas that touches it. The case names each choice by a number; Fluent's own
/// manuals do not list them, so they are kept as they are.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Wall {
    /// `thermal-bc`: how it exchanges heat. 1, the choice of a new wall, is a given heat flux.
    pub thermal: Option<i64>,
    /// The heat flux it gives, W/m2, when it is a constant.
    pub heat_flux: Option<f64>,
    /// `moving?`
    pub moving: bool,
    /// `shear-bc`: 0, the choice of a new wall, is no slip.
    pub shear: Option<i64>,
    /// `rough-bc`: 0, the choice of a new wall, is smooth.
    pub rough: Option<i64>,
}

impl Wall {
    fn read(body: &str) -> Self {
        let choice = |key: &str| word(body, key).and_then(|w| w.parse().ok());
        Self {
            thermal: choice("thermal-bc"),
            heat_flux: constant(body, "q"),
            moving: flag(body, "moving?").unwrap_or(false),
            shear: choice("shear-bc"),
            rough: choice("rough-bc"),
        }
    }
}

/// The physics of a Fluent case.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub axisymmetric: bool,
    pub three_dimensional: bool,
    /// The density-based solver (`false`: the pressure-based one).
    pub density_based: bool,
    pub energy: bool,
    pub steady: bool,
    pub viscous: Viscous,
    /// Pa, added to every gauge pressure.
    pub operating_pressure: f64,
    pub gas: Option<Gas>,
    pub zones: Vec<Zone>,
}

/// The list that starts at the `(` at `start` of `text`, up to its matching `)`. Strings in
/// double quotes may hold parentheses.
fn list_at(text: &str, start: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut quoted = false;
    for (i, &b) in bytes.iter().enumerate().skip(start).take(MAX_LIST) {
        match b {
            b'"' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return text.get(start..=i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The first list of `text` that starts with `(key ` or `(key\n`.
fn entry<'t>(text: &'t str, key: &str) -> Option<&'t str> {
    let mut from = 0;
    while let Some(found) = text.get(from..)?.find(key) {
        let at = from + found;
        let after = text.as_bytes().get(at + key.len()).copied();
        if at > 0
            && text.as_bytes().get(at - 1) == Some(&b'(')
            && matches!(after, Some(b' ' | b'\n' | b'\r' | b'\t'))
        {
            return list_at(text, at - 1);
        }
        from = at + key.len();
    }
    None
}

/// The word after `(key . ` or `(key ` in `list`: `#t`, a number, a name.
fn word<'t>(list: &'t str, key: &str) -> Option<&'t str> {
    let item = entry(list, key)?;
    let rest = item.get(1 + key.len()..)?.trim_start();
    let rest = rest.strip_prefix(". ").unwrap_or(rest).trim_start();
    let end = rest
        .find(|c: char| c.is_whitespace() || c == ')' || c == '(')
        .unwrap_or(rest.len());
    let word = rest.get(..end)?;
    (!word.is_empty()).then_some(word)
}

fn flag(list: &str, key: &str) -> Option<bool> {
    match word(list, key)? {
        "#t" => Some(true),
        "#f" => Some(false),
        // Fluent writes some switches as a number: 0 is off.
        other => other.parse::<f64>().ok().map(|v| v != 0.0),
    }
}

fn finite(word: &str) -> Option<f64> {
    word.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// `(key (constant . V) …)`: the constant, only when `constant` is the method in force (the
/// first one listed).
fn constant(list: &str, key: &str) -> Option<f64> {
    let item = entry(list, key)?;
    let rest = item.get(1 + key.len()..)?.trim_start();
    let first = list_at(rest, 0)?;
    let value = first.strip_prefix("(constant . ")?.strip_suffix(')')?;
    finite(value.trim())
}

/// The method in force of a material property: the name of its first pair.
fn method<'t>(list: &'t str, key: &str) -> Option<&'t str> {
    let item = entry(list, key)?;
    let rest = item.get(1 + key.len()..)?.trim_start();
    let first = list_at(rest, 0)?;
    first.get(1..)?.split_whitespace().next()
}

fn gas(text: &str, name: &str) -> Option<Gas> {
    let materials = entry(text, "materials")?;
    let item = entry(materials, name)?;
    Some(Gas {
        name: name.to_owned(),
        ideal_gas: method(item, "density") == Some("ideal-gas"),
        mol_weight: constant(item, "molecular-weight"),
        cp: constant(item, "specific-heat"),
        viscosity: constant(item, "viscosity"),
        conductivity: constant(item, "thermal-conductivity"),
    })
}

/// The zones of the text: every `(39 (ID KIND NAME …)(` section and the list after it.
fn zones(text: &str) -> Vec<(Zone, Option<String>)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text.get(from..).and_then(|t| t.find("(39 (")) {
        let at = from + found;
        from = at + 5;
        let Some(head) = list_at(text, at + 4) else {
            continue;
        };
        let mut words = head.trim_matches(['(', ')']).split_whitespace();
        let (Some(id), Some(kind), Some(name)) = (
            words.next().and_then(|w| w.parse::<i64>().ok()),
            words.next(),
            words.next(),
        ) else {
            continue;
        };
        let body = list_at(text, at + 4 + head.len()).unwrap_or("()");
        out.push((
            Zone {
                id,
                kind: kind.to_owned(),
                name: name.to_owned(),
                total_pressure: constant(body, "p0"),
                pressure: constant(body, "p"),
                total_temperature: constant(body, "t0"),
                viscosity_ratio: constant(body, "turb-viscosity-ratio-profile")
                    .or_else(|| word(body, "turb-viscosity-ratio").and_then(finite)),
                turbulent_intensity: constant(body, "turb-intensity-profile")
                    .or_else(|| constant(body, "turb-intensity"))
                    .or_else(|| word(body, "turb-intensity").and_then(finite)),
                wall: (kind == "wall").then(|| Wall::read(body)),
            },
            word(body, "material").map(str::to_owned),
        ));
        if out.len() >= 10_000 {
            break;
        }
    }
    out
}

/// The physics from the settings text of a case.
pub fn parse(text: &str) -> Result<Setup> {
    let Some(config) = entry(text, "case-config") else {
        return invalid("the Fluent case has no case-config entry");
    };
    let on = |key: &str| flag(config, key).unwrap_or(false);
    let viscous = if on("rp-inviscid?") {
        Viscous::Inviscid
    } else if on("rp-sa?") {
        Viscous::SpalartAllmaras
    } else if on("rp-turb?") {
        Viscous::OtherTurbulence
    } else {
        Viscous::Laminar
    };
    let found = zones(text);
    let material = found
        .iter()
        .find(|(z, _)| z.kind == "fluid")
        .and_then(|(_, m)| m.clone());
    Ok(Setup {
        axisymmetric: on("rp-axi?"),
        three_dimensional: on("rp-3d?"),
        density_based: !flag(config, "rp-seg?").unwrap_or(true),
        energy: on("rf-energy?"),
        steady: !on("rp-unsteady?"),
        viscous,
        operating_pressure: entry(text, "operating-pressure")
            .and_then(|e| word(e, "operating-pressure"))
            .and_then(finite)
            .unwrap_or(0.0),
        gas: material.and_then(|name| gas(text, &name)),
        zones: found.into_iter().map(|(z, _)| z).collect(),
    })
}

/// The physics of the case file at `path`.
pub fn read(path: &Path) -> Result<Setup> {
    let file = File::open(path).map_err(|e| MeshError::Invalid(e.to_string()))?;
    let names = file
        .list("/settings")
        .map_err(|e| MeshError::Invalid(e.to_string()))?;
    let mut text = String::new();
    for name in names.iter().filter(|n| n.ends_with("Variables")) {
        let strings = file
            .dataset(&format!("/settings/{name}"))
            .and_then(|d| d.read_strings())
            .map_err(|e| MeshError::Invalid(e.to_string()))?;
        for s in strings {
            text.push_str(&s);
            text.push('\n');
        }
    }
    if text.is_empty() {
        return invalid("the Fluent case holds no settings text");
    }
    parse(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CASE: &str = r#"(rp-axi? #f)
(rp-seg? #t)
(operating-pressure 1000)
(materials ((air fluid (chemical-formula . #f) (density (ideal-gas . #f) (constant . 1.225)) (specific-heat (constant . 1501.22) (polynomial 1 2)) (thermal-conductivity (constant . 0.0242)) (viscosity (constant . 1.7894e-05) (sutherland 1 2 3)) (molecular-weight (constant . 24.))) (steel solid (density (constant . 8000)))))
(case-config ((rp-seg? . #f) (rp-axi? . #t) (rf-energy? . #t) (rp-inviscid? . #f) (rp-sa? . 1) (rp-turb? . #t) (rp-3d? . #f) (note . "a ) in a string")))
(39 (3 fluid fluid 1)(
 (material . air)
))
(39 (7 pressure-inlet inlet 1)(
 (p0 (constant . 2501558) (profile "" ""))
 (p (constant . 2491558) (profile "" ""))
 (t0 (constant . 2800) (profile "" ""))
 (turb-viscosity-ratio . 10)
 (turb-viscosity-ratio-profile (constant . 10) (profile "" ""))
))
(39 (10 pressure-outlet outlet 1)(
 (p (constant . 30000) (profile "" ""))
 (t0 (constant . 300) (profile "" ""))
))
(39 (6 wall wall 1)(
 (q-dot (constant . 7) (profile "" ""))
 (thermal-bc . 1)
 (t (constant . 300) (profile "" ""))
 (q (constant . 0) (profile "" ""))
 (shear-bc . 0)
 (rough-bc . 0)
 (moving? . #f)
))
"#;

    #[test]
    fn the_models_the_gas_and_the_zones_are_read_from_the_settings_text() {
        let setup = parse(CASE).unwrap();
        // case-config wins over the defaults listed before it.
        assert!(setup.axisymmetric && setup.density_based && setup.energy && setup.steady);
        assert!(!setup.three_dimensional);
        assert_eq!(setup.viscous, Viscous::SpalartAllmaras);
        assert_eq!(setup.operating_pressure, 1000.0);
        let gas = setup.gas.unwrap();
        assert!(gas.ideal_gas);
        assert_eq!(
            (gas.mol_weight, gas.cp, gas.viscosity, gas.conductivity),
            (Some(24.0), Some(1501.22), Some(1.7894e-5), Some(0.0242))
        );
        let kinds: Vec<_> = setup.zones.iter().map(|z| z.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["fluid", "pressure-inlet", "pressure-outlet", "wall"]
        );
        let inlet = &setup.zones[1];
        assert_eq!(inlet.name, "inlet");
        assert_eq!(inlet.total_pressure, Some(2_501_558.0));
        assert_eq!(inlet.pressure, Some(2_491_558.0));
        assert_eq!(inlet.total_temperature, Some(2800.0));
        assert_eq!(inlet.viscosity_ratio, Some(10.0));
        let outlet = &setup.zones[2];
        assert_eq!(
            (outlet.total_pressure, outlet.pressure),
            (None, Some(30_000.0))
        );
        assert_eq!(outlet.wall, None);
        let still = Wall {
            thermal: Some(1),
            heat_flux: Some(0.0),
            moving: false,
            shear: Some(0),
            rough: Some(0),
        };
        assert_eq!(setup.zones[3].wall, Some(still));
        let other = CASE
            .replace("(thermal-bc . 1)", "(thermal-bc . 0)")
            .replace("(moving? . #f)", "(moving? . #t)")
            .replace("(q (constant . 0) (profile", "(q (profile");
        assert_eq!(
            parse(&other).unwrap().zones[3].wall,
            Some(Wall {
                thermal: Some(0),
                heat_flux: None,
                moving: true,
                ..still
            })
        );
    }

    #[test]
    fn a_property_that_is_not_a_constant_is_not_taken_for_one() {
        let text = CASE.replace(
            "(viscosity (constant . 1.7894e-05) (sutherland 1 2 3))",
            "(viscosity (sutherland 1 2 3) (constant . 1.7894e-05))",
        );
        let text = text.replace(
            "(density (ideal-gas . #f) (constant . 1.225))",
            "(density (constant . 1.225) (ideal-gas . #f))",
        );
        let gas = parse(&text).unwrap().gas.unwrap();
        assert_eq!(gas.viscosity, None);
        assert!(!gas.ideal_gas);
    }

    #[test]
    fn inviscid_and_other_models_are_told_apart() {
        let inviscid = CASE.replace(
            "(rp-inviscid? . #f) (rp-sa? . 1) (rp-turb? . #t)",
            "(rp-inviscid? . #t) (rp-sa? . #f) (rp-turb? . #f)",
        );
        assert_eq!(parse(&inviscid).unwrap().viscous, Viscous::Inviscid);
        let other = CASE.replace("(rp-sa? . 1)", "(rp-sa? . #f)");
        assert_eq!(parse(&other).unwrap().viscous, Viscous::OtherTurbulence);
    }

    #[test]
    fn hostile_text_is_an_error_or_an_empty_answer_never_a_panic() {
        assert!(parse("").is_err());
        assert!(parse("(case-config ((rp-axi? . #t)").is_err());
        for text in [
            "(case-config ())",
            "(case-config ()) (39 (",
            "(case-config ()) (39 (x y z)(",
            "(case-config ()) (39 (1 fluid f 1)( (material . ))) (materials",
            "(case-config ()) (materials ((é fluid (density (\u{1F600}",
            "(case-config ()))))))) (39 ((((((",
        ] {
            let setup = parse(text).unwrap();
            assert!(setup.gas.is_none());
        }
    }
}
