// SPDX-License-Identifier: GPL-3.0-or-later
//! The plain-text model: one statement per line, in engineering units.
//!
//! ```text
//! title Two-span beam
//! material S355 e=210 fy=355 rho=7850 # GPa, MPa, kg/m³ (a known name alone is enough)
//! section IPE300                      # a rolled section; or rect b=200 h=400 (mm),
//!                                     # circle d=, tube d= t=, box b= h= t=,
//!                                     # ibeam h= b= tw= tf= r=, or a= i= h= (cm², cm⁴, mm)
//! node A 0 0                          # m
//! node B 6 0
//! member AB A B [section=IPE300] [material=S355] [truss] [hinge=start|end|both]
//! support A pin                       # pin, roller, rollerx, fixed, or ux uy rz flags;
//! support B roller ky=5000            # springs kx ky kr (kN/m, kN·m/rad), settlements dx dy (mm), rot (rad)
//! mass B m=2500                       # kg lumped on a node (only dynamic analyses use masses)
//! load node B fx=0 fy=-20 mz=0        # kN, kN·m
//! load member AB udl w=-12 [from=1 to=4]          # kN/m, m
//! load member AB trap w1=0 w2=-20 [from= to=]
//! load member AB point p=-30 a=2                  # kN at a from the start
//! load member AB moment m=15 a=3                  # kN·m
//! load member AB axial q=2                        # kN/m
//! load member AB axialpoint p=10 a=2
//! ```
//!
//! Member loads act along the member's own axes: `w`, `p` and `q` are positive along its local y
//! (to the left of the way from its start to its end) and local x, so a downward load on a beam
//! drawn left to right is negative. Node loads and settlements use the global axes.
//!
//! Lines may carry `#` comments. Members use the latest section and material when they name none.

use crate::model::{
    Kind, LoadKind, Material, Member, MemberLoad, Model, Node, NodeLoad, NodeMass, Section, Support,
};
use crate::sections;
use crate::{Error, Result};
use std::collections::HashMap;
use std::fmt::Write;

pub(crate) fn err<T>(line: usize, what: impl Into<String>) -> Result<T> {
    Err(Error::Parse {
        line,
        what: what.into(),
    })
}

pub(crate) fn number(line: usize, what: &str, text: &str) -> Result<f64> {
    match text.replace(',', ".").parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => err(line, format!("{what} must be a number, got \"{text}\"")),
    }
}

/// `key=value` words of a line, and the plain words.
pub(crate) struct Words<'a> {
    pub(crate) plain: Vec<&'a str>,
    pub(crate) keyed: Vec<(&'a str, &'a str)>,
}

pub(crate) fn split<'a>(words: &[&'a str]) -> Words<'a> {
    let mut plain = Vec::new();
    let mut keyed = Vec::new();
    for w in words {
        match w.split_once('=') {
            Some((k, v)) => keyed.push((k, v)),
            None => plain.push(*w),
        }
    }
    Words { plain, keyed }
}

impl Words<'_> {
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.keyed
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| *v)
    }

    pub(crate) fn num(&self, line: usize, key: &str) -> Result<Option<f64>> {
        self.get(key).map(|v| number(line, key, v)).transpose()
    }

    pub(crate) fn need(&self, line: usize, key: &str) -> Result<f64> {
        match self.num(line, key)? {
            Some(v) => Ok(v),
            None => err(line, format!("{key}= is missing")),
        }
    }

    pub(crate) fn flag(&self, name: &str) -> bool {
        self.plain.iter().any(|w| w.eq_ignore_ascii_case(name))
    }

    /// Fails on a key the statement does not know, so a typo is not silently ignored.
    pub(crate) fn only(&self, line: usize, known: &[&str]) -> Result<()> {
        for (k, _) in &self.keyed {
            if !known.iter().any(|n| n.eq_ignore_ascii_case(k)) {
                return err(
                    line,
                    format!("unknown setting \"{k}\" (known: {})", known.join(", ")),
                );
            }
        }
        Ok(())
    }
}

/// Reads a text model.
pub fn parse(text: &str) -> Result<Model> {
    parse_with(text, true)
}

/// Reads only the title, materials and sections of a text, which a space model shares with
/// the plane one.
pub(crate) fn parse_catalog(text: &str) -> Result<Model> {
    parse_with(text, false)
}

fn parse_with(text: &str, check: bool) -> Result<Model> {
    let mut model = Model::default();
    let mut nodes: HashMap<String, usize> = HashMap::new();
    let mut members: HashMap<String, usize> = HashMap::new();
    let mut materials: HashMap<String, usize> = HashMap::new();
    let mut section_ids: HashMap<String, usize> = HashMap::new();

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let content = raw.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let words: Vec<&str> = content.split_whitespace().collect();
        let Some((&head, rest)) = words.split_first() else {
            continue;
        };
        let head = head.to_ascii_lowercase();
        let w = split(rest);
        match head.as_str() {
            "title" => model.title = rest.join(" "),
            "material" => {
                let Some(name) = w.plain.first() else {
                    return err(line, "material needs a name");
                };
                w.only(line, &["e", "fy", "rho", "nu"])?;
                let known = sections::materials()
                    .into_iter()
                    .find(|m| m.name.eq_ignore_ascii_case(name));
                let mat = match (w.num(line, "e")?, known) {
                    (Some(e), known) => Material {
                        name: (*name).into(),
                        e: e * 1e9,
                        fy: w.num(line, "fy")?.unwrap_or(0.0) * 1e6,
                        density: w
                            .num(line, "rho")?
                            .unwrap_or_else(|| known.map_or(0.0, |k| k.density)),
                        nu: w.num(line, "nu")?.unwrap_or(0.3),
                    },
                    (None, Some(k)) => Material {
                        density: w.num(line, "rho")?.unwrap_or(k.density),
                        nu: w.num(line, "nu")?.unwrap_or(k.nu),
                        ..k
                    },
                    (None, None) => {
                        return err(
                            line,
                            format!(
                                "material {name} needs e= (GPa); known names: S235, S275, S355, Concrete, Timber…"
                            ),
                        );
                    }
                };
                materials.insert(mat.name.to_ascii_lowercase(), model.materials.len());
                model.materials.push(mat);
            }
            "section" => {
                let Some(name) = w.plain.first() else {
                    return err(line, "section needs a name");
                };
                w.only(
                    line,
                    &[
                        "b", "h", "d", "t", "tw", "tf", "r", "a", "i", "av", "iy", "j",
                    ],
                )?;
                let mm = |k: &str| w.num(line, k).map(|v| v.map(|x| x * 1e-3));
                let kind = w.plain.get(1).map(|s| s.to_ascii_lowercase());
                let built = match kind.as_deref() {
                    Some("rect") => sections::rectangle(
                        name,
                        req(mm("b")?, line, "b")?,
                        req(mm("h")?, line, "h")?,
                    ),
                    Some("circle") => sections::circle(name, req(mm("d")?, line, "d")?),
                    Some("tube") => {
                        sections::tube(name, req(mm("d")?, line, "d")?, req(mm("t")?, line, "t")?)
                    }
                    Some("box") => sections::box_section(
                        name,
                        req(mm("b")?, line, "b")?,
                        req(mm("h")?, line, "h")?,
                        req(mm("t")?, line, "t")?,
                    ),
                    Some("ibeam") => sections::i_section(
                        name,
                        req(mm("h")?, line, "h")?,
                        req(mm("b")?, line, "b")?,
                        req(mm("tw")?, line, "tw")?,
                        req(mm("tf")?, line, "tf")?,
                        mm("r")?.unwrap_or(0.0),
                    ),
                    Some(other) => {
                        return err(
                            line,
                            format!(
                                "unknown section kind \"{other}\" (rect, circle, tube, box, ibeam)"
                            ),
                        );
                    }
                    None => {
                        if w.get("a").is_some() {
                            let a = w.need(line, "a")? * 1e-4;
                            let h = req(mm("h")?, line, "h")?;
                            let av = w.num(line, "av")?.map_or(a, |v| v * 1e-4);
                            Ok(Section {
                                name: (*name).into(),
                                a,
                                i: w.need(line, "i")? * 1e-8,
                                depth: h,
                                shear_area: av,
                                iy: w.num(line, "iy")?.map_or(0.0, |v| v * 1e-8),
                                j: w.num(line, "j")?.map_or(0.0, |v| v * 1e-8),
                                width: mm("b")?.unwrap_or(0.0),
                            })
                        } else if let Some(s) = sections::rolled(name) {
                            Ok(s)
                        } else {
                            return err(
                                line,
                                format!(
                                    "section {name} is not in the catalogue; give a=, i=, h= or a shape (rect, circle, tube, box, ibeam)"
                                ),
                            );
                        }
                    }
                };
                let sec = built.map_err(|e| Error::Parse {
                    line,
                    what: e.to_string(),
                })?;
                section_ids.insert(sec.name.to_ascii_lowercase(), model.sections.len());
                model.sections.push(sec);
            }
            "node" => {
                let [name, x, y] = w.plain[..] else {
                    return err(line, "node needs a name and x and y: node A 0 0");
                };
                if nodes.contains_key(name) {
                    return err(line, format!("node {name} is already defined"));
                }
                nodes.insert(name.into(), model.nodes.len());
                model.nodes.push(Node {
                    name: name.into(),
                    x: number(line, "x", x)?,
                    y: number(line, "y", y)?,
                });
            }
            "member" => {
                w.only(line, &["section", "material", "hinge"])?;
                let (name, a, b) = match w.plain[..] {
                    [name, a, b] | [name, a, b, "truss"] => (name, a, b),
                    _ => return err(line, "member needs a name and two nodes: member AB A B"),
                };
                let node = |n: &str| match nodes.get(n) {
                    Some(&i) => Ok(i),
                    None => err(
                        line,
                        format!(
                            "node {n} is not defined (define nodes before the members that use them)"
                        ),
                    ),
                };
                let lookup = |key: &str,
                              table: &HashMap<String, usize>,
                              fallback: usize,
                              count: usize,
                              what: &str|
                 -> Result<usize> {
                    match w.get(key) {
                        Some(n) => table
                            .get(&n.to_ascii_lowercase())
                            .copied()
                            .map_or_else(|| err(line, format!("{what} {n} is not defined")), Ok),
                        None if count > 0 => Ok(fallback),
                        None => err(line, format!("define a {what} before the members")),
                    }
                };
                let section = lookup(
                    "section",
                    &section_ids,
                    model.sections.len().saturating_sub(1),
                    model.sections.len(),
                    "section",
                )?;
                let material = lookup(
                    "material",
                    &materials,
                    model.materials.len().saturating_sub(1),
                    model.materials.len(),
                    "material",
                )?;
                let hinge = w.get("hinge").map(str::to_ascii_lowercase);
                let (rs, re) = match hinge.as_deref() {
                    None => (false, false),
                    Some("start") => (true, false),
                    Some("end") => (false, true),
                    Some("both") => (true, true),
                    Some(o) => {
                        return err(
                            line,
                            format!("hinge must be start, end or both, got \"{o}\""),
                        );
                    }
                };
                if members.contains_key(name) {
                    return err(line, format!("member {name} is already defined"));
                }
                members.insert(name.into(), model.members.len());
                model.members.push(Member {
                    name: name.into(),
                    start: node(a)?,
                    end: node(b)?,
                    material,
                    section,
                    kind: if w.flag("truss") {
                        Kind::Truss
                    } else {
                        Kind::Frame
                    },
                    release_start: rs,
                    release_end: re,
                });
            }
            "support" => {
                w.only(line, &["kx", "ky", "kr", "dx", "dy", "rot"])?;
                let Some(&name) = w.plain.first() else {
                    return err(line, "support needs a node");
                };
                let Some(&node) = nodes.get(name) else {
                    return err(line, format!("node {name} is not defined"));
                };
                let mut fixed = [false; 3];
                for flag in &w.plain[1..] {
                    match flag.to_ascii_lowercase().as_str() {
                        "pin" | "pinned" => {
                            fixed[0] = true;
                            fixed[1] = true;
                        }
                        "roller" => fixed[1] = true,
                        "rollerx" => fixed[0] = true,
                        "fixed" | "fix" => fixed = [true; 3],
                        "ux" => fixed[0] = true,
                        "uy" => fixed[1] = true,
                        "rz" => fixed[2] = true,
                        other => {
                            return err(
                                line,
                                format!(
                                    "unknown support \"{other}\" (pin, roller, rollerx, fixed, ux, uy, rz)"
                                ),
                            );
                        }
                    }
                }
                let spring = [
                    w.num(line, "kx")?.unwrap_or(0.0) * 1e3,
                    w.num(line, "ky")?.unwrap_or(0.0) * 1e3,
                    w.num(line, "kr")?.unwrap_or(0.0) * 1e3,
                ];
                let prescribed = [
                    w.num(line, "dx")?.unwrap_or(0.0) * 1e-3,
                    w.num(line, "dy")?.unwrap_or(0.0) * 1e-3,
                    w.num(line, "rot")?.unwrap_or(0.0),
                ];
                if fixed == [false; 3] && spring == [0.0; 3] {
                    return err(
                        line,
                        "a support must hold something: pin, roller, fixed, ux, uy, rz or a spring (kx, ky, kr)",
                    );
                }
                model.supports.push(Support {
                    node,
                    fixed,
                    spring,
                    prescribed,
                });
            }
            "mass" => {
                w.only(line, &["m"])?;
                let [name] = w.plain[..] else {
                    return err(line, "mass needs a node and m= in kg: mass B m=2500");
                };
                let Some(&node) = nodes.get(name) else {
                    return err(line, format!("node {name} is not defined"));
                };
                let mass = w.need(line, "m")?;
                if mass < 0.0 {
                    return err(line, "a lumped mass must not be negative");
                }
                model.node_masses.push(NodeMass { node, mass });
            }
            "load" => parse_load(line, &w, &nodes, &members, &mut model)?,
            other => {
                return err(
                    line,
                    format!(
                        "unknown statement \"{other}\" (title, material, section, node, member, support, mass, load)"
                    ),
                );
            }
        }
    }
    if check {
        model.validate()?;
    }
    Ok(model)
}

fn req(v: Option<f64>, line: usize, key: &str) -> Result<f64> {
    match v {
        Some(v) => Ok(v),
        None => err(line, format!("{key}= is missing")),
    }
}

fn parse_load(
    line: usize,
    w: &Words<'_>,
    nodes: &HashMap<String, usize>,
    members: &HashMap<String, usize>,
    model: &mut Model,
) -> Result<()> {
    let [target, name, rest @ ..] = &w.plain[..] else {
        return err(
            line,
            "load needs a target: load node B fy=-10, or load member AB udl w=-5",
        );
    };
    match target.to_ascii_lowercase().as_str() {
        "node" => {
            w.only(line, &["fx", "fy", "mz"])?;
            let Some(&node) = nodes.get(*name) else {
                return err(line, format!("node {name} is not defined"));
            };
            let f = [
                w.num(line, "fx")?.unwrap_or(0.0) * 1e3,
                w.num(line, "fy")?.unwrap_or(0.0) * 1e3,
                w.num(line, "mz")?.unwrap_or(0.0) * 1e3,
            ];
            model.node_loads.push(NodeLoad { node, f });
        }
        "member" => {
            w.only(line, &["w", "w1", "w2", "from", "to", "p", "a", "m", "q"])?;
            let Some(&member) = members.get(*name) else {
                return err(line, format!("member {name} is not defined"));
            };
            let len = model.member_length(member).unwrap_or(0.0);
            let Some(kind) = rest.first().map(|s| s.to_ascii_lowercase()) else {
                return err(
                    line,
                    "load member needs a kind: udl, trap, point, moment, axial or axialpoint",
                );
            };
            let from = w.num(line, "from")?.unwrap_or(0.0);
            let to = w.num(line, "to")?.unwrap_or(len);
            let k = match kind.as_str() {
                "udl" => {
                    let v = w.need(line, "w")? * 1e3;
                    LoadKind::Distributed {
                        w1: v,
                        w2: v,
                        from,
                        to,
                    }
                }
                "trap" => LoadKind::Distributed {
                    w1: w.need(line, "w1")? * 1e3,
                    w2: w.need(line, "w2")? * 1e3,
                    from,
                    to,
                },
                "point" => LoadKind::Point {
                    p: w.need(line, "p")? * 1e3,
                    a: w.need(line, "a")?,
                },
                "moment" => LoadKind::Moment {
                    m: w.need(line, "m")? * 1e3,
                    a: w.need(line, "a")?,
                },
                "axial" => LoadKind::AxialUniform {
                    q: w.need(line, "q")? * 1e3,
                },
                "axialpoint" => LoadKind::AxialPoint {
                    p: w.need(line, "p")? * 1e3,
                    a: w.need(line, "a")?,
                },
                other => {
                    return err(
                        line,
                        format!(
                            "unknown load \"{other}\" (udl, trap, point, moment, axial, axialpoint)"
                        ),
                    );
                }
            };
            model.member_loads.push(MemberLoad { member, kind: k });
        }
        other => {
            return err(
                line,
                format!("a load goes on a node or a member, not \"{other}\""),
            );
        }
    }
    Ok(())
}

/// The properties of a section only space frames use, as words to append to its statement.
pub(crate) fn section_extras(c: &Section, g: &dyn Fn(f64) -> String) -> String {
    let mut out = String::new();
    if c.iy > 0.0 {
        out.push_str(&format!(" iy={}", g(c.iy * 1e8)));
    }
    if c.j > 0.0 {
        out.push_str(&format!(" j={}", g(c.j * 1e8)));
    }
    if c.width > 0.0 {
        out.push_str(&format!(" b={}", g(c.width * 1e3)));
    }
    out
}

/// Writes a model back as text, with the explicit section properties (cm², cm⁴, mm).
pub fn to_text(model: &Model) -> String {
    let mut s = String::new();
    let g = |v: f64| format!("{}", (v * 1e9).round() / 1e9);
    if !model.title.is_empty() {
        let _ = writeln!(s, "title {}", model.title);
    }
    for m in &model.materials {
        let _ = writeln!(
            s,
            "material {} e={} fy={} rho={}{}",
            m.name.replace(' ', "_"),
            g(m.e / 1e9),
            g(m.fy / 1e6),
            g(m.density),
            if (m.nu - 0.3).abs() > 1e-12 {
                format!(" nu={}", g(m.nu))
            } else {
                String::new()
            }
        );
    }
    for c in &model.sections {
        let _ = writeln!(
            s,
            "section {} a={} i={} h={} av={}{}",
            c.name.replace(' ', "_"),
            g(c.a * 1e4),
            g(c.i * 1e8),
            g(c.depth * 1e3),
            g(c.shear_area * 1e4),
            section_extras(c, &g)
        );
    }
    for n in &model.nodes {
        let _ = writeln!(s, "node {} {} {}", n.name, g(n.x), g(n.y));
    }
    for m in &model.members {
        let name = |i: usize| model.nodes.get(i).map_or("?", |n| n.name.as_str());
        let sec = model
            .sections
            .get(m.section)
            .map_or("?", |c| c.name.as_str())
            .replace(' ', "_");
        let mat = model
            .materials
            .get(m.material)
            .map_or("?", |c| c.name.as_str())
            .replace(' ', "_");
        let mut line = format!(
            "member {} {} {} section={sec} material={mat}",
            m.name,
            name(m.start),
            name(m.end)
        );
        if m.kind == Kind::Truss {
            line.push_str(" truss");
        }
        match (m.release_start, m.release_end) {
            (true, true) => line.push_str(" hinge=both"),
            (true, false) => line.push_str(" hinge=start"),
            (false, true) => line.push_str(" hinge=end"),
            _ => {}
        }
        let _ = writeln!(s, "{line}");
    }
    for p in &model.supports {
        let name = model.nodes.get(p.node).map_or("?", |n| n.name.as_str());
        let mut line = format!("support {name}");
        for (d, f) in ["ux", "uy", "rz"].iter().zip(p.fixed) {
            if f {
                line.push(' ');
                line.push_str(d);
            }
        }
        for (key, v, scale) in [
            ("kx", p.spring[0], 1e-3),
            ("ky", p.spring[1], 1e-3),
            ("kr", p.spring[2], 1e-3),
            ("dx", p.prescribed[0], 1e3),
            ("dy", p.prescribed[1], 1e3),
            ("rot", p.prescribed[2], 1.0),
        ] {
            if v != 0.0 {
                let _ = write!(line, " {key}={}", g(v * scale));
            }
        }
        let _ = writeln!(s, "{line}");
    }
    for m in &model.node_masses {
        let name = model.nodes.get(m.node).map_or("?", |n| n.name.as_str());
        let _ = writeln!(s, "mass {name} m={}", g(m.mass));
    }
    for l in &model.node_loads {
        let name = model.nodes.get(l.node).map_or("?", |n| n.name.as_str());
        let _ = writeln!(
            s,
            "load node {name} fx={} fy={} mz={}",
            g(l.f[0] * 1e-3),
            g(l.f[1] * 1e-3),
            g(l.f[2] * 1e-3)
        );
    }
    for l in &model.member_loads {
        let name = model.members.get(l.member).map_or("?", |m| m.name.as_str());
        let _ = match l.kind {
            LoadKind::Distributed { w1, w2, from, to } => writeln!(
                s,
                "load member {name} trap w1={} w2={} from={} to={}",
                g(w1 * 1e-3),
                g(w2 * 1e-3),
                g(from),
                g(to)
            ),
            LoadKind::Point { p, a } => {
                writeln!(s, "load member {name} point p={} a={}", g(p * 1e-3), g(a))
            }
            LoadKind::Moment { m, a } => {
                writeln!(s, "load member {name} moment m={} a={}", g(m * 1e-3), g(a))
            }
            LoadKind::AxialUniform { q } => {
                writeln!(s, "load member {name} axial q={}", g(q * 1e-3))
            }
            LoadKind::AxialPoint { p, a } => writeln!(
                s,
                "load member {name} axialpoint p={} a={}",
                g(p * 1e-3),
                g(a)
            ),
        };
    }
    s
}
