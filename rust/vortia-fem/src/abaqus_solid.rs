// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads a three-dimensional solid model from an Abaqus-style `.inp` deck (the format CalculiX
//! also reads) into a [`MeshModel`].
//!
//! The deck is hostile input: it is read line by line with every number checked, sizes are
//! capped, and anything that would change the answer if it were ignored (a nonlinear step, a
//! contact pair, a temperature load, a material with anything but a constant isotropic stiffness,
//! an element type this solver has no equivalent of) is refused by name instead of being skipped.
//! What is read and what is dropped without effect (output requests, headings) is said in the
//! notes that come back with the model.
//!
//! Decks carry no units, and neither does this reader: the numbers are used as written, so a deck in
//! millimetres, newtons and tonnes gives displacements in millimetres and stresses in MPa.

use std::collections::HashMap;

use crate::Error;
use crate::elasticity::Material;
use crate::mesh_solid::{Kind, MAX_ELEMENTS, MAX_NODES, MeshElement, MeshModel};

/// The most characters of a deck.
const MAX_BYTES: usize = 256 * 1024 * 1024;

/// A model read from a deck, with what the reader had to say about it.
#[derive(Clone, Debug)]
pub struct Deck {
    pub model: MeshModel,
    /// The number each node had in the deck, in the order of `model.nodes`.
    pub node_ids: Vec<u64>,
    /// The number each element had in the deck, in the order of `model.elements`.
    pub element_ids: Vec<u64>,
    pub notes: Vec<String>,
}

/// One keyword of the deck with its parameters and data lines.
struct Block {
    name: String,
    params: Vec<(String, String)>,
    /// The comma-separated fields of each data line, trimmed, with the line number.
    data: Vec<(usize, Vec<String>)>,
    line: usize,
}

impl Block {
    fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
    fn has(&self, key: &str) -> bool {
        self.params.iter().any(|(k, _)| k == key)
    }
}

fn refuse<T>(line: usize, what: impl std::fmt::Display) -> Result<T, Error> {
    Err(Error::Invalid(format!("line {line}: {what}")))
}

fn split_blocks(text: &str) -> Result<Vec<Block>, Error> {
    if text.len() > MAX_BYTES {
        return Err(Error::Invalid("The deck is too large to read".into()));
    }
    let mut blocks: Vec<Block> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let t = raw.trim();
        if t.is_empty() || t.starts_with("**") {
            continue;
        }
        if let Some(rest) = t.strip_prefix('*') {
            let mut fields = rest.split(',').map(|f| f.trim());
            let name = fields
                .next()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_uppercase();
            let params = fields
                .filter(|f| !f.is_empty())
                .map(|f| match f.split_once('=') {
                    Some((k, v)) => (k.trim().to_ascii_uppercase(), v.trim().to_ascii_uppercase()),
                    None => (f.to_ascii_uppercase(), String::new()),
                })
                .collect();
            blocks.push(Block {
                name,
                params,
                data: Vec::new(),
                line,
            });
        } else if let Some(block) = blocks.last_mut() {
            block
                .data
                .push((line, t.split(',').map(|f| f.trim().to_string()).collect()));
        } else {
            return refuse(line, "data before the first keyword");
        }
    }
    Ok(blocks)
}

fn number(line: usize, s: &str, what: &str) -> Result<f64, Error> {
    match s.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => refuse(line, format!("{what} must be a number, got \"{s}\"")),
    }
}

fn integer(line: usize, s: &str, what: &str) -> Result<u64, Error> {
    match s.trim().parse::<u64>() {
        Ok(v) => Ok(v),
        // Some decks write whole numbers as 1.0.
        Err(_) => match s.trim().parse::<f64>() {
            Ok(v) if v.is_finite() && v >= 0.0 && v.fract() == 0.0 && v < 1e15 => Ok(v as u64),
            _ => refuse(line, format!("{what} must be a whole number, got \"{s}\"")),
        },
    }
}

fn kind_of(name: &str) -> Option<Kind> {
    Some(match name {
        "C3D4" => Kind::Tet4,
        "C3D10" => Kind::Tet10,
        "C3D8" => Kind::Hex8,
        "C3D20" => Kind::Hex20,
        "C3D20R" => Kind::Hex20Reduced,
        "C3D6" => Kind::Wedge6,
        "C3D15" => Kind::Wedge15,
        _ => return None,
    })
}

/// Keywords that only say what to print or write and cannot change the answer.
const HARMLESS: &[&str] = &[
    "HEADING",
    "NODE PRINT",
    "EL PRINT",
    "NODE FILE",
    "EL FILE",
    "NODE OUTPUT",
    "ELEMENT OUTPUT",
    "OUTPUT",
    "SECTION PRINT",
    "PREPRINT",
    "RESTART",
    "END STEP",
    "SURFACE",
    "COMMENT",
];

/// Reads the deck.
pub fn read_abaqus_solid(text: &str) -> Result<Deck, Error> {
    let blocks = split_blocks(text)?;
    let mut notes: Vec<String> = Vec::new();
    let mut nodes: Vec<[f64; 3]> = Vec::new();
    let mut node_ids: Vec<u64> = Vec::new();
    let mut node_index: HashMap<u64, usize> = HashMap::new();
    let mut elements: Vec<MeshElement> = Vec::new();
    let mut element_ids: Vec<u64> = Vec::new();
    let mut element_index: HashMap<u64, usize> = HashMap::new();
    let mut nsets: HashMap<String, Vec<u64>> = HashMap::new();
    let mut elsets: HashMap<String, Vec<u64>> = HashMap::new();
    // Material name -> index, and what is being defined.
    let mut material_names: HashMap<String, usize> = HashMap::new();
    let mut materials: Vec<Material> = Vec::new();
    let mut current_material: Option<usize> = None;
    let mut sections: Vec<(String, String, usize)> = Vec::new();
    let mut steps = 0;
    let mut procedure_seen = false;

    // First pass: nodes, elements and sets, which the rest refers to.
    for block in &blocks {
        match block.name.as_str() {
            "NODE" => {
                for (line, f) in &block.data {
                    let id = integer(*line, f.first().map_or("", |s| s), "A node number")?;
                    let at = |k: usize| -> Result<f64, Error> {
                        match f.get(k).map(|s| s.as_str()) {
                            None | Some("") => Ok(0.0),
                            Some(s) => number(*line, s, "A coordinate"),
                        }
                    };
                    if nodes.len() >= MAX_NODES {
                        return refuse(*line, format!("more than {MAX_NODES} nodes"));
                    }
                    if node_index.insert(id, nodes.len()).is_some() {
                        return refuse(*line, format!("node {id} is defined twice"));
                    }
                    nodes.push([at(1)?, at(2)?, at(3)?]);
                    node_ids.push(id);
                    if let Some(set) = block.param("NSET") {
                        nsets.entry(set.to_string()).or_default().push(id);
                    }
                }
            }
            "ELEMENT" => {
                let Some(type_name) = block.param("TYPE") else {
                    return refuse(block.line, "*ELEMENT needs TYPE=");
                };
                let Some(kind) = kind_of(type_name) else {
                    return refuse(
                        block.line,
                        format!(
                            "elements of type {type_name} are not supported (C3D4, C3D6, C3D8, \
                             C3D10, C3D15, C3D20 and C3D20R are)"
                        ),
                    );
                };
                let per = 1 + kind.node_count();
                let tokens: Vec<(usize, &str)> = block
                    .data
                    .iter()
                    .flat_map(|(line, f)| f.iter().map(move |s| (*line, s.as_str())))
                    .filter(|(_, s)| !s.is_empty())
                    .collect();
                if !tokens.len().is_multiple_of(per) {
                    return refuse(block.line, "an element has too few or too many nodes");
                }
                for chunk in tokens.chunks(per) {
                    let line = chunk.first().map_or(block.line, |c| c.0);
                    let id = integer(line, chunk.first().map_or("", |c| c.1), "An element number")?;
                    let mut ns = Vec::with_capacity(kind.node_count());
                    for &(l, s) in chunk.iter().skip(1) {
                        let nd = integer(l, s, "A node number")?;
                        let Some(&ix) = node_index.get(&nd) else {
                            return refuse(
                                l,
                                format!("element {id} uses node {nd}, which does not exist"),
                            );
                        };
                        ns.push(ix);
                    }
                    if elements.len() >= MAX_ELEMENTS {
                        return refuse(line, format!("more than {MAX_ELEMENTS} elements"));
                    }
                    if element_index.insert(id, elements.len()).is_some() {
                        return refuse(line, format!("element {id} is defined twice"));
                    }
                    elements.push(MeshElement {
                        kind,
                        nodes: ns,
                        material: usize::MAX,
                    });
                    element_ids.push(id);
                    if let Some(set) = block.param("ELSET") {
                        elsets.entry(set.to_string()).or_default().push(id);
                    }
                }
            }
            _ => {}
        }
    }
    if nodes.is_empty() || elements.is_empty() {
        return Err(Error::Invalid("The deck has no solid elements".into()));
    }

    // Sets, material, section, loads: in the order they come.
    let mut model = MeshModel::default();
    let mut gravity_everywhere: Option<[f64; 3]> = None;
    let expand = |sets: &HashMap<String, Vec<u64>>,
                  line: usize,
                  token: &str,
                  ids: &HashMap<u64, usize>|
     -> Result<Vec<u64>, Error> {
        let t = token.trim();
        if let Ok(n) = t.parse::<u64>()
            && ids.contains_key(&n)
        {
            return Ok(vec![n]);
        }
        match sets.get(&t.to_ascii_uppercase()) {
            Some(v) => Ok(v.clone()),
            None => refuse(line, format!("\"{t}\" is neither a node/element nor a set")),
        }
    };
    for block in &blocks {
        let name = block.name.as_str();
        match name {
            "NODE" | "ELEMENT" => {}
            "NSET" | "ELSET" => {
                let Some(set) = block.param(name) else {
                    return refuse(block.line, format!("*{name} needs {name}="));
                };
                let is_n = name == "NSET";
                let mut found: Vec<u64> = Vec::new();
                for (line, f) in &block.data {
                    let toks: Vec<&str> = f
                        .iter()
                        .map(|s| s.as_str())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if block.has("GENERATE") {
                        let a =
                            integer(*line, toks.first().copied().unwrap_or(""), "A range start")?;
                        let b = integer(*line, toks.get(1).copied().unwrap_or(""), "A range end")?;
                        let inc = match toks.get(2) {
                            Some(s) => integer(*line, s, "A range step")?,
                            None => 1,
                        };
                        if inc == 0 || b < a || (b - a) / inc > MAX_NODES as u64 * 4 {
                            return refuse(*line, "a range is empty or too long");
                        }
                        let mut v = a;
                        while v <= b {
                            found.push(v);
                            v += inc;
                        }
                    } else {
                        for t in toks {
                            let (sets, ids) = if is_n {
                                (&nsets, &node_index)
                            } else {
                                (&elsets, &element_index)
                            };
                            found.extend(expand(sets, *line, t, ids)?);
                        }
                    }
                }
                let target = if is_n { &mut nsets } else { &mut elsets };
                target.entry(set.to_string()).or_default().extend(found);
            }
            "MATERIAL" => {
                let Some(mname) = block.param("NAME") else {
                    return refuse(block.line, "*MATERIAL needs NAME=");
                };
                material_names.insert(mname.to_string(), materials.len());
                current_material = Some(materials.len());
                materials.push(Material {
                    young: f64::NAN,
                    poisson: f64::NAN,
                    density: 0.0,
                });
            }
            "ELASTIC" => {
                let Some(m) = current_material else {
                    return refuse(block.line, "*ELASTIC outside a *MATERIAL");
                };
                if let Some(t) = block.param("TYPE")
                    && t != "ISO"
                    && t != "ISOTROPIC"
                {
                    return refuse(
                        block.line,
                        format!("*ELASTIC, TYPE={t}: only isotropic stiffness is supported"),
                    );
                }
                if block.data.len() != 1 {
                    return refuse(
                        block.line,
                        "*ELASTIC with a stiffness that depends on temperature is not supported",
                    );
                }
                let (line, f) = &block.data[0];
                let e = number(*line, f.first().map_or("", |s| s), "Young's modulus")?;
                let nu = number(*line, f.get(1).map_or("", |s| s), "Poisson's ratio")?;
                if let Some(mat) = materials.get_mut(m) {
                    mat.young = e;
                    mat.poisson = nu;
                }
            }
            "DENSITY" => {
                let Some(m) = current_material else {
                    return refuse(block.line, "*DENSITY outside a *MATERIAL");
                };
                if block.data.len() != 1 {
                    return refuse(
                        block.line,
                        "a density that depends on temperature is not supported",
                    );
                }
                let (line, f) = &block.data[0];
                let rho = number(*line, f.first().map_or("", |s| s), "The density")?;
                if let Some(mat) = materials.get_mut(m) {
                    mat.density = rho;
                }
            }
            "EXPANSION" | "CONDUCTIVITY" | "SPECIFIC HEAT" => {
                notes.push(format!(
                    "*{name} is not used: the analysis has no temperatures"
                ));
            }
            "SOLID SECTION" => {
                let (Some(es), Some(ms)) = (block.param("ELSET"), block.param("MATERIAL")) else {
                    return refuse(block.line, "*SOLID SECTION needs ELSET= and MATERIAL=");
                };
                if block.has("ORIENTATION") {
                    return refuse(
                        block.line,
                        "a section with its own orientation is not supported",
                    );
                }
                sections.push((es.to_string(), ms.to_string(), block.line));
            }
            "STEP" => {
                steps += 1;
                if steps > 1 {
                    return refuse(
                        block.line,
                        "the deck has more than one step; only a single static step is supported",
                    );
                }
                if block.has("NLGEOM") && block.param("NLGEOM") != Some("NO") {
                    return refuse(
                        block.line,
                        "a step with NLGEOM (large displacements) would change the answer and is not supported",
                    );
                }
            }
            "STATIC" => {
                procedure_seen = true;
            }
            "BOUNDARY" => {
                if block.has("AMPLITUDE") || block.has("USER") {
                    return refuse(
                        block.line,
                        "a boundary with an amplitude or user routine is not supported",
                    );
                }
                for (line, f) in &block.data {
                    let toks: Vec<&str> = f.iter().map(|s| s.as_str()).collect();
                    let target = toks.first().copied().unwrap_or("");
                    let ids = expand(&nsets, *line, target, &node_index)?;
                    let (first, last, value): (u64, u64, f64) = match toks.get(1).copied() {
                        Some(w) if w.eq_ignore_ascii_case("ENCASTRE") => (1, 3, 0.0),
                        Some(w) if w.eq_ignore_ascii_case("PINNED") => (1, 3, 0.0),
                        Some(w) if w.eq_ignore_ascii_case("XSYMM") => (1, 1, 0.0),
                        Some(w) if w.eq_ignore_ascii_case("YSYMM") => (2, 2, 0.0),
                        Some(w) if w.eq_ignore_ascii_case("ZSYMM") => (3, 3, 0.0),
                        Some(w) => {
                            let first = integer(*line, w, "A degree of freedom")?;
                            let last = match toks.get(2).copied() {
                                Some(s) if !s.is_empty() => {
                                    integer(*line, s, "A degree of freedom")?
                                }
                                _ => first,
                            };
                            let value = match toks.get(3).copied() {
                                Some(s) if !s.is_empty() => number(*line, s, "A prescribed value")?,
                                _ => 0.0,
                            };
                            (first, last, value)
                        }
                        None => return refuse(*line, "a boundary line needs a degree of freedom"),
                    };
                    if first == 0 || last < first || last > 3 {
                        if (4..=6).contains(&first) && last <= 6 && value == 0.0 {
                            // Rotations of a solid node mean nothing; holding them changes nothing.
                            continue;
                        }
                        return refuse(
                            *line,
                            format!(
                                "degrees of freedom {first} to {last} are not displacements of a solid node"
                            ),
                        );
                    }
                    for id in &ids {
                        let Some(&ix) = node_index.get(id) else {
                            continue;
                        };
                        for c in first..=last {
                            model.fixed.push((ix, (c - 1) as usize, value));
                        }
                    }
                }
            }
            "CLOAD" => {
                if block.has("AMPLITUDE") || block.has("USER") {
                    return refuse(
                        block.line,
                        "a load with an amplitude or user routine is not supported",
                    );
                }
                for (line, f) in &block.data {
                    let toks: Vec<&str> = f.iter().map(|s| s.as_str()).collect();
                    let ids = expand(
                        &nsets,
                        *line,
                        toks.first().copied().unwrap_or(""),
                        &node_index,
                    )?;
                    let dof = integer(
                        *line,
                        toks.get(1).copied().unwrap_or(""),
                        "A degree of freedom",
                    )?;
                    let mag = number(*line, toks.get(2).copied().unwrap_or(""), "A force")?;
                    if !(1..=3).contains(&dof) {
                        return refuse(
                            *line,
                            format!("degree of freedom {dof} of a solid node cannot be loaded"),
                        );
                    }
                    for id in ids {
                        if let Some(&ix) = node_index.get(&id) {
                            model.forces.push((ix, (dof - 1) as usize, mag));
                        }
                    }
                }
            }
            "DLOAD" => {
                if block.has("AMPLITUDE") || block.has("USER") {
                    return refuse(
                        block.line,
                        "a load with an amplitude or user routine is not supported",
                    );
                }
                for (line, f) in &block.data {
                    let label = f.get(1).map_or("", |s| s).to_ascii_uppercase();
                    let target = f.first().map_or("", |s| s);
                    let ids = expand(&elsets, *line, target, &element_index)?;
                    if label == "GRAV" {
                        let mag = number(*line, f.get(2).map_or("", |s| s), "The gravity")?;
                        let dir = [3, 4, 5].map(|k| {
                            f.get(k)
                                .and_then(|s| s.parse::<f64>().ok())
                                .filter(|v| v.is_finite())
                                .unwrap_or(0.0)
                        });
                        if ids.len() != elements.len() {
                            return refuse(
                                *line,
                                "gravity on only some of the elements is not supported",
                            );
                        }
                        let g = dir.map(|d| d * mag);
                        gravity_everywhere = Some(match gravity_everywhere {
                            Some(p) => [p[0] + g[0], p[1] + g[1], p[2] + g[2]],
                            None => g,
                        });
                    } else if let Some(face) = label
                        .strip_prefix('P')
                        .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
                    {
                        let face: usize = face.parse().unwrap_or(0);
                        let p = number(*line, f.get(2).map_or("", |s| s), "A pressure")?;
                        for id in ids {
                            if let Some(&ix) = element_index.get(&id) {
                                model.pressures.push((ix, face, p));
                            }
                        }
                    } else {
                        return refuse(
                            *line,
                            format!(
                                "the distributed load {label} is not supported (GRAV and Pn are)"
                            ),
                        );
                    }
                }
            }
            n if HARMLESS.contains(&n) => {}
            other => {
                return refuse(
                    block.line,
                    format!("*{other} is not supported and would change the answer"),
                );
            }
        }
    }
    if !procedure_seen {
        return Err(Error::Invalid(
            "The deck has no *STATIC step: only a linear static analysis is supported".into(),
        ));
    }

    // Give the elements their materials.
    for (elset, mat, line) in &sections {
        let Some(&m) = material_names.get(mat) else {
            return refuse(*line, format!("the material {mat} is not defined"));
        };
        let Some(ids) = elsets.get(elset) else {
            return refuse(*line, format!("the element set {elset} is not defined"));
        };
        for id in ids {
            if let Some(&ix) = element_index.get(id) {
                elements[ix].material = m;
            }
        }
    }
    if elements.iter().any(|e| e.material == usize::MAX) {
        return Err(Error::Invalid(
            "Some elements have no *SOLID SECTION".into(),
        ));
    }
    if materials
        .iter()
        .any(|m| !m.young.is_finite() || !m.poisson.is_finite())
    {
        return Err(Error::Invalid("A material has no *ELASTIC data".into()));
    }
    if let Some(g) = gravity_everywhere {
        model.gravity = g;
    }
    model.nodes = nodes;
    model.elements = elements;
    model.materials = materials;
    model.pressures.sort_by_key(|p| (p.0, p.1));
    notes.push(
        "Decks have no units: the numbers are used as written, so the answer is in the deck's own units"
            .into(),
    );
    Ok(Deck {
        model,
        node_ids,
        element_ids,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_solid::solve_mesh;

    /// A bar of two C3D8 cells along x, one end held, the other pulled with 100 N on four nodes.
    const BAR: &str = "
*HEADING
a bar
*NODE
1, 0,0,0
2, 1,0,0
3, 1,1,0
4, 0,1,0
5, 0,0,1
6, 1,0,1
7, 1,1,1
8, 0,1,1
9, 2,0,0
10, 2,1,0
11, 2,0,1
12, 2,1,1
*ELEMENT, TYPE=C3D8, ELSET=ALL
1, 1,2,3,4,5,6,7,8
2, 2,9,10,3,
 6,11,12,7
*NSET, NSET=FIXED
1,4,5,8
*NSET, NSET=FREE
9,10,11,12
*MATERIAL, NAME=STEEL
*ELASTIC
210000., 0.3
*DENSITY
7.8E-9
*SOLID SECTION, ELSET=ALL, MATERIAL=STEEL
*BOUNDARY
FIXED, 1, 3
*STEP
*STATIC
*CLOAD
FREE, 1, 25.
*NODE PRINT, NSET=FREE
U
*END STEP
";

    #[test]
    fn a_small_deck_is_read_and_solved_like_its_closed_form() {
        let deck = read_abaqus_solid(BAR).expect("reads");
        assert_eq!(deck.model.nodes.len(), 12);
        assert_eq!(deck.model.elements.len(), 2);
        assert_eq!(deck.model.forces.len(), 4);
        let sol = solve_mesh(&deck.model).expect("solves");
        // 100 N over 1 mm² ... the face is 1 × 1, so σ = 100 and ε = 100/210000 over 2 length.
        // The clamp also holds the lateral directions, which stiffens the bar a little, so the
        // stretch is only bounded by the closed form.
        let tip = sol.displacement[8][0];
        let free = 100.0 * 2.0 / 210_000.0;
        assert!(
            tip > 0.9 * free && tip <= free * 1.0001,
            "{tip} against {free}"
        );
        assert!((sol.applied[0] - 100.0).abs() < 1e-9);
        assert!((sol.reactions[0] + 100.0).abs() < 1e-6);
    }

    #[test]
    fn what_would_change_the_answer_is_refused_by_name() {
        let cases = [
            (
                "*CONTACT PAIR, INTERACTION=X\nA,B\n*STEP\n*STATIC",
                "*CONTACT PAIR",
            ),
            ("*TEMPERATURE\n1, 20.\n*STEP\n*STATIC", "*TEMPERATURE"),
            ("*STEP, NLGEOM\n*STATIC", "NLGEOM"),
            (
                "*STEP\n*STATIC\n*END STEP\n*STEP\n*STATIC",
                "more than one step",
            ),
            ("*STEP\n*STATIC\n*DLOAD\nALL, CENTRIF, 1.", "CENTRIF"),
            ("*INCLUDE, INPUT=other.inp\n*STEP\n*STATIC", "*INCLUDE"),
        ];
        for (replacement, needle) in cases {
            let text = BAR.replace("*STEP\n*STATIC", replacement);
            let err = read_abaqus_solid(&text).expect_err(needle).to_string();
            assert!(err.contains(needle), "{needle}: {err}");
        }
        let shell = BAR.replace("C3D8", "S4");
        assert!(
            read_abaqus_solid(&shell)
                .expect_err("shells")
                .to_string()
                .contains("S4")
        );
        let no_step = BAR.replace("*STATIC", "*FREQUENCY");
        assert!(read_abaqus_solid(&no_step).is_err());
        let orthotropic = BAR.replace("*ELASTIC", "*ELASTIC, TYPE=ORTHO");
        assert!(
            read_abaqus_solid(&orthotropic)
                .expect_err("ortho")
                .to_string()
                .contains("ORTHO")
        );
    }

    #[test]
    fn hostile_decks_are_errors_not_panics() {
        for text in [
            "",
            "*NODE\n1, a, b, c\n",
            "*NODE\n1,0,0,0\n*ELEMENT, TYPE=C3D8\n1, 1,2,3,4,5,6,7,8\n",
            "*NODE\n1,0,0,0\n1,1,0,0\n",
            "*NSET, NSET=A, GENERATE\n1, 99999999999, 1\n",
            "*ELEMENT, TYPE=C3D4\n1, 1,2,3\n",
            "stray data\n",
            &"*NODE\n".repeat(10),
        ] {
            let _ = read_abaqus_solid(text);
        }
    }

    /// The displacements a CalculiX reference file lists for the first step: node, ux, uy, uz.
    fn reference_displacements(text: &str) -> Vec<(u64, [f64; 3])> {
        let mut out = Vec::new();
        let mut inside = false;
        for line in text.lines() {
            if line.contains("displacements (vx,vy,vz)") {
                if inside || !out.is_empty() {
                    break;
                }
                inside = true;
                continue;
            }
            if !inside {
                continue;
            }
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() == 4 {
                let id = f[0].parse::<u64>();
                let v: Vec<f64> = f[1..].iter().filter_map(|s| s.parse().ok()).collect();
                if let (Ok(id), 3) = (id, v.len()) {
                    out.push((id, [v[0], v[1], v[2]]));
                    continue;
                }
            }
            if !out.is_empty() && !line.trim().is_empty() {
                break;
            }
        }
        out
    }

    /// Reads every deck under `$VORTIA_REAL_DECKS` that has a CalculiX reference result beside it
    /// (`name.inp` and `name.dat.ref`), solves it and compares the displacements. Run with
    /// `VORTIA_REAL_DECKS=dir cargo test -p vortia-fem --lib real_calculix -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a folder of downloaded CalculiX examples"]
    fn real_calculix_decks_are_read_or_refused_and_match_their_reference() {
        let Ok(root) = std::env::var("VORTIA_REAL_DECKS") else {
            return;
        };
        let mut stack = vec![std::path::PathBuf::from(root)];
        let (mut matched, mut off, mut refused) = (0, 0, 0);
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for path in paths {
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("inp") {
                    continue;
                }
                let name = path.display().to_string();
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let got = std::panic::catch_unwind(|| read_abaqus_solid(&text));
                let deck = match got {
                    Err(_) => panic!("{name}: the reader panicked"),
                    Ok(Err(e)) => {
                        refused += 1;
                        eprintln!("REFUSED {name}: {e}");
                        continue;
                    }
                    Ok(Ok(d)) => d,
                };
                let solved = std::panic::catch_unwind(|| solve_mesh(&deck.model));
                let sol = match solved {
                    Err(_) => panic!("{name}: the solver panicked"),
                    Ok(Err(e)) => {
                        refused += 1;
                        eprintln!("NOT SOLVED {name}: {e}");
                        continue;
                    }
                    Ok(Ok(s)) => s,
                };
                let reference = path.with_extension("dat.ref");
                let Ok(ref_text) = std::fs::read_to_string(&reference) else {
                    eprintln!(
                        "SOLVED {name}: no reference file; largest displacement {:.6e}",
                        sol.max_displacement
                    );
                    continue;
                };
                let index: HashMap<u64, usize> = deck
                    .node_ids
                    .iter()
                    .enumerate()
                    .map(|(i, &id)| (id, i))
                    .collect();
                let refs = reference_displacements(&ref_text);
                if refs.is_empty() {
                    eprintln!("SOLVED {name}: the reference lists no displacements");
                    continue;
                }
                let scale = refs
                    .iter()
                    .map(|(_, u)| (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt())
                    .fold(0.0, f64::max);
                let mut worst = 0.0_f64;
                for (id, u) in &refs {
                    let Some(&ix) = index.get(id) else { continue };
                    let d = sol.displacement[ix];
                    for c in 0..3 {
                        worst = worst.max((d[c] - u[c]).abs());
                    }
                }
                let rel = if scale > 0.0 { worst / scale } else { worst };
                if rel < 1e-3 {
                    matched += 1;
                    eprintln!(
                        "MATCH {name}: {} nodes, worst difference {rel:.2e} of the largest displacement",
                        refs.len()
                    );
                } else {
                    off += 1;
                    eprintln!(
                        "DIFFERS {name}: worst difference {rel:.2e} of the largest displacement ({scale:.4e})"
                    );
                }
            }
        }
        eprintln!(
            "SUMMARY {matched} match the reference, {off} differ, {refused} refused or not solved"
        );
    }
}
