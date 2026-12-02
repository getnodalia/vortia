// SPDX-License-Identifier: GPL-3.0-or-later
//! The plain-text space model: the statements of the plane format with a third coordinate.
//!
//! ```text
//! space                                  # optional: marks the text as three-dimensional
//! title Tower
//! material S355                          # as in the plane format
//! section HEA200                         # catalogue, rect, circle, tube, box, ibeam, a= i= iy= j=
//! node A 0 0 0                           # m, Y is up
//! node B 0 4 0
//! member AB A B [section=] [material=] [truss] [hinge=start|end|both] [roll=30]   # roll in degrees
//! support A fixed                        # pin (ux uy uz), roller (uy), rollerx, rollerz, fixed,
//!                                        # or flags ux uy uz rx ry rz
//! support B pin kx=500 dy=-5             # springs kx ky kz krx kry krz (kN/m, kN·m/rad),
//!                                        # settlements dx dy dz (mm)
//! mass B m=1200                          # kg lumped on a node
//! load node B fx=5 fy=-20 fz=3 mx=0 my=0 mz=0         # kN, kN·m, along the global axes
//! load member AB udl wy=-10 [wx= wz=] [from= to=] [global]   # kN/m, in the member's axes or global
//! load member AB trap w1y=0 w2y=-20 [w1x= w1z= w2x= w2z=] [from= to=] [global]
//! load member AB point py=-30 a=2 [px= pz=] [global]          # kN at a from the start
//! ```
//!
//! A text is three-dimensional when it says `space`, when a node has three coordinates, or when
//! a member has a `roll`. Lines may carry `#` comments.

use crate::model::{Kind, NodeMass};
use crate::space::{
    MAX_SPACE_MEMBERS, MAX_SPACE_NODES, SpaceLoadKind, SpaceMember, SpaceMemberLoad, SpaceModel,
    SpaceNode, SpaceNodeLoad, SpaceSupport, member_axes,
};
use crate::text::{Words, err, number, parse_catalog, section_extras, split};
use crate::{Error, Result};
use std::collections::HashMap;
use std::fmt::Write;

/// Whether a text describes a space frame rather than a plane one.
pub fn is_space(text: &str) -> bool {
    for raw in text.lines() {
        let content = raw.split('#').next().unwrap_or("").trim();
        let words: Vec<&str> = content.split_whitespace().collect();
        let Some((head, rest)) = words.split_first() else {
            continue;
        };
        match head.to_ascii_lowercase().as_str() {
            "space" => return true,
            "node" if rest.iter().filter(|w| !w.contains('=')).count() == 4 => return true,
            "member"
                if rest
                    .iter()
                    .any(|w| w.to_ascii_lowercase().starts_with("roll=")) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn component(w: &Words<'_>, line: usize, keys: [&str; 3], scale: f64) -> Result<[f64; 3]> {
    Ok([
        w.num(line, keys[0])?.unwrap_or(0.0) * scale,
        w.num(line, keys[1])?.unwrap_or(0.0) * scale,
        w.num(line, keys[2])?.unwrap_or(0.0) * scale,
    ])
}

/// Reads a text space model.
pub fn parse_space(text: &str) -> Result<SpaceModel> {
    // The title, materials and sections are the plane format's, read by its parser.
    let shared: String = text
        .lines()
        .filter(|l| {
            let head = l
                .split('#')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            matches!(head.as_str(), "title" | "material" | "section")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let catalog = parse_catalog(&shared).map_err(|e| match e {
        // The line numbers of the shared text are not those of the whole one.
        Error::Parse { what, .. } => Error::Parse {
            line: first_line_with_error(text),
            what,
        },
        other => other,
    })?;
    let mut model = SpaceModel {
        title: catalog.title.clone(),
        materials: catalog.materials.clone(),
        sections: catalog.sections.clone(),
        ..SpaceModel::default()
    };
    let by_name = |names: Vec<&str>| -> HashMap<String, usize> {
        names
            .into_iter()
            .enumerate()
            .map(|(i, n)| (n.to_ascii_lowercase(), i))
            .collect()
    };
    let materials = by_name(catalog.materials.iter().map(|m| m.name.as_str()).collect());
    let sections = by_name(catalog.sections.iter().map(|m| m.name.as_str()).collect());
    let mut nodes: HashMap<String, usize> = HashMap::new();
    let mut members: HashMap<String, usize> = HashMap::new();

    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let content = raw.split('#').next().unwrap_or("").trim();
        let words: Vec<&str> = content.split_whitespace().collect();
        let Some((&head, rest)) = words.split_first() else {
            continue;
        };
        let head = head.to_ascii_lowercase();
        let w = split(rest);
        match head.as_str() {
            "space" | "title" | "material" | "section" => {}
            "node" => {
                let [name, x, y, z] = w.plain[..] else {
                    return err(line, "node needs a name and x, y and z: node A 0 0 0");
                };
                if nodes.contains_key(name) {
                    return err(line, format!("node {name} is already defined"));
                }
                if model.nodes.len() >= MAX_SPACE_NODES {
                    return err(
                        line,
                        format!("a space frame may have at most {MAX_SPACE_NODES} nodes"),
                    );
                }
                nodes.insert(name.into(), model.nodes.len());
                model.nodes.push(SpaceNode {
                    name: name.into(),
                    x: number(line, "x", x)?,
                    y: number(line, "y", y)?,
                    z: number(line, "z", z)?,
                });
            }
            "member" => {
                w.only(line, &["section", "material", "hinge", "roll"])?;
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
                              count: usize,
                              what: &str|
                 -> Result<usize> {
                    match w.get(key) {
                        Some(n) => table
                            .get(&n.to_ascii_lowercase())
                            .copied()
                            .map_or_else(|| err(line, format!("{what} {n} is not defined")), Ok),
                        None if count > 0 => Ok(count - 1),
                        None => err(line, format!("define a {what} before the members")),
                    }
                };
                let section = lookup("section", &sections, model.sections.len(), "section")?;
                let material = lookup("material", &materials, model.materials.len(), "material")?;
                let (rs, re) = match w.get("hinge").map(str::to_ascii_lowercase).as_deref() {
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
                if model.members.len() >= MAX_SPACE_MEMBERS {
                    return err(
                        line,
                        format!("a space frame may have at most {MAX_SPACE_MEMBERS} members"),
                    );
                }
                members.insert(name.into(), model.members.len());
                model.members.push(SpaceMember {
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
                    roll: w.num(line, "roll")?.unwrap_or(0.0).to_radians(),
                });
            }
            "support" => {
                w.only(
                    line,
                    &["kx", "ky", "kz", "krx", "kry", "krz", "dx", "dy", "dz"],
                )?;
                let Some(&name) = w.plain.first() else {
                    return err(line, "support needs a node");
                };
                let Some(&node) = nodes.get(name) else {
                    return err(line, format!("node {name} is not defined"));
                };
                let mut fixed = [false; 6];
                for flag in &w.plain[1..] {
                    match flag.to_ascii_lowercase().as_str() {
                        "pin" | "pinned" => fixed[..3].fill(true),
                        "roller" => fixed[1] = true,
                        "rollerx" => fixed[0] = true,
                        "rollerz" => fixed[2] = true,
                        "fixed" | "fix" => fixed = [true; 6],
                        "ux" => fixed[0] = true,
                        "uy" => fixed[1] = true,
                        "uz" => fixed[2] = true,
                        "rx" => fixed[3] = true,
                        "ry" => fixed[4] = true,
                        "rz" => fixed[5] = true,
                        other => {
                            return err(
                                line,
                                format!(
                                    "unknown support \"{other}\" (pin, roller, rollerx, rollerz, fixed, ux, uy, uz, rx, ry, rz)"
                                ),
                            );
                        }
                    }
                }
                let spring = [
                    w.num(line, "kx")?.unwrap_or(0.0) * 1e3,
                    w.num(line, "ky")?.unwrap_or(0.0) * 1e3,
                    w.num(line, "kz")?.unwrap_or(0.0) * 1e3,
                    w.num(line, "krx")?.unwrap_or(0.0) * 1e3,
                    w.num(line, "kry")?.unwrap_or(0.0) * 1e3,
                    w.num(line, "krz")?.unwrap_or(0.0) * 1e3,
                ];
                let prescribed = [
                    w.num(line, "dx")?.unwrap_or(0.0) * 1e-3,
                    w.num(line, "dy")?.unwrap_or(0.0) * 1e-3,
                    w.num(line, "dz")?.unwrap_or(0.0) * 1e-3,
                    0.0,
                    0.0,
                    0.0,
                ];
                for d in 0..3 {
                    if prescribed[d] != 0.0 && !fixed[d] {
                        return err(
                            line,
                            "a settlement needs the direction held: add ux, uy, uz, pin or fixed",
                        );
                    }
                }
                model.supports.push(SpaceSupport {
                    node,
                    fixed,
                    spring,
                    prescribed,
                });
            }
            "mass" => {
                w.only(line, &["m"])?;
                let Some(&name) = w.plain.first() else {
                    return err(line, "mass needs a node: mass B m=1200");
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
                        "unknown statement \"{other}\" (space, title, material, section, node, member, support, mass, load)"
                    ),
                );
            }
        }
    }
    model.validate()?;
    Ok(model)
}

/// The first line of a text that is a material or section statement, for error reports.
fn first_line_with_error(text: &str) -> usize {
    text.lines()
        .position(|l| {
            let head = l
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            matches!(head.as_str(), "material" | "section")
        })
        .map_or(1, |i| i + 1)
}

fn parse_load(
    line: usize,
    w: &Words<'_>,
    nodes: &HashMap<String, usize>,
    members: &HashMap<String, usize>,
    model: &mut SpaceModel,
) -> Result<()> {
    let [target, name, rest @ ..] = &w.plain[..] else {
        return err(
            line,
            "load needs a target: load node B fy=-10, or load member AB udl wy=-5",
        );
    };
    match target.to_ascii_lowercase().as_str() {
        "node" => {
            w.only(line, &["fx", "fy", "fz", "mx", "my", "mz"])?;
            let Some(&node) = nodes.get(*name) else {
                return err(line, format!("node {name} is not defined"));
            };
            let f = [
                w.num(line, "fx")?.unwrap_or(0.0) * 1e3,
                w.num(line, "fy")?.unwrap_or(0.0) * 1e3,
                w.num(line, "fz")?.unwrap_or(0.0) * 1e3,
                w.num(line, "mx")?.unwrap_or(0.0) * 1e3,
                w.num(line, "my")?.unwrap_or(0.0) * 1e3,
                w.num(line, "mz")?.unwrap_or(0.0) * 1e3,
            ];
            model.node_loads.push(SpaceNodeLoad { node, f });
        }
        "member" => {
            w.only(
                line,
                &[
                    "wx", "wy", "wz", "w1x", "w1y", "w1z", "w2x", "w2y", "w2z", "px", "py", "pz",
                    "a", "from", "to",
                ],
            )?;
            let Some(&member) = members.get(*name) else {
                return err(line, format!("member {name} is not defined"));
            };
            let length = model
                .members
                .get(member)
                .and_then(|m| {
                    member_axes(
                        model.nodes.get(m.start)?.position(),
                        model.nodes.get(m.end)?.position(),
                        0.0,
                    )
                    .ok()
                })
                .map_or(0.0, |(l, _)| l);
            let Some(kind) = rest.first().map(|s| s.to_ascii_lowercase()) else {
                return err(line, "load member needs a kind: udl, trap or point");
            };
            let global = w.flag("global") || rest.iter().any(|r| r.eq_ignore_ascii_case("global"));
            let from = w.num(line, "from")?.unwrap_or(0.0);
            let to = w.num(line, "to")?.unwrap_or(length);
            let k = match kind.as_str() {
                "udl" => {
                    let v = component(w, line, ["wx", "wy", "wz"], 1e3)?;
                    SpaceLoadKind::Distributed {
                        w1: v,
                        w2: v,
                        from,
                        to,
                        global,
                    }
                }
                "trap" => SpaceLoadKind::Distributed {
                    w1: component(w, line, ["w1x", "w1y", "w1z"], 1e3)?,
                    w2: component(w, line, ["w2x", "w2y", "w2z"], 1e3)?,
                    from,
                    to,
                    global,
                },
                "point" => SpaceLoadKind::Point {
                    p: component(w, line, ["px", "py", "pz"], 1e3)?,
                    a: w.need(line, "a")?,
                    global,
                },
                other => {
                    return err(
                        line,
                        format!("unknown member load \"{other}\" (udl, trap, point)"),
                    );
                }
            };
            model.member_loads.push(SpaceMemberLoad { member, kind: k });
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

/// Writes a space model back as text.
pub fn space_to_text(model: &SpaceModel) -> String {
    let mut s = String::from("space\n");
    let g = |v: f64| format!("{}", (v * 1e9).round() / 1e9);
    if !model.title.is_empty() {
        let _ = writeln!(s, "title {}", model.title);
    }
    for m in &model.materials {
        let nu = if (m.nu - 0.3).abs() > 1e-12 {
            format!(" nu={}", g(m.nu))
        } else {
            String::new()
        };
        let _ = writeln!(
            s,
            "material {} e={} fy={} rho={}{nu}",
            m.name.replace(' ', "_"),
            g(m.e / 1e9),
            g(m.fy / 1e6),
            g(m.density)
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
        let _ = writeln!(s, "node {} {} {} {}", n.name, g(n.x), g(n.y), g(n.z));
    }
    let node = |i: usize| model.nodes.get(i).map_or("?", |n| n.name.as_str());
    for m in &model.members {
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
            node(m.start),
            node(m.end)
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
        if m.roll != 0.0 {
            let _ = write!(line, " roll={}", g(m.roll.to_degrees()));
        }
        let _ = writeln!(s, "{line}");
    }
    for p in &model.supports {
        let mut line = format!("support {}", node(p.node));
        for (d, f) in ["ux", "uy", "uz", "rx", "ry", "rz"].iter().zip(p.fixed) {
            if f {
                line.push(' ');
                line.push_str(d);
            }
        }
        for (key, v, scale) in [
            ("kx", p.spring[0], 1e-3),
            ("ky", p.spring[1], 1e-3),
            ("kz", p.spring[2], 1e-3),
            ("krx", p.spring[3], 1e-3),
            ("kry", p.spring[4], 1e-3),
            ("krz", p.spring[5], 1e-3),
            ("dx", p.prescribed[0], 1e3),
            ("dy", p.prescribed[1], 1e3),
            ("dz", p.prescribed[2], 1e3),
        ] {
            if v != 0.0 {
                let _ = write!(line, " {key}={}", g(v * scale));
            }
        }
        let _ = writeln!(s, "{line}");
    }
    for m in &model.node_masses {
        let _ = writeln!(s, "mass {} m={}", node(m.node), g(m.mass));
    }
    for l in &model.node_loads {
        let _ = writeln!(
            s,
            "load node {} fx={} fy={} fz={} mx={} my={} mz={}",
            node(l.node),
            g(l.f[0] * 1e-3),
            g(l.f[1] * 1e-3),
            g(l.f[2] * 1e-3),
            g(l.f[3] * 1e-3),
            g(l.f[4] * 1e-3),
            g(l.f[5] * 1e-3)
        );
    }
    for l in &model.member_loads {
        let name = model.members.get(l.member).map_or("?", |m| m.name.as_str());
        let kn = |v: [f64; 3]| [g(v[0] * 1e-3), g(v[1] * 1e-3), g(v[2] * 1e-3)];
        let _ = match l.kind {
            SpaceLoadKind::Distributed {
                w1,
                w2,
                from,
                to,
                global,
            } => {
                let (a, b) = (kn(w1), kn(w2));
                writeln!(
                    s,
                    "load member {name} trap w1x={} w1y={} w1z={} w2x={} w2y={} w2z={} from={} to={}{}",
                    a[0],
                    a[1],
                    a[2],
                    b[0],
                    b[1],
                    b[2],
                    g(from),
                    g(to),
                    if global { " global" } else { "" }
                )
            }
            SpaceLoadKind::Point { p, a, global } => {
                let p = kn(p);
                writeln!(
                    s,
                    "load member {name} point px={} py={} pz={} a={}{}",
                    p[0],
                    p[1],
                    p[2],
                    g(a),
                    if global { " global" } else { "" }
                )
            }
        };
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "space\ntitle Corner\nmaterial S275\nsection IPE200\n\
        node A 0 0 0\nnode B 3 0 0\nnode C 3 0 2\nnode D 3 -1 2\n\
        member AB A B\nmember BC B C roll=15\nmember CD C D hinge=end\n\
        support A fixed\nmass C m=100\n\
        load node C fy=-5 mx=1\nload member AB udl wy=-4 from=0.5 to=2.5\n\
        load member BC point pz=2 a=1 global\n";

    #[test]
    fn a_space_text_is_recognised_and_read() {
        assert!(is_space(TEXT));
        assert!(is_space("node A 0 0 0\nnode B 1 0 0\n"));
        assert!(is_space("member AB A B roll=10\n"));
        assert!(!is_space("node A 0 0\nnode B 1 0\n"));
        let m = parse_space(TEXT).unwrap();
        assert_eq!(m.nodes.len(), 4);
        assert_eq!(m.members.len(), 3);
        assert!((m.members[1].roll - 15.0_f64.to_radians()).abs() < 1e-12);
        assert!(m.members[2].release_end);
        assert_eq!(m.supports[0].fixed, [true; 6]);
        assert_eq!(m.node_loads[0].f, [0.0, -5e3, 0.0, 1e3, 0.0, 0.0]);
        assert_eq!(m.node_masses.len(), 1);
        assert!(crate::solve_space(&m).is_ok());
    }

    #[test]
    fn a_space_model_survives_a_round_trip_through_text() {
        let m = parse_space(TEXT).unwrap();
        let again = parse_space(&space_to_text(&m)).unwrap();
        assert_eq!(again.nodes, m.nodes);
        assert_eq!(again.members, m.members);
        assert_eq!(again.supports, m.supports);
        assert_eq!(again.node_loads, m.node_loads);
        assert_eq!(again.node_masses, m.node_masses);
        assert!((again.sections[0].iy / m.sections[0].iy - 1.0).abs() < 1e-6);
        let (a, b) = (
            crate::solve_space(&m).unwrap(),
            crate::solve_space(&again).unwrap(),
        );
        for (x, y) in a
            .displacements
            .iter()
            .flatten()
            .zip(b.displacements.iter().flatten())
        {
            assert!((x - y).abs() <= 1e-6 * y.abs().max(1e-9), "{x} against {y}");
        }
    }

    #[test]
    fn every_mistake_names_its_line() {
        for (text, needle) in [
            ("node A 0 0\n", "node needs"),
            ("node A 0 0 0\nnode A 1 0 0\n", "already defined"),
            (
                "material S275\nsection IPE200\nnode A 0 0 0\nmember AB A B\n",
                "not defined",
            ),
            ("node A 0 0 0\nsupport A wobble\n", "unknown support"),
            ("node A 0 0 0\nsupport A dy=3\n", "settlement"),
            ("node A 0 0 0\nload node A fq=3\n", "unknown setting"),
            ("node A 0 0 0\nload member AB udl wy=1\n", "not defined"),
            ("wobble\n", "unknown statement"),
            ("node A 0 0 x\n", "must be a number"),
        ] {
            let e = parse_space(text).unwrap_err().to_string();
            assert!(e.contains(needle), "{text:?}: {e}");
        }
        assert!(matches!(
            parse_space("node A 0 0 x\n"),
            Err(Error::Parse { line: 1, .. })
        ));
    }

    #[test]
    fn hostile_text_is_refused_not_panicked_on() {
        let mut big = String::from("material S275\nsection IPE200\n");
        for i in 0..300 {
            big.push_str(&format!("node N{i} {i} 0 0\n"));
        }
        assert!(parse_space(&big).is_err());
        for text in [
            "", "\0\0", "node", "member", "load", "support", "mass", "section", "material",
        ] {
            let _ = parse_space(text);
        }
    }
}
