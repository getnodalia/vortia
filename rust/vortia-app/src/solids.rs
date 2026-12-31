// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of the Solids page: a block of material, held and loaded on each of its six faces,
//! cut into tetrahedra and solved on a worker thread whenever anything changes. The drawing and
//! the panels are in `app/solids.rs`; everything here can be tested without a window.

use crate::drawn_plate::{self, Draft, Start};
use crate::heat::Fineness;
use crate::player::Player;
use crate::stage::Stage;
use crate::stress::MATERIALS;
use crate::worker::Job;
use std::collections::HashMap;
use std::sync::Arc;

use vortia_fem::ElasticMaterial as Material;
use vortia_fem::prism::{self, PrismModel, solve_prism_with};
use vortia_fem::solid::{self, Face, Order, SolidModel, SolidSolution, Support, solve_solid_with};
use vortia_sketch::Sketch;

pub mod mesh;
pub use mesh::Imported;

/// The six faces of the block, in the order the page lists them.
pub const FACES: [Face; 6] = [
    Face::XMin,
    Face::XMax,
    Face::YMin,
    Face::YMax,
    Face::ZMin,
    Face::ZMax,
];

/// The frames the load ramp is played in: the last one is the whole load.
pub const RAMP: usize = 48;

/// The name of a face as the page says it. The block stands on its −z face, so z is up.
pub fn face_title(face: Face) -> &'static str {
    match face {
        Face::XMin => "Face −x",
        Face::XMax => "Face +x",
        Face::YMin => "Face −y",
        Face::YMax => "Face +y",
        Face::ZMin => "Face −z (bottom)",
        Face::ZMax => "Face +z (top)",
    }
}

/// Where a face is in [`FACES`].
pub fn face_index(face: Face) -> usize {
    FACES.iter().position(|f| *f == face).unwrap_or(0)
}

/// What a face does: nothing, holds the block, or pushes on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Condition {
    Free,
    Fixed,
    /// Slides in its plane and holds the displacement across it.
    Roller,
    /// A pressure in Pa, pushing into the block when positive.
    Pressure(f64),
    /// A force per area in Pa, in the axes of the block.
    Traction([f64; 3]),
}

/// The kinds of condition a face can have, without their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Free,
    Fixed,
    Roller,
    Pressure,
    Traction,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Free,
        Kind::Fixed,
        Kind::Roller,
        Kind::Pressure,
        Kind::Traction,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Kind::Free => "Free",
            Kind::Fixed => "Fixed",
            Kind::Roller => "Roller",
            Kind::Pressure => "Pressure",
            Kind::Traction => "Force per area",
        }
    }

    pub fn of(condition: Condition) -> Kind {
        match condition {
            Condition::Free => Kind::Free,
            Condition::Fixed => Kind::Fixed,
            Condition::Roller => Kind::Roller,
            Condition::Pressure(_) => Kind::Pressure,
            Condition::Traction(_) => Kind::Traction,
        }
    }

    /// A condition of this kind for the face, keeping what the old one said where it can.
    pub fn convert(self, from: Condition, n: [f64; 3]) -> Condition {
        let (pressure, force) = match from {
            Condition::Pressure(p) => (p, n.map(|c| -p * c)),
            Condition::Traction(t) => (-(t[0] * n[0] + t[1] * n[1] + t[2] * n[2]), t),
            _ => (10e6, n.map(|c| -10e6 * c)),
        };
        match self {
            Kind::Free => Condition::Free,
            Kind::Fixed => Condition::Fixed,
            Kind::Roller => Condition::Roller,
            Kind::Pressure => Condition::Pressure(pressure),
            Kind::Traction => Condition::Traction(force),
        }
    }
}

/// What the colours show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    VonMises,
    Sxx,
    Syy,
    Szz,
    Txy,
    Tyz,
    Tzx,
    Principal1,
    Principal3,
    Displacement,
}

impl Field {
    pub const ALL: [Field; 10] = [
        Field::VonMises,
        Field::Sxx,
        Field::Syy,
        Field::Szz,
        Field::Txy,
        Field::Tyz,
        Field::Tzx,
        Field::Principal1,
        Field::Principal3,
        Field::Displacement,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Field::VonMises => "Von Mises stress",
            Field::Sxx => "Stress σx",
            Field::Syy => "Stress σy",
            Field::Szz => "Stress σz",
            Field::Txy => "Shear stress τxy",
            Field::Tyz => "Shear stress τyz",
            Field::Tzx => "Shear stress τzx",
            Field::Principal1 => "Principal stress σ1",
            Field::Principal3 => "Principal stress σ3",
            Field::Displacement => "Displacement",
        }
    }

    /// Whether the field is a stress (in MPa on the screen) and not a displacement (in mm).
    pub fn is_stress(self) -> bool {
        self != Field::Displacement
    }

    fn index(self) -> usize {
        Field::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }
}

/// How fine a mesh is: the cells along the longest side, the cells across the thinnest, and the
/// most tetrahedra it may come to. Linear tetrahedra are stiff in bending, so a thin member
/// needs several cells across it however long it is.
///
/// Quadratic tetrahedra do not lock, so they reach the same accuracy with about a third of the
/// cells across and a far smaller budget: each carries ten nodes.
fn grain(fineness: Fineness, quadratic: bool) -> (f64, f64, f64) {
    match (quadratic, fineness) {
        (false, Fineness::Coarse) => (8.0, 3.0, 8_000.0),
        (false, Fineness::Medium) => (14.0, 5.0, 30_000.0),
        (false, Fineness::Fine) => (22.0, 8.0, 80_000.0),
        (true, Fineness::Coarse) => (6.0, 2.0, 3_000.0),
        (true, Fineness::Medium) => (10.0, 3.0, 8_000.0),
        (true, Fineness::Fine) => (16.0, 4.0, 20_000.0),
    }
}

/// Everything the person chooses: the same values give the same answer, so a change is
/// whatever differs from what was last asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// The sides along x, y and z in metres.
    pub size: [f64; 3],
    /// An index into [`MATERIALS`], or `MATERIALS.len()` for the custom one.
    pub material: usize,
    pub custom: Material,
    /// The stress at which the custom material yields, in Pa.
    pub custom_yield: f64,
    pub gravity: bool,
    /// The condition on each face of [`FACES`].
    pub faces: [Condition; 6],
    pub fineness: Fineness,
    /// Whether the tetrahedra have a node in the middle of each edge (they do not lock in bending).
    pub quadratic: bool,
    /// A piece the person drew, which replaces the block: its outline pushed out along z.
    pub piece: Option<Piece>,
    /// A mesh read from an Abaqus or CalculiX deck, which replaces the block: its supports and
    /// loads come from the deck, so the page does not edit them.
    pub imported: Option<Imported>,
}

/// An outline pushed out along z, held and loaded on each of the lines of its outline and on its
/// two ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The outline in millimetres: the first loop is the outside, the others are holes.
    pub sketch: Sketch,
    /// The extent along z in metres.
    pub depth: f64,
    /// The condition on each patch, by name: the lines of the outline in order of first
    /// appearance, then [`prism::BOTTOM`] and [`prism::TOP`].
    pub conditions: Vec<(String, Condition)>,
}

/// The most tetrahedra a drawn piece is cut into, by fineness.
fn piece_budget(fineness: Fineness, quadratic: bool) -> f64 {
    grain(fineness, quadratic).2
}

impl Default for Setup {
    fn default() -> Self {
        cantilever()
    }
}

impl Setup {
    pub fn properties(&self) -> Material {
        MATERIALS
            .get(self.material)
            .map_or(self.custom, |(_, m, _)| *m)
    }

    /// The stress at which the material in use yields, in Pa.
    pub fn yield_strength(&self) -> f64 {
        MATERIALS
            .get(self.material)
            .map_or(self.custom_yield, |(_, _, y)| *y)
    }

    pub fn condition(&self, face: Face) -> Condition {
        self.faces
            .get(face_index(face))
            .copied()
            .unwrap_or(Condition::Free)
    }

    /// The cells along each side: about the same size every way, at least one, and not more
    /// tetrahedra than the fineness allows.
    pub fn divisions(&self) -> [usize; 3] {
        let (along, across, most) = grain(self.fineness, self.quadratic);
        let longest = self.size.iter().copied().fold(0.0_f64, f64::max);
        let thinnest = self.size.iter().copied().fold(f64::INFINITY, f64::min);
        let mut h = (longest / along).min(thinnest / across);
        let count = |h: f64| {
            self.size
                .iter()
                .map(|s| (s / h).round().max(1.0))
                .product::<f64>()
                * 6.0
        };
        // Coarsen until it fits; a side cannot have fewer than one cell, so this is not a cube root.
        for _ in 0..200 {
            if !(h > 0.0 && h.is_finite() && count(h) > most) {
                break;
            }
            h *= 1.05;
        }
        self.size.map(|s| {
            if h > 0.0 && h.is_finite() {
                ((s / h).round() as usize).clamp(1, solid::MAX_DIVISIONS)
            } else {
                1
            }
        })
    }

    /// Puts every number back inside what the block can be.
    pub fn normalise(&mut self) {
        let fix = |v: &mut f64, lo: f64, hi: f64| {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { lo };
        };
        if self.imported.is_none() {
            for side in &mut self.size {
                fix(side, 0.01, 100.0);
            }
        }
        for c in &mut self.faces {
            *c = clean(*c);
        }
        if let Some(piece) = &mut self.piece {
            fix(&mut piece.depth, 0.001, 10.0);
            for (_, c) in &mut piece.conditions {
                *c = clean(*c);
            }
            if let Ok(loops) = drawn_plate::loops(&piece.sketch) {
                let mut names = drawn_plate::names(&loops);
                names.push(prism::BOTTOM.to_owned());
                names.push(prism::TOP.to_owned());
                drawn_plate::reconcile(&mut piece.conditions, &names, Condition::Free);
                if let Some([x0, y0, x1, y1]) = drawn_plate::bounds(&loops) {
                    self.size = [x1 - x0, y1 - y0, piece.depth];
                }
            } else {
                self.size[2] = piece.depth;
            }
        }
        let m = &mut self.custom;
        fix(&mut m.young, 1e6, 1e13);
        fix(&mut m.poisson, 0.0, 0.45);
        fix(&mut m.density, 1.0, 1e5);
        fix(&mut self.custom_yield, 1e5, 1e11);
    }

    /// The outline of the piece as loops, when there is one and it is closed.
    pub fn piece_loops(&self) -> Option<vortia_sketch::Loops> {
        self.piece
            .as_ref()
            .and_then(|p| drawn_plate::loops(&p.sketch).ok())
    }

    /// Whether the solid is the block of the page, with its six faces to pick.
    pub fn is_block(&self) -> bool {
        self.piece.is_none() && self.imported.is_none()
    }

    /// Whether there is something to solve: a drawn outline has to be closed first.
    pub fn ready(&self) -> bool {
        self.piece.is_none() || self.piece_loops().is_some()
    }

    /// How many patches there are to hold or load: six faces, or the lines of the outline and
    /// its two ends.
    pub fn patch_count(&self) -> usize {
        if self.imported.is_some() {
            return 0;
        }
        self.piece
            .as_ref()
            .map_or(FACES.len(), |p| p.conditions.len())
    }

    /// The name of patch `i`: the one the person gave a line, [`prism::BOTTOM`] or
    /// [`prism::TOP`]; `None` for a block, whose patches are [`FACES`].
    pub fn patch_name(&self, i: usize) -> Option<&str> {
        self.piece
            .as_ref()
            .and_then(|p| p.conditions.get(i))
            .map(|(n, _)| n.as_str())
    }

    pub fn patch_condition(&self, i: usize) -> Condition {
        match &self.piece {
            Some(p) => p.conditions.get(i).map(|(_, c)| *c),
            None => self.faces.get(i).copied(),
        }
        .unwrap_or(Condition::Free)
    }

    pub fn set_patch_condition(&mut self, i: usize, condition: Condition) {
        let slot = match &mut self.piece {
            Some(p) => p.conditions.get_mut(i).map(|(_, c)| c),
            None => self.faces.get_mut(i),
        };
        if let Some(slot) = slot {
            *slot = condition;
        }
    }

    /// The outward normal a patch starts from when it takes a force: the face's, the end's, and
    /// nothing for a line of the outline (it is curved or inclined as often as not).
    pub fn patch_normal(&self, i: usize) -> [f64; 3] {
        match self.patch_name(i) {
            None => FACES.get(i).map_or([0.0; 3], |f| f.normal()),
            Some(prism::BOTTOM) => [0.0, 0.0, -1.0],
            Some(prism::TOP) => [0.0, 0.0, 1.0],
            Some(_) => [0.0; 3],
        }
    }

    /// The problem the engine solves for a drawn piece: the outline moved to the origin, cut as
    /// finely as the fineness allows.
    pub fn prism_model(&self) -> Option<PrismModel> {
        let piece = self.piece.as_ref()?;
        let loops = drawn_plate::loops(&piece.sketch).ok()?;
        let [x0, y0, x1, y1] = drawn_plate::bounds(&loops)?;
        let mut region = drawn_plate::region(&loops);
        for point in region
            .loops
            .iter_mut()
            .flatten()
            .flat_map(|s| s.points.iter_mut())
        {
            point[0] -= x0;
            point[1] -= y0;
        }
        let (size, layers) = piece_grain(
            [x1 - x0, y1 - y0, piece.depth],
            self.fineness,
            self.quadratic,
        );
        let mut supports = Vec::new();
        let mut loads = Vec::new();
        for (name, condition) in &piece.conditions {
            match *condition {
                Condition::Free => {}
                Condition::Fixed => supports.push((name.clone(), Support::Fixed)),
                Condition::Roller => supports.push((name.clone(), Support::Roller)),
                Condition::Pressure(p) => loads.push((name.clone(), solid::Load::Pressure(p))),
                Condition::Traction(t) => loads.push((name.clone(), solid::Load::Traction(t))),
            }
        }
        Some(PrismModel {
            region,
            size,
            depth: piece.depth,
            layers,
            material: self.properties(),
            supports,
            loads,
            gravity: self.gravity,
        })
    }

    /// The problem the engine solves.
    pub fn model(&self) -> SolidModel {
        let mut supports = Vec::new();
        let mut loads = Vec::new();
        for (face, condition) in FACES.iter().zip(&self.faces) {
            match *condition {
                Condition::Free => {}
                Condition::Fixed => supports.push((*face, Support::Fixed)),
                Condition::Roller => supports.push((*face, Support::Roller)),
                Condition::Pressure(p) => loads.push((*face, solid::Load::Pressure(p))),
                Condition::Traction(t) => loads.push((*face, solid::Load::Traction(t))),
            }
        }
        SolidModel {
            size: self.size,
            divisions: self.divisions(),
            material: self.properties(),
            supports,
            loads,
            gravity: self.gravity,
        }
    }
}

/// A condition with every number inside what the solver accepts.
fn clean(condition: Condition) -> Condition {
    let fix = |v: &mut f64| {
        *v = if v.is_finite() {
            v.clamp(-1e10, 1e10)
        } else {
            -1e10
        };
    };
    match condition {
        Condition::Pressure(mut p) => {
            fix(&mut p);
            Condition::Pressure(p)
        }
        Condition::Traction(mut t) => {
            t.iter_mut().for_each(fix);
            Condition::Traction(t)
        }
        other => other,
    }
}

/// The size of the triangles in the plane and the layers along the depth for a piece with these
/// extents, coarsened until it comes to no more tetrahedra than the fineness allows.
fn piece_grain(extent: [f64; 3], fineness: Fineness, quadratic: bool) -> (f64, usize) {
    let (along, across, _) = grain(fineness, quadratic);
    let longest = extent[0].max(extent[1]).max(1e-6);
    let depth = extent[2].max(1e-6);
    let area = extent[0] * extent[1] * 0.7;
    let layers = |h: f64| (depth / h).round().clamp(1.0, prism::MAX_LAYERS as f64);
    // A triangle of side h covers about 0.43 h², and three tetrahedra fill a prism.
    let tets = |h: f64| 2.3 * area / (h * h) * 3.0 * layers(h);
    let mut h = (longest / along).min(depth / across);
    for _ in 0..300 {
        if !(h > 0.0 && h.is_finite() && tets(h) > piece_budget(fineness, quadratic)) {
            break;
        }
        h *= 1.05;
    }
    if !(h > 0.0 && h.is_finite()) {
        h = longest / along;
    }
    (h, layers(h) as usize)
}

/// A block to start from.
pub struct Example {
    pub id: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub setup: fn() -> Setup,
}

/// The block every example starts from: steel, nothing held, nothing loaded.
fn block(size: [f64; 3], material: usize) -> Setup {
    Setup {
        size,
        material,
        custom: Material::STEEL,
        custom_yield: 250e6,
        gravity: false,
        faces: [Condition::Free; 6],
        fineness: Fineness::Medium,
        quadratic: true,
        piece: None,
        imported: None,
    }
}

fn with(mut setup: Setup, face: Face, condition: Condition) -> Setup {
    if let Some(slot) = setup.faces.get_mut(face_index(face)) {
        *slot = condition;
    }
    setup
}

fn cantilever() -> Setup {
    let b = block([0.6, 0.1, 0.1], 0);
    let b = with(b, Face::XMin, Condition::Fixed);
    with(b, Face::XMax, Condition::Traction([0.0, 0.0, -2e6]))
}

fn column() -> Setup {
    let mut b = block([0.3, 0.3, 1.2], 3);
    b.gravity = true;
    let b = with(b, Face::ZMin, Condition::Fixed);
    with(b, Face::ZMax, Condition::Pressure(3e6))
}

fn hanging_column() -> Setup {
    let mut b = block([0.1, 0.1, 3.0], 0);
    b.gravity = true;
    with(b, Face::ZMax, Condition::Fixed)
}

fn sheared_block() -> Setup {
    let b = block([0.3, 0.3, 0.15], 1);
    let b = with(b, Face::ZMin, Condition::Fixed);
    with(b, Face::ZMax, Condition::Traction([20e6, 0.0, 0.0]))
}

fn uniform_compression() -> Setup {
    let b = block([0.2, 0.2, 0.2], 0);
    let b = with(b, Face::XMin, Condition::Roller);
    let b = with(b, Face::YMin, Condition::Roller);
    let b = with(b, Face::ZMin, Condition::Roller);
    with(b, Face::ZMax, Condition::Pressure(100e6))
}

pub const EXAMPLES: &[Example] = &[
    Example {
        id: "cantilever",
        title: "Cantilever block under a tip load",
        detail: "Steel held at one end and sheared at the other: the root takes the bending.",
        setup: cantilever,
    },
    Example {
        id: "column",
        title: "Concrete column under compression",
        detail: "A pressure on the top and the column's own weight, held at the foot.",
        setup: column,
    },
    Example {
        id: "hanging",
        title: "Steel bar hanging by its own weight",
        detail: "The stress grows towards the top, where the bar is held.",
        setup: hanging_column,
    },
    Example {
        id: "shear",
        title: "Block sheared on its top face",
        detail: "Aluminium held at the foot and pulled sideways on top.",
        setup: sheared_block,
    },
    Example {
        id: "compression",
        title: "Uniform compression between symmetry planes",
        detail: "Three rollers stand in for the rest of the block: the stress is the same everywhere.",
        setup: uniform_compression,
    },
];

// --- the answer --------------------------------------------------------------------------------

/// A triangle on the surface of the block, seen from outside.
#[derive(Clone, Copy, Debug)]
pub struct Skin {
    pub nodes: [usize; 3],
    /// The patch it is on: an index into [`FACES`] for a block, or into the piece's conditions.
    pub patch: usize,
    /// The outward unit normal, before the body deforms.
    pub normal: [f64; 3],
}

/// What the solver said, and what the drawing needs of it: the surface of the block, each field
/// smoothed to the nodes, and the range its colours span.
pub struct Solved {
    pub solution: SolidSolution,
    /// The setup it answers.
    pub setup: Setup,
    /// The triangles of the surface, each with its outward normal on the right-hand side.
    pub skin: Vec<Skin>,
    /// The edges where two faces of the block meet, with the triangles on each side.
    pub edges: Vec<(usize, usize, usize, usize)>,
    /// The node at each corner of the block: bit 0 is x, bit 1 is y, bit 2 is z (set at the far end).
    pub corners: [usize; 8],
    /// Whether each node is on the surface.
    pub on_skin: Vec<bool>,
    /// The largest principal stress anywhere in the block, in Pa.
    pub max_tension: f64,
    /// The smallest principal stress anywhere in the block, in Pa (negative in compression).
    pub max_compression: f64,
    /// Each field of [`Field::ALL`] at the nodes, at the whole load.
    nodal: Vec<Vec<f64>>,
    /// The range of each field over the surface, at the whole load.
    ranges: Vec<(f64, f64)>,
    /// The mass when the material is not the setup's (a model read from a deck has its own).
    mass: Option<f64>,
}

/// An element as the smoothing sees it: the nodes it spreads its stress to, its volume (the
/// weight of that stress) and the index of its answer.
struct Member {
    nodes: Vec<usize>,
    volume: f64,
    element: usize,
}

/// Everything [`Solved::assemble`] needs.
struct Parts {
    solution: SolidSolution,
    setup: Setup,
    skin: Vec<Skin>,
    edges: Vec<(usize, usize, usize, usize)>,
    corners: [usize; 8],
    on_skin: Vec<bool>,
    members: Vec<Member>,
    mass: Option<f64>,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The largest and the smallest of the three principal stresses of `[σx, σy, σz, τxy, τyz, τzx]`.
pub fn principal(s: &[f64; 6]) -> (f64, f64) {
    let [sx, sy, sz, txy, tyz, tzx] = *s;
    let off = txy * txy + tyz * tyz + tzx * tzx;
    let q = (sx + sy + sz) / 3.0;
    if off < 1e-18 * (sx * sx + sy * sy + sz * sz).max(1e-300) {
        let hi = sx.max(sy).max(sz);
        let lo = sx.min(sy).min(sz);
        return (hi, lo);
    }
    let p2 = (sx - q).powi(2) + (sy - q).powi(2) + (sz - q).powi(2) + 2.0 * off;
    let p = (p2 / 6.0).sqrt();
    let (b11, b22, b33) = ((sx - q) / p, (sy - q) / p, (sz - q) / p);
    let (b12, b23, b13) = (txy / p, tyz / p, tzx / p);
    let det = b11 * (b22 * b33 - b23 * b23) - b12 * (b12 * b33 - b23 * b13)
        + b13 * (b12 * b23 - b22 * b13);
    let phi = (det / 2.0).clamp(-1.0, 1.0).acos() / 3.0;
    let hi = q + 2.0 * p * phi.cos();
    let lo = q + 2.0 * p * (phi + 2.0 * std::f64::consts::FRAC_PI_3).cos();
    (hi, lo)
}

impl Solved {
    fn new(solution: SolidSolution, setup: Setup) -> Self {
        let n = solution.nodes.len();
        let node = |i: usize| solution.nodes.get(i).copied().unwrap_or([0.0; 3]);
        let tolerance = 1e-6 * setup.size.iter().copied().fold(0.0_f64, f64::max);

        // The faces of the tetrahedra that belong to one tetrahedron only are the surface.
        let mut seen: HashMap<[usize; 3], (u8, [usize; 3])> = HashMap::new();
        for tet in &solution.tets {
            for (opposite, rest) in [
                (0, [1, 2, 3]),
                (1, [0, 2, 3]),
                (2, [0, 1, 3]),
                (3, [0, 1, 2]),
            ] {
                let (Some(&o), Some(&a), Some(&b), Some(&c)) = (
                    tet.get(opposite),
                    tet.get(rest[0]),
                    tet.get(rest[1]),
                    tet.get(rest[2]),
                ) else {
                    continue;
                };
                // Wound so the normal points away from the fourth corner.
                let toward = dot(
                    cross(sub(node(b), node(a)), sub(node(c), node(a))),
                    sub(node(o), node(a)),
                );
                let tri = if toward > 0.0 { [a, c, b] } else { [a, b, c] };
                let mut key = tri;
                key.sort_unstable();
                let entry = seen.entry(key).or_insert((0, tri));
                entry.0 += 1;
            }
        }
        let named: HashMap<[usize; 3], usize> = solution
            .skin
            .iter()
            .map(|(tri, patch)| {
                let mut key = *tri;
                key.sort_unstable();
                (key, *patch)
            })
            .collect();
        let mut skin: Vec<Skin> = seen
            .values()
            .filter(|(count, _)| *count == 1)
            .filter_map(|(_, tri)| {
                let patch = if setup.piece.is_some() {
                    let mut key = *tri;
                    key.sort_unstable();
                    named.get(&key).copied()?
                } else {
                    FACES.iter().position(|face| {
                        let at = if face.is_max() {
                            setup.size.get(face.axis()).copied().unwrap_or(0.0)
                        } else {
                            0.0
                        };
                        tri.iter().all(|&i| {
                            (node(i).get(face.axis()).copied().unwrap_or(f64::NAN) - at).abs()
                                <= tolerance
                        })
                    })?
                };
                let [a, b, c] = *tri;
                let n = cross(sub(node(b), node(a)), sub(node(c), node(a)));
                let length = dot(n, n).sqrt();
                let normal = if length > 0.0 {
                    n.map(|c| c / length)
                } else {
                    [0.0; 3]
                };
                Some(Skin {
                    nodes: *tri,
                    patch,
                    normal,
                })
            })
            .collect();
        // A stable order, so the drawing does not shimmer from one solve to the next.
        skin.sort_by_key(|s| s.nodes);

        let mut on_skin = vec![false; n];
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
                (skin.get(a)?.patch != skin.get(b)?.patch).then_some((pair[0], pair[1], a, b))
            })
            .collect();
        edges.sort_unstable();

        let mut corners = [0usize; 8];
        for (i, p) in solution.nodes.iter().enumerate() {
            let bits = (0..3).try_fold(0usize, |bits, k| {
                let (v, far) = (p.get(k).copied()?, setup.size.get(k).copied()?);
                if v.abs() <= tolerance {
                    Some(bits)
                } else if (v - far).abs() <= tolerance {
                    Some(bits | 1 << k)
                } else {
                    None
                }
            });
            if let Some(slot) = bits.and_then(|b| corners.get_mut(b)) {
                *slot = i;
            }
        }

        let members: Vec<Member> = solution
            .tets
            .iter()
            .enumerate()
            .map(|(e, tet)| {
                let p = |k: usize| tet.get(k).map_or([0.0; 3], |&i| node(i));
                let volume =
                    dot(cross(sub(p(1), p(0)), sub(p(2), p(0))), sub(p(3), p(0))).abs() / 6.0;
                Member {
                    nodes: tet.to_vec(),
                    volume,
                    element: e,
                }
            })
            .collect();
        Self::assemble(Parts {
            solution,
            setup,
            skin,
            edges,
            corners,
            on_skin,
            members,
            mass: None,
        })
    }

    /// Smooths each element's stress to the nodes and gathers what the drawing needs.
    fn assemble(parts: Parts) -> Self {
        let Parts {
            solution,
            setup,
            skin,
            edges,
            corners,
            on_skin,
            members,
            mass,
        } = parts;
        let n = solution.nodes.len();
        // Each stress is constant in an element: at a node, the average over the elements round it,
        // weighted by their volume.
        let mut sums = vec![vec![0.0_f64; n]; Field::ALL.len()];
        let mut weight = vec![0.0_f64; n];
        let (mut max_tension, mut max_compression) = (f64::NEG_INFINITY, f64::INFINITY);
        for member in &members {
            let s = solution
                .stress
                .get(member.element)
                .copied()
                .unwrap_or([0.0; 6]);
            let (hi, lo) = principal(&s);
            max_tension = max_tension.max(hi);
            max_compression = max_compression.min(lo);
            let vm = solution
                .von_mises
                .get(member.element)
                .copied()
                .unwrap_or(0.0);
            let values = [vm, s[0], s[1], s[2], s[3], s[4], s[5], hi, lo];
            for &i in &member.nodes {
                if let Some(w) = weight.get_mut(i) {
                    *w += member.volume;
                }
                for (row, v) in sums.iter_mut().zip(values) {
                    if let Some(slot) = row.get_mut(i) {
                        *slot += member.volume * v;
                    }
                }
            }
        }
        for row in &mut sums {
            for (v, w) in row.iter_mut().zip(&weight) {
                *v = if *w > 0.0 { *v / w } else { 0.0 };
            }
        }
        // The last field is the size of the displacement, which is already at the nodes.
        if let Some(last) = sums.last_mut() {
            for (slot, u) in last.iter_mut().zip(&solution.displacement) {
                *slot = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
            }
        }
        let ranges = sums
            .iter()
            .map(|row| {
                let skin_values = row
                    .iter()
                    .zip(&on_skin)
                    .filter(|(_, on)| **on)
                    .map(|(v, _)| *v);
                let (lo, hi) = skin_values
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
                        (lo.min(v), hi.max(v))
                    });
                if lo.is_finite() && hi.is_finite() {
                    (lo, hi)
                } else {
                    (0.0, 1.0)
                }
            })
            .collect();
        Self {
            solution,
            setup,
            skin,
            edges,
            corners,
            on_skin,
            max_tension: if max_tension.is_finite() {
                max_tension
            } else {
                0.0
            },
            max_compression: if max_compression.is_finite() {
                max_compression
            } else {
                0.0
            },
            nodal: sums,
            ranges,
            mass,
        }
    }

    /// The field at the nodes, at the whole load.
    pub fn field(&self, field: Field) -> &[f64] {
        self.nodal.get(field.index()).map_or(&[], Vec::as_slice)
    }

    /// The range the field's colours span over the surface, at the whole load.
    pub fn range(&self, field: Field) -> (f64, f64) {
        self.ranges
            .get(field.index())
            .copied()
            .unwrap_or((0.0, 1.0))
    }

    /// How many times the yield stress the block carries before the worst place yields; `None`
    /// when nothing is stressed.
    pub fn safety(&self) -> Option<f64> {
        // A deck says how stiff its material is, not where it yields.
        if self.setup.imported.is_some() {
            return None;
        }
        let peak = self.solution.max_von_mises;
        (peak > 0.0 && peak.is_finite()).then(|| self.setup.yield_strength() / peak)
    }

    /// The mass of the block in kilograms.
    pub fn mass(&self) -> f64 {
        if let Some(mass) = self.mass {
            return mass;
        }
        self.setup.properties().density * self.solution.volume
    }

    /// A deformation that reads on the screen: the largest displacement drawn as about a twentieth
    /// of the block's longest side, to one significant digit (1, 2 or 5 times a power of ten).
    pub fn auto_magnification(&self) -> f64 {
        let reach = self.setup.size.iter().copied().fold(0.0_f64, f64::max) * 0.05;
        let d = self.solution.max_displacement;
        if !(d.is_finite() && d > 0.0) {
            return 1.0;
        }
        nice(reach / d)
    }

    /// The node at `index`, moved by its displacement times `scale`.
    pub fn moved(&self, index: usize, scale: f64) -> [f64; 3] {
        let p = self.solution.nodes.get(index).copied().unwrap_or([0.0; 3]);
        let u = self
            .solution
            .displacement
            .get(index)
            .copied()
            .unwrap_or([0.0; 3]);
        [
            p[0] + u[0] * scale,
            p[1] + u[1] * scale,
            p[2] + u[2] * scale,
        ]
    }
}

/// The nearest of 1, 2 and 5 times a power of ten (at least 1).
fn nice(x: f64) -> f64 {
    if !(x.is_finite() && x > 1.0) {
        return 1.0;
    }
    let power = 10.0_f64.powf(x.log10().floor());
    let m = x / power;
    let step = if m < 1.5 {
        1.0
    } else if m < 3.5 {
        2.0
    } else if m < 7.5 {
        5.0
    } else {
        10.0
    };
    step * power
}

/// What the solver has said about the current setup.
#[derive(Clone)]
pub enum Outcome {
    Idle,
    Solving,
    Solved(Arc<Solved>),
    Failed(String),
}

fn solve(setup: &Setup) -> Result<Solved, String> {
    if let Some(imported) = &setup.imported {
        return mesh::solve(imported, setup);
    }
    let order = if setup.quadratic {
        Order::Quadratic
    } else {
        Order::Linear
    };
    let solution = match setup.prism_model() {
        Some(model) => solve_prism_with(&model, order),
        None if setup.piece.is_some() => {
            return Err("The outline of the piece is not closed".to_owned());
        }
        None => solve_solid_with(&setup.model(), order),
    }
    .map_err(|e| e.to_string())?;
    Ok(Solved::new(solution, setup.clone()))
}

/// The Solids page's state.
pub struct Solids {
    /// The step its window is open on.
    pub stage: Stage,
    pub setup: Setup,
    /// The patch picked: an index into [`FACES`], or into the piece's conditions.
    pub selected: Option<usize>,
    pub field: Field,
    pub show_mesh: bool,
    pub deformed: bool,
    /// The factor the displacements are drawn with; `None` picks one that reads.
    pub magnification: Option<f64>,
    pub camera: crate::space3d::Camera,
    pub outcome: Outcome,
    /// The load ramp: frame `RAMP - 1` is the whole load.
    pub player: Player,
    pub example: Option<&'static str>,
    /// The outline being drawn, when the solid is a drawn piece.
    pub draft: Option<Draft>,
    /// The path typed in the box that opens a deck, and what came of the last attempt.
    pub deck_path: String,
    pub deck_notice: Option<String>,
    job: Job<Setup, Solved>,
    last: Option<Arc<Solved>>,
    /// The module shows its list of studies, not a study.
    pub start: bool,
    /// The study file this is kept in, once saved or opened.
    pub file: Option<std::path::PathBuf>,
    /// The person pressed Save.
    pub save_asked: bool,
    /// The module the drawing was asked to be studied in too.
    pub send: Option<&'static str>,
}

impl Default for Solids {
    fn default() -> Self {
        Self::new("")
    }
}

impl Solids {
    /// A page started from an example (the first when the id is unknown).
    pub fn new(example: &str) -> Self {
        let chosen = EXAMPLES
            .iter()
            .find(|e| e.id == example)
            .or_else(|| EXAMPLES.first());
        let mut page = Self {
            stage: Stage::default(),
            setup: chosen.map_or_else(Setup::default, |e| (e.setup)()),
            selected: None,
            field: Field::VonMises,
            show_mesh: false,
            deformed: true,
            magnification: None,
            camera: crate::space3d::Camera::iso(),
            outcome: Outcome::Idle,
            player: Player::preferred(),
            example: chosen.map(|e| e.id),
            start: false,
            file: None,
            save_asked: false,
            send: None,
            draft: None,
            deck_path: String::new(),
            deck_notice: None,
            job: Job::default(),
            last: None,
        };
        page.setup.normalise();
        page.whole_load();
        page
    }

    /// Puts the ramp at the whole load, stopped.
    pub fn whole_load(&mut self) {
        self.player.rewind();
        self.player.frame = RAMP - 1;
    }

    pub fn load_example(&mut self, id: &str) {
        self.file = None;
        self.start = false;
        let fresh = Solids::new(id);
        if self.setup.imported.is_some() {
            // What is on show answers the mesh that is going away.
            self.last = None;
            self.outcome = Outcome::Idle;
        }
        self.setup = fresh.setup;
        self.example = fresh.example;
        self.selected = None;
        self.draft = None;
        self.camera = fresh.camera;
        self.whole_load();
    }

    /// Starts a study of `sketch`, a drawing made elsewhere, open so its conditions can be set.
    pub fn study_sketch(&mut self, sketch: &vortia_sketch::Sketch) {
        self.draw_own(Start::Rectangle);
        if let Some(piece) = &mut self.setup.piece {
            piece.sketch = sketch.clone();
            piece.conditions.clear();
        }
        self.setup.normalise();
        self.draft = Some(Draft::of(sketch));
    }

    /// Replaces the block with an outline of the person's own, pushed out 100 mm to start with and
    /// held on its bottom end.
    pub fn draw_own(&mut self, start: Start) {
        self.file = None;
        self.start = false;
        let draft = Draft::new(start);
        let ready = drawn_plate::loops(draft.editor.sketch()).is_ok();
        self.setup.imported = None;
        self.setup.piece = Some(Piece {
            sketch: draft.editor.sketch().clone(),
            depth: 0.1,
            conditions: Vec::new(),
        });
        self.setup.normalise();
        if ready {
            let bottom = self.setup.patch_count().saturating_sub(2);
            self.setup.set_patch_condition(bottom, Condition::Fixed);
        }
        self.draft = Some(draft);
        self.example = None;
        self.selected = None;
        self.last = None;
        self.outcome = Outcome::Idle;
        self.camera = crate::space3d::Camera::iso();
        self.whole_load();
    }

    /// Replaces the block with the mesh of an Abaqus or CalculiX deck.
    pub fn open_deck(&mut self, path: &std::path::Path) -> Result<(), String> {
        let imported = Imported::read(path)?;
        self.use_imported(imported);
        Ok(())
    }

    /// Reads the deck again in other units, and solves it again.
    pub fn set_deck_units(&mut self, units: mesh::Units) {
        let Some(current) = &self.setup.imported else {
            return;
        };
        if current.units == units {
            return;
        }
        let next = current.with_units(units);
        self.setup.size = next.extent();
        self.setup.imported = Some(next);
    }

    /// Shows `imported` in place of the block, at the whole load.
    pub fn use_imported(&mut self, imported: Imported) {
        self.setup.size = imported.extent();
        self.setup.piece = None;
        self.setup.imported = Some(imported);
        self.draft = None;
        self.example = None;
        self.selected = None;
        self.last = None;
        self.outcome = Outcome::Idle;
        self.camera = crate::space3d::Camera::iso();
        self.whole_load();
    }

    /// Goes back to the block.
    pub fn use_block(&mut self) {
        self.load_example("");
    }

    /// An L-shaped bracket drawn from scratch, held on its left side and pushed down at the end of
    /// its arm, for the screenshots; `editing` shows the sketch instead of the results.
    pub fn demo_piece(&mut self, editing: bool) {
        self.draw_own(Start::LShape);
        let names: Vec<String> = self
            .setup
            .piece
            .as_ref()
            .map(|p| p.conditions.iter().map(|(n, _)| n.clone()).collect())
            .unwrap_or_default();
        for (i, name) in names.iter().enumerate() {
            let condition = match name.as_str() {
                "left" => Condition::Fixed,
                "right" => Condition::Traction([0.0, 0.0, -3e6]),
                _ => Condition::Free,
            };
            self.setup.set_patch_condition(i, condition);
        }
        if let Some(d) = &mut self.draft {
            d.editing = editing;
        }
    }

    /// The share of the load the ramp is at, 0 to 1.
    pub fn load_share(&self) -> f64 {
        self.player.frame.min(RAMP - 1) as f64 / (RAMP - 1) as f64
    }

    pub fn shown(&self) -> Option<&Arc<Solved>> {
        match &self.outcome {
            Outcome::Solved(s) => Some(s),
            _ => self.last.as_ref(),
        }
    }

    pub fn solving(&self) -> bool {
        self.job.busy()
    }

    /// The factor the displacements are drawn with, for the answer on show.
    pub fn scale(&self, solved: &Solved) -> f64 {
        self.magnification
            .filter(|m| m.is_finite() && *m > 0.0)
            .unwrap_or_else(|| solved.auto_magnification())
    }

    /// Starts a solve when the setup changed and none is running, and takes in a finished one.
    /// Call once a frame; it asks for another frame while a solve is running.
    pub fn tick(&mut self, ctx: &eframe::egui::Context) {
        if let (Some(draft), Some(piece)) = (&self.draft, &mut self.setup.piece) {
            let sketch = draft.editor.sketch();
            if piece.sketch != *sketch && drawn_plate::loops(sketch).is_ok() {
                piece.sketch = sketch.clone();
            }
        }
        self.setup.normalise();
        if let Some((_, reply)) = self.job.tick(ctx, &self.setup, solve) {
            self.outcome = match reply {
                Ok(solved) => {
                    let solved = Arc::new(solved);
                    self.last = Some(Arc::clone(&solved));
                    Outcome::Solved(solved)
                }
                Err(message) => Outcome::Failed(message),
            };
        } else if self.job.busy() && !matches!(self.outcome, Outcome::Solved(_)) {
            self.outcome = Outcome::Solving;
        }
    }

    /// Solves the current setup on the calling thread (for tests and the command line).
    pub fn solve_now(&self) -> Result<Solved, String> {
        solve(&self.setup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coarse(id: &str) -> Solids {
        let mut s = Solids::new(id);
        s.setup.fineness = Fineness::Coarse;
        s
    }

    fn norm(v: [f64; 3]) -> f64 {
        dot(v, v).sqrt()
    }

    #[test]
    fn every_example_solves_and_holds_itself_in_equilibrium() {
        for e in EXAMPLES {
            let solved = coarse(e.id)
                .solve_now()
                .unwrap_or_else(|why| panic!("{}: {why}", e.id));
            let sol = &solved.solution;
            let scale = norm(sol.applied).max(norm(sol.reactions)).max(1.0);
            let off = [
                sol.applied[0] + sol.reactions[0],
                sol.applied[1] + sol.reactions[1],
                sol.applied[2] + sol.reactions[2],
            ];
            assert!(norm(off) < 1e-5 * scale, "{}: imbalance {off:?}", e.id);
            assert!(
                sol.max_von_mises > 0.0 && solved.safety().is_some(),
                "{}",
                e.id
            );
        }
    }

    #[test]
    fn a_cantilever_bends_down_by_about_what_beam_theory_says() {
        // A tip shear of 2 MPa over 0.1 × 0.1 m is 20 kN on a 0.6 m beam: PL³/(3EI).
        let s = Solids::new("cantilever");
        let solved = s.solve_now().expect("the cantilever solves");
        let beam = 20_000.0 * 0.6_f64.powi(3) / (3.0 * 210e9 * 0.1_f64.powi(4) / 12.0);
        let tip = solved
            .solution
            .nodes
            .iter()
            .zip(&solved.solution.displacement)
            .filter(|(p, _)| p[0] > 0.6 - 1e-9)
            .map(|(_, u)| -u[2])
            .fold(0.0_f64, f64::max);
        // Linear tetrahedra are stiff in bending, so the answer comes from below: at this mesh
        // it is within a fifth of the beam, and never beyond it.
        assert!(
            tip > 0.78 * beam && tip < 1.02 * beam,
            "{tip} against {beam}"
        );
    }

    #[test]
    fn symmetry_planes_give_a_uniform_state_whatever_the_mesh() {
        // A uniaxial state is in every linear element's space, so the answer is exact: σz = −p
        // in every element and nothing else.
        let solved = coarse("compression").solve_now().expect("it solves");
        for (e, s) in solved.solution.stress.iter().enumerate() {
            assert!((s[2] + 100e6).abs() < 1e3, "element {e}: {s:?}");
            for k in [0, 1, 3, 4, 5] {
                assert!(
                    s.get(k).is_some_and(|v| v.abs() < 1e3),
                    "element {e}: {s:?}"
                );
            }
        }
        let (lo, hi) = solved.range(Field::VonMises);
        assert!(
            (lo - 100e6).abs() < 1e3 && (hi - 100e6).abs() < 1e3,
            "{lo} {hi}"
        );
        let (hi, lo) = principal(&solved.solution.stress[0]);
        assert!(hi.abs() < 1e3 && (lo + 100e6).abs() < 1e3);
    }

    #[test]
    fn the_stress_in_a_hanging_bar_is_the_weight_below_per_area() {
        // Far from the held end and the free one, each section carries what hangs below it:
        // ρg(L − z). Near the wall the held end's own constraint adds to it, so the mean is
        // taken over the middle of the bar.
        let solved = coarse("hanging").solve_now().expect("it solves");
        let sol = &solved.solution;
        let (mut sum, mut n) = (0.0, 0.0);
        for (tet, s) in sol.tets.iter().zip(&sol.stress) {
            let z = tet.iter().map(|&i| sol.nodes[i][2]).sum::<f64>() / 4.0;
            if (1.2..1.8).contains(&z) {
                sum += s[2];
                n += 1.0;
            }
        }
        // The bar hangs from its top, z = 3, and the middle of the slab is at z = 1.5.
        let want = 7850.0 * GRAVITY * 1.5;
        assert!(
            n > 0.0 && (sum / n - want).abs() < 0.05 * want,
            "{} against {want}",
            sum / n
        );
    }

    const GRAVITY: f64 = solid::GRAVITY;

    #[test]
    fn the_skin_is_a_closed_surface_with_the_area_of_the_block() {
        for id in ["cantilever", "hanging", "shear"] {
            let solved = coarse(id).solve_now().expect("it solves");
            let nodes = &solved.solution.nodes;
            let area: f64 = solved
                .skin
                .iter()
                .map(|s| {
                    let p = |k: usize| nodes[s.nodes[k]];
                    norm(cross(sub(p(1), p(0)), sub(p(2), p(0)))) / 2.0
                })
                .sum();
            let [x, y, z] = solved.setup.size;
            let whole = 2.0 * (x * y + y * z + z * x);
            assert!(
                (area - whole).abs() < 1e-9 * whole,
                "{id}: {area} against {whole}"
            );
            // Every side of a triangle is shared with exactly one other.
            let mut count: HashMap<[usize; 2], usize> = HashMap::new();
            for s in &solved.skin {
                for k in 0..3 {
                    let (a, b) = (s.nodes[k], s.nodes[(k + 1) % 3]);
                    *count.entry([a.min(b), a.max(b)]).or_default() += 1;
                }
            }
            assert!(
                count.values().all(|&c| c == 2),
                "{id}: the surface has a hole"
            );
            // The outward normal of every triangle is the one of its face.
            for s in &solved.skin {
                let p = |k: usize| nodes[s.nodes[k]];
                let n = cross(sub(p(1), p(0)), sub(p(2), p(0)));
                assert!(
                    dot(n, FACES[s.patch].normal()) > 0.0 && dot(n, s.normal) > 0.0,
                    "{id}: a triangle faces inwards"
                );
            }
        }
    }

    #[test]
    fn the_corners_and_the_edges_are_where_the_block_has_them() {
        let solved = coarse("shear").solve_now().expect("it solves");
        let [sx, sy, sz] = solved.setup.size;
        for (k, &node) in solved.corners.iter().enumerate() {
            let p = solved.solution.nodes[node];
            let want = [
                if k & 1 == 1 { sx } else { 0.0 },
                if k & 2 == 2 { sy } else { 0.0 },
                if k & 4 == 4 { sz } else { 0.0 },
            ];
            assert!(
                norm(sub(p, want)) < 1e-9,
                "corner {k}: {p:?} against {want:?}"
            );
        }
        // Twelve edges, each cut into as many segments as there are cells along it.
        let [nx, ny, nz] = solved.setup.divisions();
        assert_eq!(solved.edges.len(), 4 * (nx + ny + nz));
        for (a, b, ta, tb) in &solved.edges {
            assert!(solved.on_skin[*a] && solved.on_skin[*b]);
            assert_ne!(solved.skin[*ta].patch, solved.skin[*tb].patch);
        }
    }

    #[test]
    fn principal_stresses_are_the_extremes_of_the_state() {
        // Pure shear τ gives ±τ, and the third stress is zero.
        let (hi, lo) = principal(&[0.0, 0.0, 0.0, 30.0, 0.0, 0.0]);
        assert!((hi - 30.0).abs() < 1e-9 && (lo + 30.0).abs() < 1e-9);
        // A rotated state: σ = [[5, 2, 0], [2, 5, 0], [0, 0, 1]] has 7, 3 and 1.
        let (hi, lo) = principal(&[5.0, 5.0, 1.0, 2.0, 0.0, 0.0]);
        assert!((hi - 7.0).abs() < 1e-9 && (lo - 1.0).abs() < 1e-9);
        // A hydrostatic one has no spread.
        let (hi, lo) = principal(&[-4.0, -4.0, -4.0, 0.0, 0.0, 0.0]);
        assert_eq!((hi, lo), (-4.0, -4.0));
        // Always ordered, whatever the state.
        for s in [
            [1.0, -2.0, 3.0, 0.5, -0.4, 0.9],
            [0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            [1e9, -1e9, 0.0, 1e8, 1e8, -1e8],
        ] {
            let (hi, lo) = principal(&s);
            assert!(hi >= lo, "{s:?}");
        }
    }

    #[test]
    fn a_kind_keeps_the_pressure_it_can_and_a_face_says_which_way_is_in() {
        let top = Face::ZMax.normal();
        let pressed = Condition::Pressure(5e6);
        assert_eq!(
            Kind::Traction.convert(pressed, top),
            Condition::Traction([0.0, 0.0, -5e6])
        );
        assert_eq!(
            Kind::Pressure.convert(Condition::Traction([0.0, 0.0, -2e6]), top),
            Condition::Pressure(2e6)
        );
        assert_eq!(Kind::Fixed.convert(pressed, top), Condition::Fixed);
        assert_eq!(Kind::of(Condition::Roller), Kind::Roller);
        for kind in Kind::ALL {
            assert_eq!(
                Kind::of(kind.convert(Condition::Free, Face::XMin.normal())),
                kind
            );
        }
    }

    #[test]
    fn bad_numbers_are_put_back_in_range_and_the_block_still_solves() {
        let mut s = coarse("cantilever");
        s.setup.size = [f64::NAN, -1.0, 1e9];
        s.setup.faces[1] = Condition::Traction([f64::INFINITY, f64::NAN, 1e30]);
        s.setup.custom = Material {
            young: -1.0,
            poisson: 3.0,
            density: f64::NAN,
        };
        s.setup.material = MATERIALS.len();
        s.setup.normalise();
        assert!(s.setup.size.iter().all(|v| (0.01..=100.0).contains(v)));
        let d = s.setup.divisions();
        assert!(d.iter().all(|&n| (1..=solid::MAX_DIVISIONS).contains(&n)));
        assert!(s.solve_now().is_ok());
    }

    #[test]
    fn a_free_block_says_it_is_not_held() {
        let mut s = coarse("cantilever");
        s.setup.faces = [Condition::Free; 6];
        let why = s.solve_now().err().expect("nothing holds it");
        assert!(why.contains("not held"), "{why}");
    }

    #[test]
    fn the_cells_follow_the_sides_of_the_block() {
        let mut s = Setup {
            size: [0.6, 0.1, 0.1],
            fineness: Fineness::Medium,
            quadratic: false,
            ..Setup::default()
        };
        // Five cells across the thin side, however long the block.
        assert_eq!(s.divisions(), [30, 5, 5]);
        s.size = [1.0, 1.0, 1.0];
        assert_eq!(s.divisions(), [14, 14, 14]);
        s.size = [1.0, 0.001, 1.0];
        let d = s.divisions();
        assert!(d[1] == 1 && d[0] * d[1] * d[2] * 6 <= 30_000);
        s.fineness = Fineness::Fine;
        s.size = [100.0, 100.0, 100.0];
        assert!(s.divisions().iter().product::<usize>() * 6 <= solid::MAX_TETS);
    }

    #[test]
    fn every_field_has_a_value_at_every_node_and_a_sensible_range() {
        let solved = coarse("cantilever").solve_now().expect("it solves");
        for f in Field::ALL {
            let values = solved.field(f);
            assert_eq!(values.len(), solved.solution.nodes.len(), "{f:?}");
            assert!(values.iter().all(|v| v.is_finite()), "{f:?}");
            let (lo, hi) = solved.range(f);
            assert!(lo <= hi, "{f:?}");
        }
        let (lo, hi) = solved.range(Field::Displacement);
        assert!(lo >= 0.0 && (hi - solved.solution.max_displacement).abs() < 1e-12);
        assert!(solved.max_tension > 0.0 && solved.max_compression < 0.0);
        assert!(solved.mass() > 0.0);
    }

    #[test]
    fn the_magnification_is_a_round_number_that_makes_the_motion_readable() {
        let solved = coarse("cantilever").solve_now().expect("it solves");
        let k = solved.auto_magnification();
        let drawn = k * solved.solution.max_displacement;
        let reach = 0.6 * 0.05;
        assert!(
            drawn > 0.4 * reach && drawn < 2.6 * reach,
            "{k} draws {drawn}"
        );
        let mantissa = k / 10.0_f64.powf(k.log10().floor());
        assert!([1.0, 2.0, 5.0].iter().any(|m| (mantissa - m).abs() < 1e-9));
        assert_eq!(nice(0.2), 1.0);
        assert_eq!(nice(f64::NAN), 1.0);
    }

    #[test]
    fn the_ramp_starts_at_the_whole_load_and_a_new_example_puts_it_back() {
        let mut s = Solids::new("");
        assert_eq!(s.load_share(), 1.0);
        s.player.frame = 0;
        assert_eq!(s.load_share(), 0.0);
        s.selected = Some(face_index(Face::XMax));
        s.load_example("column");
        assert_eq!(s.load_share(), 1.0);
        assert_eq!(s.selected, None);
        assert_eq!(s.example, Some("column"));
        // An id nobody knows is the first example.
        assert_eq!(Solids::new("nothing").example, Some("cantilever"));
    }

    #[test]
    fn the_names_the_page_hands_to_the_translator_are_all_in_spanish() {
        use crate::i18n::{Lang, translate};
        let mut names: Vec<&'static str> = Vec::new();
        names.extend(FACES.iter().map(|f| face_title(*f)));
        names.extend(Kind::ALL.iter().map(|k| k.title()));
        names.extend(Field::ALL.iter().map(|f| f.title()));
        names.extend(mesh::KINDS.iter().map(|k| mesh::kind_title(*k)));
        for e in EXAMPLES {
            names.extend([e.title, e.detail]);
        }
        let missing: Vec<_> = names
            .into_iter()
            .filter(|n| translate(Lang::Es, n) == *n)
            .collect();
        assert!(missing.is_empty(), "no Spanish for {missing:?}");
    }

    fn drawn(start: Start) -> Solids {
        let mut s = Solids::new("");
        s.draw_own(start);
        s.setup.fineness = Fineness::Coarse;
        s
    }

    fn set(s: &mut Solids, name: &str, condition: Condition) {
        let at = (0..s.setup.patch_count())
            .find(|&i| s.setup.patch_name(i) == Some(name))
            .expect("the patch exists");
        s.setup.set_patch_condition(at, condition);
    }

    #[test]
    fn a_drawn_piece_has_a_patch_per_line_and_one_per_end() {
        let s = drawn(Start::Rectangle);
        let names: Vec<_> = (0..s.setup.patch_count())
            .map(|i| s.setup.patch_name(i).unwrap().to_owned())
            .collect();
        assert_eq!(names, ["bottom", "right", "top", "left", "@bottom", "@top"]);
        // It starts held on its bottom end, and the size is the box of the outline and the depth.
        assert_eq!(s.setup.patch_condition(4), Condition::Fixed);
        for (got, want) in s.setup.size.iter().zip([0.4, 0.3, 0.1]) {
            assert!((got - want).abs() < 1e-9, "{:?}", s.setup.size);
        }
        // Going back to the block forgets the piece.
        let mut s = s;
        s.use_block();
        assert!(s.setup.piece.is_none() && s.draft.is_none());
        assert_eq!(s.setup.patch_count(), 6);
    }

    #[test]
    fn a_drawn_bar_in_tension_matches_the_uniaxial_closed_form() {
        let mut s = drawn(Start::Rectangle);
        for (name, c) in [
            ("left", Condition::Roller),
            ("bottom", Condition::Roller),
            ("@bottom", Condition::Roller),
            ("@top", Condition::Free),
            ("right", Condition::Traction([100e6, 0.0, 0.0])),
        ] {
            set(&mut s, name, c);
        }
        let solved = s.solve_now().expect("solves");
        let sol = &solved.solution;
        let area = 0.3 * 0.1;
        let delta = 100e6 * 0.4 / s.setup.properties().young;
        let tip = sol.displacement.iter().map(|d| d[0]).fold(0.0, f64::max);
        assert!(
            (tip - delta).abs() / delta < 1e-6,
            "tip {tip} against {delta}"
        );
        assert!(
            (sol.max_von_mises - 100e6).abs() / 100e6 < 1e-3,
            "{}",
            sol.max_von_mises
        );
        assert!((sol.reactions[0] + 100e6 * area).abs() / (100e6 * area) < 1e-6);
        // Every triangle of the skin knows its patch and every patch has some.
        for k in 0..s.setup.patch_count() {
            assert!(
                solved.skin.iter().any(|t| t.patch == k),
                "patch {k} has no skin"
            );
        }
        for t in &solved.skin {
            assert!((dot(t.normal, t.normal) - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_drawn_piece_with_a_hole_balances_and_loses_its_volume() {
        let mut s = drawn(Start::RectangleWithHole);
        let names: Vec<String> = (0..s.setup.patch_count())
            .map(|i| s.setup.patch_name(i).unwrap().to_owned())
            .collect();
        let hole = names
            .iter()
            .find(|n| !["bottom", "right", "top", "left", "@bottom", "@top"].contains(&n.as_str()))
            .cloned()
            .expect("a named hole");
        set(&mut s, "left", Condition::Fixed);
        set(&mut s, "@bottom", Condition::Free);
        set(&mut s, &hole, Condition::Pressure(2e6));
        let solved = s.solve_now().expect("solves");
        let sol = &solved.solution;
        let exact = (0.4 * 0.3 - std::f64::consts::PI * 0.06 * 0.06) * 0.1;
        assert!(
            (sol.volume - exact).abs() / exact < 1e-2,
            "volume {}",
            sol.volume
        );
        let scale = sol.applied.iter().map(|v| v.abs()).fold(1.0, f64::max);
        for c in 0..3 {
            assert!((sol.reactions[c] + sol.applied[c]).abs() / scale < 1e-6);
        }
    }

    #[test]
    fn a_drawn_piece_is_cut_into_a_bounded_number_of_tetrahedra() {
        for fineness in [Fineness::Coarse, Fineness::Medium, Fineness::Fine] {
            let mut s = drawn(Start::LShape);
            s.setup.fineness = fineness;
            let model = s.setup.prism_model().expect("a closed outline");
            assert!(model.layers >= 1 && model.layers <= prism::MAX_LAYERS);
            let tris = 2.3 * 0.4 * 0.3 * 0.7 / (model.size * model.size);
            assert!(
                tris * 3.0 * model.layers as f64 <= 1.3 * piece_budget(fineness, s.setup.quadratic)
            );
        }
    }

    #[test]
    fn an_open_outline_leaves_the_last_closed_one_in_place() {
        let mut s = drawn(Start::Rectangle);
        let kept = s.setup.piece.as_ref().unwrap().sketch.clone();
        // A blank sketch is not an outline: the setup keeps what it had.
        if let Some(d) = &mut s.draft {
            d.editor = crate::region_editor::RegionEditor::solid(Sketch::default());
        }
        let ctx = eframe::egui::Context::default();
        s.tick(&ctx);
        assert_eq!(s.setup.piece.as_ref().unwrap().sketch, kept);
    }
}
