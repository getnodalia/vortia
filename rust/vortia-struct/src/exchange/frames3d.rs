// SPDX-License-Identifier: GPL-3.0-or-later
//! Nastran decks of three-dimensional bar models, read into a space frame.
//!
//! Nastran has no preferred up axis, and Vortia's space frames have Y up. The deck is turned
//! about the x axis so that Nastran's Z becomes Vortia's Y and Nastran's Y becomes −Z
//! (`(x, y, z) → (x, z, −y)`, a rotation, so handedness, results and orientation are kept).
//! Supports, forces, moments and global bar loads are turned the same way.
//!
//! A bar's own axes are those of the Nastran element: `x` from GA to GB, `z = x × v` and
//! `y = z × x` for the orientation vector `v`. Vortia's member axes follow the global Y axis
//! and a roll angle; the roll that makes the two sets coincide is computed for every bar, so
//! `I1` (about element z) is the strong axis `i`, `I2` is `iy`, and `FYE`/`FZE` loads need no
//! conversion.

use super::{
    Card, CaseControl, ESTIMATE_NOTE, Prop, UNITS_NOTE, bar_section, cards, case_control,
    choose_loads, choose_spc, control_notes, estimated_section, fail_at, is_positive,
    read_materials, read_props, real,
};
use crate::model::{Kind, NodeMass};
use crate::space::{
    MAX_SPACE_MEMBERS, MAX_SPACE_NODES, SpaceLoadKind, SpaceMember, SpaceMemberLoad, SpaceModel,
    SpaceNode, SpaceNodeLoad, SpaceSupport, member_axes,
};
use crate::{Error, Result};
use std::collections::HashMap;

/// A space frame read from a deck, and what was left out of it.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedSpace {
    pub model: SpaceModel,
    /// Cards that were ignored because they cannot change the answer, and estimates made.
    pub notes: Vec<String>,
}

type Vec3 = [f64; 3];

/// A vector of the deck in Vortia's axes.
fn turn(v: Vec3) -> Vec3 {
    [v[0], v[2], -v[1]]
}

/// Where each Nastran component (1-6) goes in Vortia's six, and with which sign.
const MAP: [(usize, f64); 6] = [(0, 1.0), (2, -1.0), (1, 1.0), (3, 1.0), (5, -1.0), (4, 1.0)];

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: Vec3) -> Option<Vec3> {
    let n = norm(a);
    is_positive(n).then(|| [a[0] / n, a[1] / n, a[2] / n])
}

/// The six components a Nastran string holds, as flags in Nastran's order.
fn components6(card: &Card, text: &str) -> Result<[bool; 6]> {
    let mut held = [false; 6];
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        match c {
            '1'..='6' => held[c as usize - '1' as usize] = true,
            '0' => {}
            _ => {
                return fail_at(
                    card.line,
                    format!("{}: \"{text}\" is not a list of components", card.name),
                );
            }
        }
    }
    Ok(held)
}

fn add_support(model: &mut SpaceModel, node: usize, fixed: [bool; 6], value: [f64; 6]) {
    let index = match model.supports.iter().position(|s| s.node == node) {
        Some(i) => i,
        None => {
            model.supports.push(SpaceSupport {
                node,
                fixed: [false; 6],
                spring: [0.0; 6],
                prescribed: [0.0; 6],
            });
            model.supports.len() - 1
        }
    };
    let Some(s) = model.supports.get_mut(index) else {
        return;
    };
    for (k, &(to, sign)) in MAP.iter().enumerate() {
        if fixed[k] {
            if let Some(f) = s.fixed.get_mut(to) {
                *f = true;
            }
            if let Some(p) = s.prescribed.get_mut(to) {
                *p = sign * value[k];
            }
        }
    }
}

/// The axes of an element and the roll that gives a Vortia member those axes.
fn element_roll(card: &Card, a: Vec3, b: Vec3, grid: &HashMap<i64, Vec3>) -> Result<f64> {
    if !card.text(8).is_empty()
        && !card.text(8).eq_ignore_ascii_case("GGG")
        && super::nastran_number(card.text(8)).is_none()
    {
        return fail_at(
            card.line,
            format!(
                "{} {}: only the basic system (offt GGG) is supported",
                card.name,
                card.text(1)
            ),
        );
    }
    let v = if card.blank(6) && card.blank(7) {
        let g0 = card.need_id(5, "G0")?;
        let Some(p) = grid.get(&g0) else {
            return fail_at(
                card.line,
                format!(
                    "{} refers to the grid {g0}, which does not exist",
                    card.name
                ),
            );
        };
        [p[0] - a[0], p[1] - a[1], p[2] - a[2]]
    } else {
        [
            card.need(5, "X1")?,
            card.need(6, "X2")?,
            card.need(7, "X3")?,
        ]
    };
    let Some(x) = unit([b[0] - a[0], b[1] - a[1], b[2] - a[2]]) else {
        return fail_at(card.line, "A bar starts and ends at the same point");
    };
    let Some(z) = unit(cross(x, v)) else {
        return fail_at(
            card.line,
            "The orientation vector of a bar is zero or along the bar",
        );
    };
    let (ta, tb) = (turn(a), turn(b));
    let (_, [_, y0, z0]) = member_axes(ta, tb, 0.0)?;
    let z = turn(z);
    let roll = (-dot(z, y0)).atan2(dot(z, z0));
    Ok(roll)
}

/// Reads a Nastran deck of bars in three dimensions into a space frame.
pub fn read_nastran_space(text: &str) -> Result<ImportedSpace> {
    let (cards, mut notes) = cards(text)?;
    let control: CaseControl = case_control(text)?;
    let spc_sets = choose_spc(&cards, &control)?;
    let load_sets = choose_loads(&cards, &control)?;
    control_notes(&control, &mut notes);
    let scale_of = |sid: Option<i64>| -> Option<f64> {
        let sid = sid?;
        let scales: Vec<f64> = load_sets
            .iter()
            .filter(|(s, _)| *s == sid)
            .map(|(_, k)| *k)
            .collect();
        (!scales.is_empty()).then(|| scales.iter().sum())
    };
    let mut model = SpaceModel::default();
    let mut grid: HashMap<i64, Vec3> = HashMap::new();
    let mut node_of: HashMap<i64, usize> = HashMap::new();

    for card in cards.iter().filter(|c| c.name == "GRID") {
        let id = card.need_id(1, "ID")?;
        if card.id(2, "CP")?.is_some_and(|c| c != 0) || card.id(6, "CD")?.is_some_and(|c| c != 0) {
            return fail_at(
                card.line,
                format!("GRID {id}: coordinate systems other than the basic one are not supported"),
            );
        }
        let p = [
            card.need(3, "X1")?,
            card.need(4, "X2")?,
            card.real(5, "X3")?.unwrap_or(0.0),
        ];
        if grid.insert(id, p).is_some() {
            return fail_at(card.line, format!("GRID {id} is defined twice"));
        }
        node_of.insert(id, model.nodes.len());
        let q = turn(p);
        model.nodes.push(SpaceNode {
            name: id.to_string(),
            x: q[0],
            y: q[1],
            z: q[2],
        });
        let ps = card.text(7);
        if !ps.is_empty() {
            let fixed = components6(card, ps)?;
            if fixed.iter().any(|&f| f) {
                let last = model.nodes.len() - 1;
                add_support(&mut model, last, fixed, [0.0; 6]);
            }
        }
    }
    if model.nodes.len() > MAX_SPACE_NODES {
        return Err(Error::Invalid(format!(
            "The deck has {} grids: a space model holds at most {MAX_SPACE_NODES}",
            model.nodes.len()
        )));
    }
    let (library, materials) = read_materials(&cards)?;
    model.materials = library;
    let (props, other_props) = read_props(&cards)?;

    let mut sections: HashMap<i64, usize> = HashMap::new();
    let mut estimated = false;
    let mut torsion_estimated = false;
    let mut section_for =
        |model: &mut SpaceModel, card: &Card, pid: i64| -> Result<(usize, usize)> {
            let Some(p) = props.get(&pid) else {
                let others = other_props.get(&pid).map_or(String::new(), |n| {
                    format!(" (it is a {n}, which is not supported)")
                });
                return fail_at(
                    card.line,
                    format!(
                        "{} refers to the property {pid}, which does not exist{others}",
                        card.name
                    ),
                );
            };
            let Some(&material) = materials.get(&p.material) else {
                return fail_at(
                    card.line,
                    format!(
                        "Property {pid} refers to the material {}, which does not exist",
                        p.material
                    ),
                );
            };
            if let Some(&i) = sections.get(&pid) {
                return Ok((material, i));
            }
            let section = if p.rod {
                bar_section(format!("PROD_{pid}"), p.a)
            } else {
                let Prop { a, i1, i2, j, .. } = *p;
                if !is_positive(i1) || !is_positive(i2) {
                    return fail_at(
                        card.line,
                        format!("Property {pid} needs both second moments I1 and I2"),
                    );
                }
                estimated = true;
                let j = if is_positive(j) {
                    j
                } else {
                    torsion_estimated = true;
                    i1 + i2
                };
                let mut s = estimated_section(format!("PBAR_{pid}"), a, i1, i2, j);
                s.width = (12.0 * i2 / a).sqrt();
                s
            };
            model.sections.push(section);
            sections.insert(pid, model.sections.len() - 1);
            Ok((material, model.sections.len() - 1))
        };

    let mut member_of: HashMap<i64, usize> = HashMap::new();
    for card in &cards {
        if !matches!(card.name.as_str(), "CBAR" | "CBEAM" | "CROD" | "CONROD") {
            continue;
        }
        let eid = card.need_id(1, "EID")?;
        let (ga, gb) = if card.name == "CONROD" {
            (card.need_id(2, "G1")?, card.need_id(3, "G2")?)
        } else {
            (card.need_id(3, "GA")?, card.need_id(4, "GB")?)
        };
        let (Some(&na), Some(&nb), Some(&pa), Some(&pb)) = (
            node_of.get(&ga),
            node_of.get(&gb),
            grid.get(&ga),
            grid.get(&gb),
        ) else {
            return fail_at(
                card.line,
                format!("Element {eid} refers to a grid that does not exist"),
            );
        };
        let mut member = SpaceMember {
            name: eid.to_string(),
            start: na,
            end: nb,
            material: 0,
            section: 0,
            kind: Kind::Frame,
            release_start: false,
            release_end: false,
            roll: 0.0,
        };
        match card.name.as_str() {
            "CBAR" | "CBEAM" => {
                member.roll = element_roll(card, pa, pb, &grid)?;
                (member.material, member.section) =
                    section_for(&mut model, card, card.id(2, "PID")?.unwrap_or(eid))?;
                for (slot, n) in [
                    (&mut member.release_start, 9),
                    (&mut member.release_end, 10),
                ] {
                    let flags = card.text(n).replace(char::is_whitespace, "");
                    if flags.is_empty() {
                        continue;
                    }
                    if !(flags.contains('5') && flags.contains('6'))
                        || flags.contains(['1', '2', '3', '4'])
                    {
                        return fail_at(
                            card.line,
                            format!(
                                "{} {eid}: only a release of both bending moments (pin flags 56) is supported",
                                card.name
                            ),
                        );
                    }
                    *slot = true;
                }
                for n in 11..=16 {
                    if card.real(n, "W")?.is_some_and(|w| w != 0.0) {
                        return fail_at(
                            card.line,
                            format!("{} {eid}: offsets of the ends are not supported", card.name),
                        );
                    }
                }
            }
            "CROD" => {
                (member.material, member.section) =
                    section_for(&mut model, card, card.id(2, "PID")?.unwrap_or(eid))?;
                member.kind = Kind::Truss;
            }
            _ => {
                let mid = card.need_id(4, "MID")?;
                let Some(&material) = materials.get(&mid) else {
                    return fail_at(
                        card.line,
                        format!("CONROD {eid} refers to the material {mid}, which does not exist"),
                    );
                };
                model
                    .sections
                    .push(bar_section(format!("CONROD_{eid}"), card.need(5, "A")?));
                member.material = material;
                member.section = model.sections.len() - 1;
                member.kind = Kind::Truss;
            }
        }
        member_of.insert(eid, model.members.len());
        model.members.push(member);
    }
    if model.members.len() > MAX_SPACE_MEMBERS {
        return Err(Error::Invalid(format!(
            "The deck has {} bars: a space model holds at most {MAX_SPACE_MEMBERS}",
            model.members.len()
        )));
    }

    let mut ignored: Vec<String> = Vec::new();
    for card in &cards {
        let node = |n: usize| -> Result<usize> {
            let g = card.need_id(n, "G")?;
            match node_of.get(&g) {
                Some(&i) => Ok(i),
                None => fail_at(
                    card.line,
                    format!("{} refers to the grid {g}, which does not exist", card.name),
                ),
            }
        };
        match card.name.as_str() {
            "SPC1" => {
                if !card
                    .id(1, "SID")?
                    .is_some_and(|sid| spc_sets.contains(&sid))
                {
                    continue;
                }
                let fixed = components6(card, card.text(2))?;
                let mut ids: Vec<i64> = Vec::new();
                let mut thru = false;
                for n in 3..=card.fields.len() {
                    let t = card.text(n);
                    if t.is_empty() {
                        continue;
                    }
                    if t.eq_ignore_ascii_case("THRU") {
                        thru = true;
                        continue;
                    }
                    let id: i64 = t.parse().map_err(|_| Error::Parse {
                        line: card.line,
                        what: format!("SPC1: \"{t}\" is not a grid identifier"),
                    })?;
                    if thru {
                        let from = ids.pop().unwrap_or(id);
                        let mut all: Vec<i64> = grid
                            .keys()
                            .copied()
                            .filter(|g| (from..=id).contains(g))
                            .collect();
                        all.sort_unstable();
                        ids.extend(all);
                        thru = false;
                    } else {
                        ids.push(id);
                    }
                }
                for id in ids {
                    let Some(&n) = node_of.get(&id) else {
                        return fail_at(
                            card.line,
                            format!("SPC1 refers to the grid {id}, which does not exist"),
                        );
                    };
                    add_support(&mut model, n, fixed, [0.0; 6]);
                }
            }
            "SPC" => {
                if !card
                    .id(1, "SID")?
                    .is_some_and(|sid| spc_sets.contains(&sid))
                {
                    continue;
                }
                for base in [2usize, 5] {
                    if card.blank(base) {
                        continue;
                    }
                    let n = node(base)?;
                    let fixed = components6(card, card.text(base + 1))?;
                    let d = card.real(base + 2, "D")?.unwrap_or(0.0);
                    add_support(&mut model, n, fixed, [d; 6]);
                }
            }
            "FORCE" | "MOMENT" => {
                let Some(k) = scale_of(card.id(1, "SID")?) else {
                    continue;
                };
                if card.id(3, "CID")?.is_some_and(|c| c != 0) {
                    return fail_at(
                        card.line,
                        format!(
                            "{}: loads in a coordinate system other than the basic one are not supported",
                            card.name
                        ),
                    );
                }
                let n = node(2)?;
                let magnitude = card.need(4, "F")? * k;
                let d = turn([
                    card.need(5, "N1")? * magnitude,
                    card.need(6, "N2")? * magnitude,
                    card.need(7, "N3")? * magnitude,
                ]);
                let mut f = [0.0; 6];
                let at = if card.name == "FORCE" { 0 } else { 3 };
                f[at..at + 3].copy_from_slice(&d);
                model.node_loads.push(SpaceNodeLoad { node: n, f });
            }
            "CONM2" => {
                if card.id(3, "CID")?.is_some_and(|c| c > 0) {
                    return fail_at(card.line, "CONM2: a coordinate system is not supported");
                }
                if (5..=7).any(|n| card.real(n, "X").ok().flatten().is_some_and(|v| v != 0.0)) {
                    return fail_at(card.line, "CONM2: an offset of the mass is not supported");
                }
                model.node_masses.push(NodeMass {
                    node: node(2)?,
                    mass: card.need(4, "M")?,
                });
            }
            "PLOAD1" => {
                let Some(k) = scale_of(card.id(1, "SID")?) else {
                    continue;
                };
                let eid = card.need_id(2, "EID")?;
                let Some(&m) = member_of.get(&eid) else {
                    return fail_at(
                        card.line,
                        format!("PLOAD1 refers to the element {eid}, which is not a bar"),
                    );
                };
                let len = {
                    let Some(member) = model.members.get(m) else {
                        continue;
                    };
                    match (model.nodes.get(member.start), model.nodes.get(member.end)) {
                        (Some(a), Some(b)) => norm([b.x - a.x, b.y - a.y, b.z - a.z]),
                        _ => 0.0,
                    }
                };
                let kind = card.text(3).to_ascii_uppercase();
                let scale = match card.text(4).to_ascii_uppercase().as_str() {
                    "LE" | "" => 1.0,
                    "FR" => len,
                    other => {
                        return fail_at(
                            card.line,
                            format!("PLOAD1: scale {other} is not supported (LE and FR are)"),
                        );
                    }
                };
                // Component 0, 1, 2 of the load, in the element's axes or the deck's.
                let (axis, global) = match kind.as_str() {
                    "FXE" => (0, false),
                    "FYE" => (1, false),
                    "FZE" => (2, false),
                    "FX" => (0, true),
                    "FY" => (1, true),
                    "FZ" => (2, true),
                    _ => {
                        return fail_at(
                            card.line,
                            format!(
                                "PLOAD1: load type {kind} is not supported (FX, FY, FZ, FXE, FYE and FZE are)"
                            ),
                        );
                    }
                };
                let (x1, p1) = (card.need(5, "X1")?, card.need(6, "P1")?);
                let x2 = card.real(7, "X2")?;
                let p2 = card.real(8, "P2")?;
                let vector = |value: f64| -> Vec3 {
                    let mut v = [0.0; 3];
                    v[axis] = value * k;
                    if global { turn(v) } else { v }
                };
                let kind = match x2 {
                    None => SpaceLoadKind::Point {
                        p: vector(p1),
                        a: x1 * scale,
                        global,
                    },
                    Some(x2) => SpaceLoadKind::Distributed {
                        w1: vector(p1),
                        w2: vector(p2.unwrap_or(p1)),
                        from: x1 * scale,
                        to: x2 * scale,
                        global,
                    },
                };
                model.member_loads.push(SpaceMemberLoad { member: m, kind });
            }
            name => {
                let load_like = name.starts_with("PLOAD")
                    || name.starts_with("GRAV")
                    || name.starts_with("TEMP")
                    || name == "SPCD"
                    || name == "FORCE1"
                    || name == "FORCE2"
                    || name.starts_with("MOMENT")
                    || name.starts_with("RFORCE")
                    || name.starts_with("ACCEL");
                let structural = (name.starts_with('C')
                    && !matches!(name, "CBAR" | "CBEAM" | "CROD" | "CONROD"))
                    || name.starts_with("RBE")
                    || name == "RBAR"
                    || name.starts_with("MPC");
                if load_like || structural {
                    return fail_at(
                        card.line,
                        format!("{name}: this card is not supported and would change the answer"),
                    );
                }
                if !matches!(
                    name,
                    "GRID"
                        | "MAT1"
                        | "CBAR"
                        | "CBEAM"
                        | "CROD"
                        | "CONROD"
                        | "FORCE"
                        | "MOMENT"
                        | "PLOAD1"
                        | "CONM2"
                        | "SPC"
                        | "SPC1"
                        | "PBAR"
                        | "PBEAM"
                        | "PBARL"
                        | "PBEAML"
                        | "PROD"
                        | "LOAD"
                        | "SPCADD"
                ) && !ignored.contains(&name.to_owned())
                {
                    ignored.push(name.to_owned());
                }
            }
        }
    }
    if !ignored.is_empty() {
        notes.push(format!("Ignored cards: {}", ignored.join(", ")));
    }
    if estimated {
        notes.push(ESTIMATE_NOTE.to_owned());
    }
    if torsion_estimated {
        notes.push(
            "A property without torsion constant J takes the polar second moment I1 + I2 for it"
                .to_owned(),
        );
    }
    notes.push(UNITS_NOTE.to_owned());
    notes.push(
        "The deck was turned about the x axis (Nastran Z becomes Y, up; Nastran Y becomes -Z)"
            .to_owned(),
    );
    model.title = "Imported from Nastran".to_owned();
    model.validate()?;
    Ok(ImportedSpace { model, notes })
}

/// A deck of a space frame: the inverse of the reading, with the same turn of the axes.
pub fn write_nastran_space(model: &SpaceModel) -> Result<String> {
    use std::fmt::Write;
    model.validate()?;
    if model
        .supports
        .iter()
        .any(|s| s.spring.iter().any(|&k| k != 0.0))
    {
        return Err(Error::Invalid(
            "Springs at supports cannot be written to a Nastran deck yet".to_owned(),
        ));
    }
    // From Vortia's axes back to the deck's.
    let back = |v: Vec3| -> Vec3 { [v[0], -v[2], v[1]] };
    let mut s = String::new();
    let title: String = model.title.chars().filter(|c| !c.is_control()).collect();
    let _ = writeln!(
        s,
        "SOL 101\nCEND\nTITLE = {title}\nSPC = 1\nLOAD = 1\nBEGIN BULK"
    );
    let _ = writeln!(s, "$ Units: N, m, kg, Pa. Nastran Z is up (the model's Y).");
    for (k, n) in model.nodes.iter().enumerate() {
        let p = back(n.position());
        let _ = writeln!(
            s,
            "GRID,{},,{},{},{}",
            k + 1,
            real(p[0]),
            real(p[1]),
            real(p[2])
        );
        if n.name != (k + 1).to_string() {
            let _ = writeln!(s, "$ grid {} is node {}", k + 1, n.name);
        }
    }
    for (k, m) in model.materials.iter().enumerate() {
        let g = m.e / (2.0 * (1.0 + m.nu));
        let _ = writeln!(
            s,
            "MAT1,{},{},{},{},{}",
            k + 1,
            real(m.e),
            real(g),
            real(m.nu),
            real(m.density)
        );
    }
    let mut props: HashMap<(usize, usize, bool), usize> = HashMap::new();
    let mut lines = String::new();
    for (k, m) in model.members.iter().enumerate() {
        let rod = m.kind == Kind::Truss;
        let next = props.len() + 1;
        let pid = *props
            .entry((m.section, m.material, rod))
            .or_insert_with(|| {
                let Some(c) = model.sections.get(m.section) else {
                    return next;
                };
                if rod {
                    let _ = writeln!(
                        lines,
                        "PROD,{next},{},{},{}",
                        m.material + 1,
                        real(c.a),
                        real(c.j)
                    );
                } else {
                    let iy = if c.iy > 0.0 { c.iy } else { c.i };
                    let _ = writeln!(
                        lines,
                        "PBAR,{next},{},{},{},{},{}",
                        m.material + 1,
                        real(c.a),
                        real(c.i),
                        real(iy),
                        real(c.j)
                    );
                }
                next
            });
        let (a, b) = (m.start + 1, m.end + 1);
        if rod {
            let _ = writeln!(s, "CROD,{},{pid},{a},{b}", k + 1);
            continue;
        }
        let (Some(na), Some(nb)) = (model.nodes.get(m.start), model.nodes.get(m.end)) else {
            continue;
        };
        let (_, [_, y, _]) = member_axes(na.position(), nb.position(), m.roll)?;
        let v = back(y);
        let pins = |on: bool| if on { "56" } else { "" };
        let _ = writeln!(
            s,
            "CBAR,{},{pid},{a},{b},{},{},{},GGG\n,{},{}",
            k + 1,
            real(v[0]),
            real(v[1]),
            real(v[2]),
            pins(m.release_start),
            pins(m.release_end)
        );
    }
    s.push_str(&lines);
    for sup in &model.supports {
        let mut comps = String::new();
        let mut settles = false;
        for (k, &(to, sign)) in MAP.iter().enumerate() {
            if sup.fixed[to] {
                comps.push_str(&(k + 1).to_string());
                settles |= sup.prescribed[to] != 0.0 && sign != 0.0;
            }
        }
        if comps.is_empty() {
            continue;
        }
        if settles {
            for (k, &(to, sign)) in MAP.iter().enumerate() {
                if sup.fixed[to] {
                    let _ = writeln!(
                        s,
                        "SPC,1,{},{},{}",
                        sup.node + 1,
                        k + 1,
                        real(sign * sup.prescribed[to])
                    );
                }
            }
        } else {
            let _ = writeln!(s, "SPC1,1,{comps},{}", sup.node + 1);
        }
    }
    for (k, mass) in model.node_masses.iter().enumerate() {
        let _ = writeln!(
            s,
            "CONM2,{},{},,{}",
            1_000_000 + k,
            mass.node + 1,
            real(mass.mass)
        );
    }
    for l in &model.node_loads {
        let n = l.node + 1;
        for (name, at) in [("FORCE", 0), ("MOMENT", 3)] {
            let v = back([l.f[at], l.f[at + 1], l.f[at + 2]]);
            let magnitude = norm(v);
            if magnitude > 0.0 {
                let _ = writeln!(
                    s,
                    "{name},1,{n},0,{},{},{},{}",
                    real(magnitude),
                    real(v[0] / magnitude),
                    real(v[1] / magnitude),
                    real(v[2] / magnitude)
                );
            }
        }
    }
    for l in &model.member_loads {
        let eid = l.member + 1;
        let (w1, w2, p, global, from, to, point) = match l.kind {
            SpaceLoadKind::Distributed {
                w1,
                w2,
                from,
                to,
                global,
            } => (w1, w2, [0.0; 3], global, from, to, false),
            SpaceLoadKind::Point { p, a, global } => ([0.0; 3], [0.0; 3], p, global, a, a, true),
        };
        for axis in 0..3 {
            let take = |v: Vec3| -> f64 { if global { back(v)[axis] } else { v[axis] } };
            let name = ["FX", "FY", "FZ"][axis];
            let name = if global {
                name.to_owned()
            } else {
                format!("{name}E")
            };
            if point {
                if take(p) != 0.0 {
                    let _ = writeln!(
                        s,
                        "PLOAD1,1,{eid},{name},LE,{},{}",
                        real(from),
                        real(take(p))
                    );
                }
            } else if take(w1) != 0.0 || take(w2) != 0.0 {
                let _ = writeln!(
                    s,
                    "PLOAD1,1,{eid},{name},LE,{},{},{},{}",
                    real(from),
                    real(take(w1)),
                    real(to),
                    real(take(w2))
                );
            }
        }
    }
    s.push_str("ENDDATA\n");
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::solve_space;

    /// A cantilever of 3 m with a 5 kN tip load: `I1` 8e-6 m⁴ and `I2` 2e-6 m⁴ differ, so the
    /// plane the bar bends in shows in the deflection.
    fn deck(g2: &str, vector: &str, load: &str) -> String {
        format!(
            "SOL 101\nCEND\nSUBCASE 1\n  SPC = 1\n  LOAD = 1\nBEGIN BULK\n\
             GRID,1,,0.0,0.0,0.0\nGRID,2,,{g2}\n\
             MAT1,1,2.1E11,,0.3,7850.0\n\
             PBAR,1,1,5.0E-3,8.0E-6,2.0E-6,1.0E-5\n\
             CBAR,1,1,1,2,{vector},GGG\n\
             SPC1,1,123456,1\n\
             FORCE,1,2,0,5000.0,{load}\n\
             ENDDATA\n"
        )
    }

    /// The tip displacement along the Nastran axis `axis` (0, 1, 2) of the free end.
    fn tip(deck: &str, axis: usize) -> f64 {
        let imported = read_nastran_space(deck).expect("reads");
        let solution = solve_space(&imported.model).expect("solves");
        let d = solution.displacements[1];
        // Back from Vortia's axes to the deck's.
        [d[0], -d[2], d[1]][axis]
    }

    const EI1: f64 = 2.1e11 * 8.0e-6;
    const EI2: f64 = 2.1e11 * 2.0e-6;

    fn close(a: f64, b: f64, rel: f64) {
        assert!(
            (a - b).abs() <= rel * a.abs().max(b.abs()),
            "{a} against {b}"
        );
    }

    #[test]
    fn a_bar_bends_in_the_plane_its_orientation_vector_names() {
        // v along y: element y is y, plane 1 is x-y and I1 resists the load along y.
        let d = deck("3.0,0.0,0.0", "0.0,1.0,0.0", "0.0,-1.0,0.0");
        close(tip(&d, 1), -5000.0 * 27.0 / (3.0 * EI1), 1e-6);
        // v along z: element y is z, so a load along z is still resisted by I1,
        let d = deck("3.0,0.0,0.0", "0.0,0.0,1.0", "0.0,0.0,-1.0");
        close(tip(&d, 2), -5000.0 * 27.0 / (3.0 * EI1), 1e-6);
        // and a load along y is across the bar's other plane: I2.
        let d = deck("3.0,0.0,0.0", "0.0,0.0,1.0", "0.0,-1.0,0.0");
        close(tip(&d, 1), -5000.0 * 27.0 / (3.0 * EI2), 1e-6);
    }

    #[test]
    fn the_answer_does_not_depend_on_which_way_the_bar_points() {
        // The same cantilever along each axis and along a diagonal, with its orientation vector
        // turned with it: the tip moves the same distance in the same plane of the bar.
        let cases: [(&str, &str, &str); 4] = [
            ("3.0,0.0,0.0", "0.0,1.0,0.0", "0.0,-1.0,0.0"),
            ("0.0,3.0,0.0", "1.0,0.0,0.0", "-1.0,0.0,0.0"),
            ("0.0,0.0,3.0", "1.0,0.0,0.0", "-1.0,0.0,0.0"),
            ("0.0,0.0,-3.0", "0.0,1.0,0.0", "0.0,-1.0,0.0"),
        ];
        for (g2, v, f) in cases {
            let imported = read_nastran_space(&deck(g2, v, f)).expect("reads");
            let solution = solve_space(&imported.model).expect("solves");
            let d = solution.displacements[1];
            let moved = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            close(moved, 5000.0 * 27.0 / (3.0 * EI1), 1e-6);
        }
        // A diagonal bar of 3 m (1.8, 2.4, 0) and a load along its element y (v, normal to the bar).
        let imported =
            read_nastran_space(&deck("1.8,2.4,0.0", "0.0,0.0,1.0", "0.0,0.0,-1.0")).expect("reads");
        let solution = solve_space(&imported.model).expect("solves");
        let d = solution.displacements[1];
        let moved = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        close(moved, 5000.0 * 27.0 / (3.0 * EI1), 1e-6);
    }

    #[test]
    fn a_two_bar_space_truss_shares_a_load_by_statics() {
        // Two rods from grids at (±1, 0, 0) up to the apex (0, 0, 1): a load of 1 kN straight
        // down puts each in compression of F / (2 cos a) with a the angle to the vertical.
        let d = "SOL 101\nCEND\nSUBCASE 1\n  SPC = 1\n  LOAD = 1\nBEGIN BULK\n\
                 GRID,1,,-1.0,0.0,0.0\nGRID,2,,1.0,0.0,0.0\nGRID,3,,0.0,0.0,1.0\n\
                 MAT1,1,2.1E11,,0.3\nPROD,1,1,1.0E-4\n\
                 CROD,1,1,1,3\nCROD,2,1,2,3\n\
                 SPC1,1,123456,1,2\nSPC1,1,2,3\nSPC1,1,4,3\nSPC1,1,6,3\n\
                 FORCE,1,3,0,1000.0,0.0,0.0,-1.0\nENDDATA\n";
        let imported = read_nastran_space(d).expect("reads");
        let solution = solve_space(&imported.model).expect("solves");
        let expected = 1000.0 / (2.0 * (std::f64::consts::FRAC_PI_4).cos());
        for m in &solution.members {
            close(m.n[m.n.len() / 2].abs(), expected, 1e-6);
            assert!(m.n[m.n.len() / 2] < 0.0, "in compression");
        }
    }

    #[test]
    fn the_text_of_an_imported_model_solves_to_the_same_answer() {
        // A two-bar frame with a roll, a hinge, a distributed and a point load, and a settlement.
        let d = "SOL 101\nCEND\nSUBCASE 1\n  SPC = 1\n  LOAD = 1\nBEGIN BULK\n\
                 GRID,1,,0.0,0.0,0.0\nGRID,2,,0.0,0.0,4.0\nGRID,3,,3.0,1.0,4.0\n\
                 MAT1,1,2.1E11,,0.3,7850.0\n\
                 PBAR,1,1,5.0E-3,8.0E-6,2.0E-6,1.0E-5\n\
                 CBAR,1,1,1,2,1.0,1.0,0.0\nCBAR,2,1,2,3,0.0,0.0,1.0,,,56\n\
                 SPC1,1,123456,1\n\
                 FORCE,1,3,0,2000.0,0.0,0.0,-1.0\n\
                 PLOAD1,1,2,FYE,LE,0.0,-1000.0,3.0,-500.0\n\
                 PLOAD1,1,1,FX,FR,0.5,800.0\nENDDATA\n";
        let imported = read_nastran_space(d).expect("reads");
        let direct = solve_space(&imported.model).expect("solves");
        let text = crate::space_text::space_to_text(&imported.model);
        let again =
            solve_space(&crate::space_text::parse_space(&text).expect("parses")).expect("solves");
        for (a, b) in direct.displacements.iter().zip(&again.displacements) {
            for k in 0..6 {
                assert!((a[k] - b[k]).abs() <= 1e-6 * direct.max_displacement().1.max(1e-9));
            }
        }
        assert!(direct.max_displacement().1 > 1e-4, "something moves");
    }

    #[test]
    fn a_space_frame_written_as_a_deck_reads_back_to_the_same_answer() {
        let d = "SOL 101\nCEND\nSUBCASE 1\n  SPC = 1\n  LOAD = 1\nBEGIN BULK\n\
                 GRID,1,,0.0,0.0,0.0\nGRID,2,,0.0,0.0,4.0\nGRID,3,,3.0,1.0,4.0\nGRID,4,,3.0,1.0,0.0\n\
                 MAT1,1,2.1E11,,0.3,7850.0\n\
                 PBAR,1,1,5.0E-3,8.0E-6,2.0E-6,1.0E-5\nPROD,2,1,4.0E-4\n\
                 CBAR,1,1,1,2,1.0,1.0,0.0\nCBAR,2,1,2,3,0.0,0.0,1.0,,,56\nCROD,3,2,3,4\n\
                 SPC1,1,123456,1\nSPC1,1,123,4\n\
                 FORCE,1,3,0,2000.0,0.0,0.0,-1.0\nMOMENT,1,3,0,300.0,0.0,1.0,0.0\n\
                 PLOAD1,1,2,FYE,LE,0.0,-1000.0,3.0,-500.0\n\
                 PLOAD1,1,1,FX,FR,0.5,800.0\nPLOAD1,1,2,FZE,LE,1.0,-700.0\nENDDATA\n";
        let first = read_nastran_space(d).expect("reads");
        let deck = write_nastran_space(&first.model).expect("writes");
        let second = read_nastran_space(&deck).expect("reads its own deck");
        let (a, b) = (
            solve_space(&first.model).expect("solves"),
            solve_space(&second.model).expect("solves"),
        );
        assert!(a.max_displacement().1 > 1e-4);
        let scale = a.max_displacement().1;
        for (x, y) in a.displacements.iter().zip(&b.displacements) {
            for k in 0..6 {
                assert!((x[k] - y[k]).abs() <= 1e-9 * scale.max(1.0), "{x:?} {y:?}");
            }
        }
        for (x, y) in a.reactions.iter().zip(&b.reactions) {
            for k in 0..6 {
                assert!(
                    (x.f[k] - y.f[k]).abs() <= 1e-6 * 2000.0,
                    "{:?} {:?}",
                    x.f,
                    y.f
                );
            }
        }
    }

    #[test]
    fn what_a_space_import_cannot_carry_is_refused_by_name() {
        let e = |extra: &str| {
            let d = deck("3.0,0.0,0.0", "0.0,1.0,0.0", "0.0,-1.0,0.0")
                .replace("ENDDATA", &format!("{extra}\nENDDATA"));
            read_nastran_space(&d).expect_err("refused").to_string()
        };
        assert!(e("CQUAD4,9,1,1,2,2,1").contains("CQUAD4"));
        assert!(e("RBE2,9,1,123456,2").contains("RBE2"));
        assert!(e("PLOAD1,1,1,MXE,LE,0.0,10.0").contains("MXE"));
        assert!(
            read_nastran_space(&deck("3.0,0.0,0.0", "1.0,0.0,0.0", "0.0,-1.0,0.0"))
                .expect_err("v along the bar")
                .to_string()
                .contains("orientation")
        );
    }
}
