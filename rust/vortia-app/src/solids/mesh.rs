// SPDX-License-Identifier: GPL-3.0-or-later
//! A solid model read from an Abaqus or CalculiX deck, as the Solids page shows it: the mesh the
//! deck describes (tetrahedra, hexahedra and prisms, linear or quadratic), solved by the general
//! mesh engine, with its surface cut from the faces of the elements rather than from a block.

use super::{Member, Parts, Setup, Skin, Solved, cross, dot, sub};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use vortia_fem::abaqus_solid::read_abaqus_solid;
use vortia_fem::{MeshKind, MeshModel, MeshSolution, solve_mesh};

/// The largest deck the page opens, in bytes (the reader's own limit).
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// The angle between two neighbouring triangles of the surface above which their shared edge is
/// drawn: the cosine of 30°.
const CREASE: f64 = 0.866;

/// The most supports and loads the drawing marks, so that a model with every node held does not
/// bury the surface.
pub const MAX_MARKS: usize = 1500;

/// The units a deck is written in. A deck carries none: its numbers mean whatever its author
/// meant, so the person says, and the model is converted to the metres, newtons and pascals the
/// page works in before it is solved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Units {
    /// Metres, newtons, pascals and kilograms per cubic metre.
    #[default]
    Si,
    /// Millimetres, newtons, megapascals and tonnes per cubic millimetre: how CalculiX decks are
    /// usually written.
    Millimetre,
}

impl Units {
    pub const ALL: [Units; 2] = [Units::Si, Units::Millimetre];

    pub fn title(self) -> &'static str {
        match self {
            Units::Si => "m, N, Pa",
            Units::Millimetre => "mm, N, MPa",
        }
    }

    /// What one length, one stress, one density and one acceleration of the deck are in SI.
    fn factors(self) -> (f64, f64, f64, f64) {
        match self {
            Units::Si => (1.0, 1.0, 1.0, 1.0),
            Units::Millimetre => (1e-3, 1e6, 1e12, 1e-3),
        }
    }
}

/// A mesh with its supports and loads, as a deck gave them.
#[derive(Clone, Debug)]
pub struct Imported {
    /// The file it came from, without its folder.
    pub name: String,
    /// The mesh as the deck has it, moved so that its lowest corner is the origin.
    pub source: Arc<MeshModel>,
    pub units: Units,
    /// The same model in metres, newtons and pascals: what is solved and drawn.
    pub model: Arc<MeshModel>,
    /// What the reader had to say about the deck.
    pub notes: Vec<String>,
}

impl PartialEq for Imported {
    /// The same model is the same read, so the page never compares a mesh node by node.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.model, &other.model)
    }
}

impl Imported {
    /// Reads the deck at `path`.
    pub fn read(path: &Path) -> Result<Self, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("cannot read the file: {e}"))?;
        if meta.len() > MAX_BYTES {
            return Err("the file is too large to open".to_owned());
        }
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read the file: {e}"))?;
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        Self::from_text(name, &String::from_utf8_lossy(&bytes))
    }

    /// Reads a deck already in memory.
    pub fn from_text(name: String, text: &str) -> Result<Self, String> {
        let deck = read_abaqus_solid(text).map_err(|e| e.to_string())?;
        let mut model = deck.model;
        if model.nodes.is_empty() || model.elements.is_empty() {
            return Err("The deck has no solid elements".to_owned());
        }
        let (low, _) = bounds(&model.nodes);
        for p in &mut model.nodes {
            for (c, l) in p.iter_mut().zip(low) {
                *c -= l;
            }
        }
        Ok(Self {
            name,
            source: Arc::new(model.clone()),
            units: Units::Si,
            model: Arc::new(model),
            notes: deck.notes,
        })
    }

    /// The same deck read in other units.
    pub fn with_units(&self, units: Units) -> Self {
        let (length, stress, density, acceleration) = units.factors();
        let mut model = (*self.source).clone();
        for p in &mut model.nodes {
            p.iter_mut().for_each(|c| *c *= length);
        }
        for m in &mut model.materials {
            m.young *= stress;
            m.density *= density;
        }
        for f in &mut model.fixed {
            f.2 *= length;
        }
        for q in &mut model.pressures {
            q.2 *= stress;
        }
        model.gravity.iter_mut().for_each(|g| *g *= acceleration);
        Self {
            units,
            model: Arc::new(model),
            ..self.clone()
        }
    }

    /// The sides of the box round the mesh.
    pub fn extent(&self) -> [f64; 3] {
        let (low, high) = bounds(&self.model.nodes);
        let sides: [f64; 3] = std::array::from_fn(|k| {
            high.get(k).copied().unwrap_or(0.0) - low.get(k).copied().unwrap_or(0.0)
        });
        let longest = sides.iter().copied().fold(0.0_f64, f64::max);
        let floor = if longest > 0.0 { longest * 1e-6 } else { 1.0 };
        sides.map(|s| s.max(floor))
    }

    /// How many elements there are of each kind, in the order of [`KINDS`].
    pub fn counts(&self) -> Vec<(MeshKind, usize)> {
        KINDS
            .iter()
            .filter_map(|&kind| {
                let n = self
                    .model
                    .elements
                    .iter()
                    .filter(|e| e.kind == kind)
                    .count();
                (n > 0).then_some((kind, n))
            })
            .collect()
    }
}

/// The element kinds the engine knows, in the order the page lists them.
pub const KINDS: [MeshKind; 7] = [
    MeshKind::Tet4,
    MeshKind::Tet10,
    MeshKind::Hex8,
    MeshKind::Hex20,
    MeshKind::Hex20Reduced,
    MeshKind::Wedge6,
    MeshKind::Wedge15,
];

/// What an element kind is called on the page.
pub fn kind_title(kind: MeshKind) -> &'static str {
    match kind {
        MeshKind::Tet4 => "Tetrahedra of 4 nodes",
        MeshKind::Tet10 => "Tetrahedra of 10 nodes",
        MeshKind::Hex8 => "Hexahedra of 8 nodes",
        MeshKind::Hex20 => "Hexahedra of 20 nodes",
        MeshKind::Hex20Reduced => "Hexahedra of 20 nodes, reduced integration",
        MeshKind::Wedge6 => "Prisms of 6 nodes",
        MeshKind::Wedge15 => "Prisms of 15 nodes",
    }
}

/// The lowest and the highest coordinate on each axis.
fn bounds(nodes: &[[f64; 3]]) -> ([f64; 3], [f64; 3]) {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for p in nodes {
        for ((l, h), v) in low.iter_mut().zip(&mut high).zip(p) {
            *l = l.min(*v);
            *h = h.max(*v);
        }
    }
    if low.iter().chain(&high).all(|v| v.is_finite()) {
        (low, high)
    } else {
        ([0.0; 3], [1.0; 3])
    }
}

/// How many of an element's nodes are corners: the rest are midpoints of edges.
fn corner_count(kind: MeshKind) -> usize {
    match kind {
        MeshKind::Tet4 | MeshKind::Tet10 => 4,
        MeshKind::Hex8 | MeshKind::Hex20 | MeshKind::Hex20Reduced => 8,
        MeshKind::Wedge6 | MeshKind::Wedge15 => 6,
    }
}

/// Solves the mesh of a deck and cuts its surface.
pub fn solve(imported: &Imported, setup: &Setup) -> Result<Solved, String> {
    let solution = solve_mesh(&imported.model).map_err(|e| e.to_string())?;
    Ok(Solved::from_mesh(solution, imported, setup.clone()))
}

/// A face of an element on the surface: its corners as the element lists them.
struct Face {
    corners: Vec<usize>,
    element: usize,
}

impl Solved {
    /// What the page draws of the answer for a mesh: the faces that belong to one element only are
    /// the surface, and each element spreads its stress to its own nodes.
    pub fn from_mesh(solution: MeshSolution, imported: &Imported, setup: Setup) -> Self {
        let model = &imported.model;
        let node = |i: usize| model.nodes.get(i).copied().unwrap_or([0.0; 3]);

        // Every face of every element, counted by the set of its corners.
        let mut seen: HashMap<Vec<usize>, (usize, Face)> = HashMap::new();
        let mut members = Vec::with_capacity(model.elements.len());
        let mut mass = 0.0;
        for (e, element) in model.elements.iter().enumerate() {
            let corners = corner_count(element.kind);
            let centre = centroid(
                element
                    .nodes
                    .iter()
                    .take(corners)
                    .map(|&i| node(i))
                    .collect::<Vec<_>>()
                    .as_slice(),
            );
            let mut volume = 0.0;
            for face in element.kind.faces() {
                let count = if matches!(face.len(), 3 | 6) { 3 } else { 4 };
                let ids: Vec<usize> = face
                    .iter()
                    .take(count)
                    .filter_map(|&k| element.nodes.get(k.wrapping_sub(1)).copied())
                    .collect();
                if ids.len() != count {
                    continue;
                }
                // The volume of the pyramid from the middle of the element to the face.
                for tri in fan(&ids) {
                    let [a, b, c] = tri.map(node);
                    volume +=
                        dot(cross(sub(a, centre), sub(b, centre)), sub(c, centre)).abs() / 6.0;
                }
                let mut key = ids.clone();
                key.sort_unstable();
                seen.entry(key).and_modify(|(n, _)| *n += 1).or_insert((
                    1,
                    Face {
                        corners: ids,
                        element: e,
                    },
                ));
            }
            let density = model
                .materials
                .get(element.material)
                .map_or(0.0, |m| m.density);
            mass += density * volume;
            members.push(Member {
                nodes: element.nodes.clone(),
                volume,
                element: e,
            });
        }

        let mut skin: Vec<Skin> = Vec::new();
        for (count, face) in seen.values() {
            if *count != 1 {
                continue;
            }
            let Some(element) = model.elements.get(face.element) else {
                continue;
            };
            let corners = corner_count(element.kind);
            let inside = centroid(
                &element
                    .nodes
                    .iter()
                    .take(corners)
                    .map(|&i| node(i))
                    .collect::<Vec<_>>(),
            );
            for tri in fan(&face.corners) {
                let [a, b, c] = tri;
                let n = cross(sub(node(b), node(a)), sub(node(c), node(a)));
                // Wound so that the normal points away from the element.
                let (tri, n) = if dot(n, sub(inside, node(a))) > 0.0 {
                    ([a, c, b], n.map(|v| -v))
                } else {
                    (tri, n)
                };
                let length = dot(n, n).sqrt();
                if length <= 0.0 {
                    continue;
                }
                skin.push(Skin {
                    nodes: tri,
                    patch: 0,
                    normal: n.map(|v| v / length),
                });
            }
        }
        // A stable order, so the drawing does not shimmer from one solve to the next.
        skin.sort_by_key(|s| s.nodes);

        let count = model.nodes.len();
        let mut on_skin = vec![false; count];
        let mut sides: HashMap<[usize; 2], Vec<usize>> = HashMap::new();
        for (t, s) in skin.iter().enumerate() {
            for k in 0..3 {
                let (Some(&a), Some(&b)) = (s.nodes.get(k), s.nodes.get((k + 1) % 3)) else {
                    continue;
                };
                if let Some(slot) = on_skin.get_mut(a) {
                    *slot = true;
                }
                sides.entry([a.min(b), a.max(b)]).or_default().push(t);
            }
        }
        let mut edges: Vec<(usize, usize, usize, usize)> = sides
            .iter()
            .filter_map(|(pair, owners)| {
                let (&a, &b) = (owners.first()?, owners.get(1)?);
                let (na, nb) = (skin.get(a)?.normal, skin.get(b)?.normal);
                (owners.len() == 2 && dot(na, nb) < CREASE).then_some((pair[0], pair[1], a, b))
            })
            .collect();
        edges.sort_unstable();

        let solid = vortia_fem::solid::SolidSolution {
            nodes: model.nodes.clone(),
            tets: Vec::new(),
            displacement: solution.displacement,
            stress: solution.stress,
            von_mises: solution.von_mises,
            max_von_mises: solution.max_von_mises,
            max_displacement: solution.max_displacement,
            reactions: solution.reactions,
            applied: solution.applied,
            volume: solution.volume,
            iterations: solution.iterations,
            patches: Vec::new(),
            skin: Vec::new(),
        };
        Self::assemble(Parts {
            solution: solid,
            setup,
            skin,
            edges,
            corners: [0; 8],
            on_skin,
            members,
            mass: Some(mass),
        })
    }
}

/// The mean of some points.
fn centroid(points: &[[f64; 3]]) -> [f64; 3] {
    let n = points.len().max(1) as f64;
    let sum = points
        .iter()
        .fold([0.0; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
    sum.map(|v| v / n)
}

/// The triangles of a face of three or four corners: the face itself, or two halves of it.
fn fan(ids: &[usize]) -> Vec<[usize; 3]> {
    match *ids {
        [a, b, c] => vec![[a, b, c]],
        [a, b, c, d] => vec![[a, b, c], [a, c, d]],
        _ => Vec::new(),
    }
}

/// The nodes of the deck that are held, as each of them once, evenly thinned to `limit`.
pub fn held_nodes(model: &MeshModel, limit: usize) -> Vec<usize> {
    let mut nodes: Vec<usize> = model.fixed.iter().map(|&(n, _, _)| n).collect();
    nodes.sort_unstable();
    nodes.dedup();
    thin(nodes, limit)
}

/// The nodes with a force on them, each with the sum of its forces, evenly thinned to `limit`.
pub fn loaded_nodes(model: &MeshModel, limit: usize) -> Vec<(usize, [f64; 3])> {
    let mut sums: HashMap<usize, [f64; 3]> = HashMap::new();
    for &(n, component, value) in &model.forces {
        if let Some(slot) = sums.entry(n).or_default().get_mut(component) {
            *slot += value;
        }
    }
    let mut rows: Vec<(usize, [f64; 3])> = sums.into_iter().collect();
    rows.sort_unstable_by_key(|r| r.0);
    thin(rows, limit)
}

fn thin<T>(rows: Vec<T>, limit: usize) -> Vec<T> {
    if rows.len() <= limit || limit == 0 {
        return rows;
    }
    let step = rows.len().div_ceil(limit);
    rows.into_iter().step_by(step).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solids::{Outcome, Solids};

    /// A 2 × 1 × 1 block of two C3D8 elements held at x = 0 and pulled at x = 2, in a deck.
    const DECK: &str = "*HEADING\nbar\n*NODE\n\
        1,0,0,0\n2,1,0,0\n3,2,0,0\n4,0,1,0\n5,1,1,0\n6,2,1,0\n\
        7,0,0,1\n8,1,0,1\n9,2,0,1\n10,0,1,1\n11,1,1,1\n12,2,1,1\n\
        *ELEMENT, TYPE=C3D8, ELSET=ALL\n1,1,2,5,4,7,8,11,10\n2,2,3,6,5,8,9,12,11\n\
        *MATERIAL, NAME=STEEL\n*ELASTIC\n210000.,0.3\n*DENSITY\n7.85e-9\n\
        *SOLID SECTION, ELSET=ALL, MATERIAL=STEEL\n\
        *NSET, NSET=FIXED\n1,4,7,10\n*BOUNDARY\nFIXED,1,1\n1,2,3\n4,3,3\n7,2,2\n\
        *STEP\n*STATIC\n*CLOAD\n3,1,25\n6,1,25\n9,1,25\n12,1,25\n*END STEP\n";

    fn page() -> Solids {
        let mut page = Solids::new("");
        page.use_imported(Imported::from_text("bar.inp".to_owned(), DECK).unwrap());
        page
    }

    #[test]
    fn a_deck_replaces_the_block_and_the_box_is_that_of_the_mesh() {
        let page = page();
        assert!(!page.setup.is_block());
        assert_eq!(page.setup.patch_count(), 0);
        let size = page.setup.size;
        assert!(
            (size[0] - 2.0).abs() < 1e-12 && (size[1] - 1.0).abs() < 1e-12,
            "{size:?}"
        );
        let imported = page.setup.imported.as_ref().unwrap();
        assert_eq!(imported.counts(), vec![(MeshKind::Hex8, 2)]);
    }

    #[test]
    fn a_pulled_bar_stretches_by_force_times_length_over_stiffness_and_balances() {
        let solved = page().solve_now().expect("the deck solves");
        let sol = &solved.solution;
        // 100 N over 1 mm² of area: σ = 100 and δ = σL/E = 100 · 2 / 210000.
        let tip = sol.displacement.get(2).copied().unwrap();
        assert!((tip[0] - 100.0 * 2.0 / 210_000.0).abs() < 1e-9, "{tip:?}");
        assert!(sol.max_displacement >= tip[0]);
        assert!((sol.reactions[0] + sol.applied[0]).abs() < 1e-8);
        assert!((sol.applied[0] - 100.0).abs() < 1e-9);
        assert!((sol.max_von_mises - 100.0).abs() < 1e-6 * 100.0);
    }

    #[test]
    fn the_same_deck_in_millimetres_gives_the_same_bar_in_metres() {
        // The deck is written in mm, N and MPa: a 2 mm bar of 1 mm² pulled by 100 N.
        let mut page = page();
        page.set_deck_units(Units::Millimetre);
        let size = page.setup.size;
        assert!((size[0] - 2e-3).abs() < 1e-15, "{size:?}");
        let solved = page.solve_now().expect("the deck solves");
        let tip = solved.solution.displacement.get(2).copied().unwrap();
        // σ = 100 MPa, δ = σL/E = 100 · 2 / 210000 mm = 9.5238e-4 mm.
        assert!(
            (tip[0] - 100.0 * 2.0 / 210_000.0 * 1e-3).abs() < 1e-12,
            "{tip:?}"
        );
        assert!((solved.solution.max_von_mises - 100e6).abs() < 1.0);
        assert!((solved.solution.applied[0] - 100.0).abs() < 1e-9);
        // 2 mm³ of 7.85e-9 t/mm³ is 15.7 mg.
        assert!(
            (solved.mass() - 2.0 * 7.85e-9 * 1e3).abs() < 1e-15,
            "{}",
            solved.mass()
        );
        // Back to the first reading is the first model.
        page.set_deck_units(Units::Si);
        assert!((page.setup.size[0] - 2.0).abs() < 1e-12);
    }

    #[test]
    fn the_surface_of_a_box_of_hexahedra_is_closed_and_has_the_area_of_the_box() {
        let solved = page().solve_now().expect("the deck solves");
        // 2 · (2·1 + 2·1 + 1·1) = 10 in area, as triangles of a closed surface.
        let node = |i: usize| solved.solution.nodes[i];
        let area: f64 = solved
            .skin
            .iter()
            .map(|s| {
                let [a, b, c] = s.nodes;
                let n = cross(sub(node(b), node(a)), sub(node(c), node(a)));
                dot(n, n).sqrt() / 2.0
            })
            .sum();
        assert!((area - 10.0).abs() < 1e-9, "{area}");
        // Every edge of the closed surface is shared by two triangles.
        let mut sides: HashMap<[usize; 2], usize> = HashMap::new();
        for s in &solved.skin {
            for k in 0..3 {
                let (a, b) = (s.nodes[k], s.nodes[(k + 1) % 3]);
                *sides.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
        assert!(sides.values().all(|&n| n == 2));
        // The twelve edges of a box are creases; the diagonals of the faces are not.
        assert!(solved.edges.len() >= 12);
        // The normals point away from the body: the one on the face at x = 2 points along +x.
        let far = solved
            .skin
            .iter()
            .filter(|s| s.nodes.iter().all(|&i| (node(i)[0] - 2.0).abs() < 1e-12));
        assert!(far.count() > 0);
        assert!(
            solved
                .skin
                .iter()
                .filter(|s| s.nodes.iter().all(|&i| (node(i)[0] - 2.0).abs() < 1e-12))
                .all(|s| s.normal[0] > 0.99)
        );
    }

    #[test]
    fn the_mass_and_the_fields_come_from_the_deck() {
        let solved = page().solve_now().expect("the deck solves");
        // 2 mm³ of 7.85e-9 t/mm³.
        assert!((solved.mass() - 2.0 * 7.85e-9).abs() < 1e-18);
        assert_eq!(solved.safety(), None);
        let vm = solved.field(crate::solids::Field::VonMises);
        assert_eq!(vm.len(), 12);
        assert!(vm.iter().all(|v| (v - 100.0).abs() < 1e-4));
    }

    #[test]
    fn the_page_solves_a_deck_on_its_worker_and_leaves_the_block_when_asked() {
        let mut page = page();
        let ctx = eframe::egui::Context::default();
        for _ in 0..400 {
            page.tick(&ctx);
            if matches!(page.outcome, Outcome::Solved(_)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(page.outcome, Outcome::Solved(_)));
        page.use_block();
        assert!(page.setup.is_block());
        assert!(page.shown().is_none());
    }

    #[test]
    fn a_deck_without_solids_or_with_nothing_in_it_is_an_error() {
        assert!(Imported::from_text("x.inp".to_owned(), "").is_err());
        assert!(Imported::from_text("x.inp".to_owned(), "*NODE\n1,0,0,0\n").is_err());
        assert!(Imported::read(Path::new("/no/such/file.inp")).is_err());
    }

    #[test]
    fn the_marks_are_the_held_and_loaded_nodes_each_once_and_bounded() {
        let imported = Imported::from_text("bar.inp".to_owned(), DECK).unwrap();
        assert_eq!(held_nodes(&imported.model, MAX_MARKS), vec![0, 3, 6, 9]);
        let loads = loaded_nodes(&imported.model, MAX_MARKS);
        assert_eq!(loads.len(), 4);
        assert!(loads.iter().all(|(_, f)| (f[0] - 25.0).abs() < 1e-12));
        assert_eq!(held_nodes(&imported.model, 2).len(), 2);
    }
}
