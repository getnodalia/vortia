// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of the Stress page: a plate, perhaps with a hole, held and loaded on each of its
//! lines, solved on a worker thread whenever anything changes. The drawing and the panels are in
//! `app/stress.rs`; everything here can be tested without a window.

use crate::drawn_plate::{self, Draft, Lie, Start};
use crate::heat::{Fineness, Hole};
use crate::player::Player;
use crate::stage::Stage;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use vortia_fem::shapes;
use vortia_fem::{
    ElasticCondition as StressCondition, ElasticKind as ElasticityKind,
    ElasticMaterial as Material, ElasticModel, ElasticSolution, solve_elastic,
};
use vortia_mesh::tri2d::Region;
use vortia_sketch::{Loops, Sketch};

/// The four sides of the plate, counter-clockwise from the bottom, and the hole.
pub const EDGES: [&str; 4] = ["bottom", "right", "top", "left"];
pub const HOLE: &str = "hole";
const CHORDS: usize = 72;
/// The least a hole leaves of the plate around it, as a fraction of the smaller side.
const WALL: f64 = 0.04;
/// The frames the load ramp is played in: the last one is the whole load.
pub const RAMP: usize = 48;
/// Gravity, in m/s².
const G: f64 = 9.81;

pub fn line_name(index: usize) -> &'static str {
    EDGES.get(index).copied().unwrap_or(HOLE)
}

/// The kinds of condition a line can have, without their numbers.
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

    /// Whether a line can have this kind: a roller slides along a straight side, not a hole.
    pub fn fits(self, index: usize) -> bool {
        self != Kind::Roller || index < EDGES.len()
    }

    /// Whether a line that lies like this can have this kind: a roller slides along a straight
    /// side that runs along an axis.
    pub fn fits_lie(self, lie: Lie) -> bool {
        self != Kind::Roller || lie != Lie::Free
    }

    /// A condition of this kind for a line that lies like `lie`; a roller on a free line is
    /// refused (`Free` stands in), because it has no side to slide along.
    pub fn convert_lie(self, from: StressCondition, lie: Lie) -> StressCondition {
        match (self, lie) {
            (Kind::Roller, Lie::Horizontal) => self.convert(from, 0),
            (Kind::Roller, Lie::Vertical) => self.convert(from, 1),
            (Kind::Roller, Lie::Free) => StressCondition::Free,
            _ => self.convert(from, 0),
        }
    }

    pub fn of(condition: StressCondition) -> Kind {
        match condition {
            StressCondition::Free => Kind::Free,
            StressCondition::Support {
                ux: Some(_),
                uy: Some(_),
            } => Kind::Fixed,
            StressCondition::Support { .. } => Kind::Roller,
            StressCondition::Traction { .. } => Kind::Traction,
            StressCondition::Pressure(_) => Kind::Pressure,
        }
    }

    /// A condition of this kind for the line, keeping what the old one said where it can.
    pub fn convert(self, from: StressCondition, index: usize) -> StressCondition {
        let (pressure, tx, ty) = match from {
            StressCondition::Pressure(p) => (p, -p, 0.0),
            StressCondition::Traction { tx, ty } => (-tx, tx, ty),
            _ => (50e6, 50e6, 0.0),
        };
        match self {
            Kind::Free => StressCondition::Free,
            Kind::Fixed => StressCondition::FIXED,
            // A roller holds the displacement across its side and lets the plate slide along it.
            Kind::Roller if index.is_multiple_of(2) => StressCondition::Support {
                ux: None,
                uy: Some(0.0),
            },
            Kind::Roller => StressCondition::Support {
                ux: Some(0.0),
                uy: None,
            },
            Kind::Pressure => StressCondition::Pressure(pressure),
            Kind::Traction => StressCondition::Traction { tx, ty },
        }
    }
}

/// What the colours show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    VonMises,
    Sxx,
    Syy,
    Txy,
    Principal1,
    Principal2,
    Displacement,
}

impl Field {
    pub const ALL: [Field; 7] = [
        Field::VonMises,
        Field::Sxx,
        Field::Syy,
        Field::Txy,
        Field::Principal1,
        Field::Principal2,
        Field::Displacement,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Field::VonMises => "Von Mises stress",
            Field::Sxx => "Stress σx",
            Field::Syy => "Stress σy",
            Field::Txy => "Shear stress τxy",
            Field::Principal1 => "Principal stress σ1",
            Field::Principal2 => "Principal stress σ2",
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

/// The materials the page offers: the elastic constants and the stress at which they yield.
pub const MATERIALS: [(&str, Material, f64); 5] = [
    ("Steel", Material::STEEL, 250e6),
    ("Aluminium", Material::ALUMINIUM, 240e6),
    ("Titanium", Material::TITANIUM, 880e6),
    ("Concrete", Material::CONCRETE, 30e6),
    ("Wood", Material::WOOD, 40e6),
];

/// Everything the person chooses: the same values give the same answer, so a change is
/// whatever differs from what was last asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub width: f64,
    pub height: f64,
    /// The depth of the plate, in metres.
    pub thickness: f64,
    pub hole: Hole,
    pub hole_at: [f64; 2],
    /// The radius of a round hole, or the half side of a square one.
    pub hole_size: f64,
    /// An index into [`MATERIALS`], or `MATERIALS.len()` for the custom one.
    pub material: usize,
    pub custom: Material,
    /// The stress at which the custom material yields, in Pa.
    pub custom_yield: f64,
    pub kind: ElasticityKind,
    pub gravity: bool,
    /// The condition on each line: the four sides, then the hole.
    pub conditions: [StressCondition; 5],
    /// A drawn outline (millimetres) that replaces the rectangle and its hole, or `None` for
    /// the parametric plate.
    pub drawn: Option<Sketch>,
    /// The condition on each line of the drawn outline, by the name its edges carry.
    pub line_conditions: Vec<(String, StressCondition)>,
    pub fineness: Fineness,
}

impl Default for Setup {
    fn default() -> Self {
        tension_plate()
    }
}

/// A condition with its numbers put back inside what is physical.
fn clean(c: StressCondition) -> StressCondition {
    let fix = |v: f64| {
        if v.is_finite() {
            v.clamp(-1e10, 1e10)
        } else {
            0.0
        }
    };
    match c {
        StressCondition::Pressure(p) => StressCondition::Pressure(fix(p)),
        StressCondition::Traction { tx, ty } => StressCondition::Traction {
            tx: fix(tx),
            ty: fix(ty),
        },
        other => other,
    }
}

impl Setup {
    /// Whether there is something to solve: a drawn outline has to be closed first.
    pub fn solvable(&self) -> bool {
        self.drawn.is_none() || self.drawn_loops().is_some()
    }

    /// How many boundary lines the plate has, drawn or parametric.
    pub fn line_count(&self) -> usize {
        if self.drawn.is_some() {
            self.line_conditions.len()
        } else {
            self.lines()
        }
    }

    /// The name of line `index`: the one its edges carry in a drawing.
    pub fn line_at(&self, index: usize) -> Option<String> {
        if self.drawn.is_some() {
            self.line_conditions.get(index).map(|(n, _)| n.clone())
        } else {
            (index < self.lines()).then(|| line_name(index).to_owned())
        }
    }

    /// The condition on line `index`.
    pub fn condition(&self, index: usize) -> Option<StressCondition> {
        if self.drawn.is_some() {
            self.line_conditions.get(index).map(|(_, c)| *c)
        } else if index < self.lines() {
            self.conditions.get(index).copied()
        } else {
            None
        }
    }

    /// The condition on line `index`, to change.
    pub fn condition_mut(&mut self, index: usize) -> Option<&mut StressCondition> {
        if self.drawn.is_some() {
            self.line_conditions.get_mut(index).map(|(_, c)| c)
        } else if index < self.lines() {
            self.conditions.get_mut(index)
        } else {
            None
        }
    }

    /// The drawn outline as loops, when there is one and it is closed.
    pub fn drawn_loops(&self) -> Option<Loops> {
        self.drawn.as_ref().and_then(|s| drawn_plate::loops(s).ok())
    }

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

    pub fn has_hole(&self) -> bool {
        self.hole != Hole::None
    }

    pub fn has_line(&self, index: usize) -> bool {
        index < EDGES.len() || self.has_hole()
    }

    pub fn lines(&self) -> usize {
        EDGES.len() + usize::from(self.has_hole())
    }

    pub fn most_hole(&self) -> f64 {
        (self.width.min(self.height) / 2.0 - self.width.min(self.height) * WALL).max(0.001)
    }

    /// Puts every number back inside what the plate can be.
    pub fn normalise(&mut self) {
        let fix = |v: &mut f64, lo: f64, hi: f64| {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { lo };
        };
        fix(&mut self.width, 0.01, 1000.0);
        fix(&mut self.height, 0.01, 1000.0);
        fix(&mut self.thickness, 0.0001, 1000.0);
        let most = self.most_hole();
        fix(&mut self.hole_size, 0.002, most);
        let r = self.hole_size;
        let wall = self.width.min(self.height) * WALL;
        let (w, h) = (self.width, self.height);
        fix(
            &mut self.hole_at[0],
            (r + wall).min(w / 2.0),
            (w - r - wall).max(w / 2.0),
        );
        fix(
            &mut self.hole_at[1],
            (r + wall).min(h / 2.0),
            (h - r - wall).max(h / 2.0),
        );
        for c in &mut self.conditions {
            *c = clean(*c);
        }
        if let Some(loops) = self.drawn_loops() {
            drawn_plate::reconcile(
                &mut self.line_conditions,
                &drawn_plate::names(&loops),
                StressCondition::Free,
            );
            if let Some([x0, y0, x1, y1]) = drawn_plate::bounds(&loops) {
                self.width = (x1 - x0).max(0.01);
                self.height = (y1 - y0).max(0.01);
            }
            // A roller slides along a side that runs along an axis: when the drawing changes
            // under it, it follows the new direction of the line, or lets go of a curved one.
            for (name, c) in &mut self.line_conditions {
                *c = clean(*c);
                if Kind::of(*c) == Kind::Roller {
                    *c = Kind::Roller.convert_lie(*c, drawn_plate::lie(&loops, name));
                }
            }
        }
        let m = &mut self.custom;
        fix(&mut m.young, 1e6, 1e13);
        fix(&mut m.poisson, 0.0, 0.45);
        fix(&mut m.density, 1.0, 1e5);
        fix(&mut self.custom_yield, 1e5, 1e11);
    }

    pub fn region(&self) -> Region {
        if let Some(loops) = self.drawn_loops() {
            return drawn_plate::region(&loops);
        }
        let mut loops = vec![shapes::rectangle(0.0, 0.0, self.width, self.height, EDGES)];
        let [cx, cy] = self.hole_at;
        let r = self.hole_size;
        match self.hole {
            Hole::None => {}
            Hole::Round => loops.push(shapes::circle(cx, cy, r, HOLE, CHORDS, true)),
            // A hole runs clockwise.
            Hole::Square => loops.push(shapes::polygon(
                &[
                    [cx - r, cy - r],
                    [cx - r, cy + r],
                    [cx + r, cy + r],
                    [cx + r, cy - r],
                ],
                HOLE,
            )),
        }
        Region { loops }
    }

    /// The problem the engine solves.
    pub fn model(&self) -> ElasticModel {
        let (conditions, size) = match self.drawn_loops() {
            Some(loops) => (
                self.line_conditions.clone(),
                drawn_plate::bounds(&loops)
                    .map_or(0.01, |b| drawn_plate::mesh_size(b, self.fineness.cells())),
            ),
            None => (
                (0..self.lines())
                    .filter_map(|i| {
                        let c = *self.conditions.get(i)?;
                        Some((line_name(i).to_owned(), c))
                    })
                    .collect(),
                self.width.max(self.height) / self.fineness.cells(),
            ),
        };
        ElasticModel {
            region: self.region(),
            size,
            thickness: self.thickness,
            kind: self.kind,
            material: self.properties(),
            gravity: [0.0, if self.gravity { -G } else { 0.0 }],
            conditions,
        }
    }
}

/// A plate to start from.
pub struct Example {
    pub id: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub setup: fn() -> Setup,
}

const ROLLER_X: StressCondition = StressCondition::Support {
    ux: Some(0.0),
    uy: None,
};
const ROLLER_Y: StressCondition = StressCondition::Support {
    ux: None,
    uy: Some(0.0),
};

fn tension_plate() -> Setup {
    Setup {
        width: 0.4,
        height: 0.2,
        thickness: 0.01,
        hole: Hole::Round,
        hole_at: [0.2, 0.1],
        hole_size: 0.03,
        material: 0,
        custom: Material::STEEL,
        custom_yield: 250e6,
        kind: ElasticityKind::PlaneStress,
        gravity: false,
        conditions: [
            ROLLER_Y,
            StressCondition::Traction { tx: 100e6, ty: 0.0 },
            StressCondition::Free,
            ROLLER_X,
            StressCondition::Free,
        ],
        drawn: None,
        line_conditions: Vec::new(),
        fineness: Fineness::Medium,
    }
}

fn cantilever() -> Setup {
    Setup {
        width: 1.0,
        height: 0.12,
        thickness: 0.05,
        hole: Hole::None,
        hole_at: [0.5, 0.06],
        conditions: [
            StressCondition::Free,
            StressCondition::Free,
            StressCondition::Traction { tx: 0.0, ty: -2e6 },
            StressCondition::FIXED,
            StressCondition::Free,
        ],
        ..tension_plate()
    }
}

fn hanging_column() -> Setup {
    Setup {
        width: 0.2,
        height: 1.0,
        thickness: 0.2,
        hole: Hole::None,
        hole_at: [0.1, 0.5],
        material: 3,
        gravity: true,
        conditions: [
            StressCondition::Free,
            StressCondition::Free,
            StressCondition::FIXED,
            StressCondition::Free,
            StressCondition::Free,
        ],
        ..tension_plate()
    }
}

fn pressurised_hole() -> Setup {
    Setup {
        width: 0.4,
        height: 0.4,
        thickness: 0.1,
        hole: Hole::Round,
        hole_at: [0.2, 0.2],
        hole_size: 0.07,
        kind: ElasticityKind::PlaneStrain,
        conditions: [
            ROLLER_Y,
            StressCondition::Free,
            StressCondition::Free,
            ROLLER_X,
            StressCondition::Pressure(60e6),
        ],
        ..tension_plate()
    }
}

fn square_hole_in_shear() -> Setup {
    Setup {
        width: 0.3,
        height: 0.3,
        thickness: 0.01,
        hole: Hole::Square,
        hole_at: [0.15, 0.15],
        hole_size: 0.04,
        material: 1,
        conditions: [
            StressCondition::Free,
            StressCondition::Traction { tx: 0.0, ty: 20e6 },
            StressCondition::Free,
            StressCondition::FIXED,
            StressCondition::Free,
        ],
        ..tension_plate()
    }
}

pub const EXAMPLES: [Example; 5] = [
    Example {
        id: "plate",
        title: "Plate with a hole in tension",
        detail: "A steel plate pulled from one end: the stress piles up at the hole.",
        setup: tension_plate,
    },
    Example {
        id: "beam",
        title: "Cantilever under a load",
        detail: "A deep beam held at one end and loaded along its top.",
        setup: cantilever,
    },
    Example {
        id: "column",
        title: "Column hanging by its own weight",
        detail: "A concrete column held at the top, loaded by gravity alone.",
        setup: hanging_column,
    },
    Example {
        id: "pressure",
        title: "Pressurised hole in a plate",
        detail: "A long body with a bore under pressure, in plane strain.",
        setup: pressurised_hole,
    },
    Example {
        id: "shear",
        title: "Square hole in a plate in shear",
        detail: "Aluminium held on one side and sheared on the other: the corners take the load.",
        setup: square_hole_in_shear,
    },
];

/// What the solver has said about the current setup.
#[derive(Clone)]
pub enum Outcome {
    Idle,
    Solving,
    Solved(Arc<Solved>),
    Failed(String),
}

/// A solution with each field smoothed to the points and the range its colours span.
pub struct Solved {
    pub solution: ElasticSolution,
    /// The setup it answers.
    pub setup: Setup,
    /// Each field of [`Field::ALL`] at the points, at the whole load.
    nodal: Vec<Vec<f64>>,
    /// The range of each field at the whole load.
    ranges: Vec<(f64, f64)>,
}

impl Solved {
    fn new(solution: ElasticSolution, setup: Setup) -> Self {
        let n = solution.points.len();
        let mut sums = vec![vec![0.0_f64; n]; Field::ALL.len()];
        let mut weight = vec![0.0_f64; n];
        for (i, tri) in solution.triangles.iter().enumerate() {
            let p = |k: usize| tri.get(k).and_then(|&v| solution.points.get(v)).copied();
            let (Some(a), Some(b), Some(c)) = (p(0), p(1), p(2)) else {
                continue;
            };
            let area = 0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs();
            let [sx, sy, txy] = solution.stress.get(i).copied().unwrap_or([0.0; 3]);
            let [s1, s2] = solution.principal.get(i).copied().unwrap_or([0.0; 2]);
            let vm = solution.von_mises.get(i).copied().unwrap_or(0.0);
            let values = [vm, sx, sy, txy, s1, s2];
            for &node in tri {
                if let Some(w) = weight.get_mut(node) {
                    *w += area;
                }
                for (row, v) in sums.iter_mut().zip(values) {
                    if let Some(slot) = row.get_mut(node) {
                        *slot += area * v;
                    }
                }
            }
        }
        for row in &mut sums {
            for (v, w) in row.iter_mut().zip(&weight) {
                *v = if *w > 0.0 { *v / w } else { 0.0 };
            }
        }
        // The last field is the size of the displacement, which is already at the points.
        if let Some(last) = sums.last_mut() {
            for (slot, u) in last.iter_mut().zip(&solution.displacement) {
                *slot = u[0].hypot(u[1]);
            }
        }
        let ranges = sums
            .iter()
            .map(|row| {
                let lo = row.iter().copied().fold(f64::INFINITY, f64::min);
                let hi = row.iter().copied().fold(f64::NEG_INFINITY, f64::max);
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
            nodal: sums,
            ranges,
        }
    }

    /// The field at the points, at the whole load.
    pub fn field(&self, field: Field) -> &[f64] {
        self.nodal.get(field.index()).map_or(&[], Vec::as_slice)
    }

    /// The range the field's colours span, at the whole load.
    pub fn range(&self, field: Field) -> (f64, f64) {
        self.ranges
            .get(field.index())
            .copied()
            .unwrap_or((0.0, 1.0))
    }

    /// How many times the yield stress the plate carries before the worst place yields; `None`
    /// when nothing is stressed.
    pub fn safety(&self) -> Option<f64> {
        let peak = self.solution.max_von_mises;
        (peak > 0.0 && peak.is_finite()).then(|| self.setup.yield_strength() / peak)
    }

    /// A deformation that reads on the screen: the largest displacement drawn as about a thirtieth
    /// of the plate, to one significant digit (1, 2 or 5 times a power of ten).
    pub fn auto_magnification(&self) -> f64 {
        let reach = self.setup.width.max(self.setup.height) * 0.03;
        let d = self.solution.max_displacement;
        if !(d.is_finite() && d > 0.0) {
            return 1.0;
        }
        nice(reach / d)
    }

    /// The point at `index`, moved by its displacement times `scale`.
    pub fn moved(&self, index: usize, scale: f64) -> [f64; 2] {
        let p = self.solution.points.get(index).copied().unwrap_or([0.0; 2]);
        let u = self
            .solution
            .displacement
            .get(index)
            .copied()
            .unwrap_or([0.0; 2]);
        [p[0] + u[0] * scale, p[1] + u[1] * scale]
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

type Reply = Result<ElasticSolution, String>;

/// The Stress page's state.
pub struct Stress {
    /// The step its window is open on.
    pub stage: Stage,
    pub setup: Setup,
    pub selected: Option<usize>,
    pub field: Field,
    pub show_mesh: bool,
    pub deformed: bool,
    /// The factor the displacements are drawn with; `None` picks one that reads.
    pub magnification: Option<f64>,
    pub outcome: Outcome,
    /// The load ramp: frame `RAMP - 1` is the whole load.
    pub player: Player,
    pub dragging: bool,
    /// The outline being drawn, when the plate is a drawn one.
    pub draft: Option<Draft>,
    pub example: Option<&'static str>,
    asked: Option<Setup>,
    worker: Option<(Setup, Receiver<Reply>)>,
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

impl Default for Stress {
    fn default() -> Self {
        Self::new("")
    }
}

impl Stress {
    /// A page started from an example (the first when the id is unknown).
    pub fn new(example: &str) -> Self {
        let chosen = EXAMPLES
            .iter()
            .find(|e| e.id == example)
            .or_else(|| EXAMPLES.first());
        let mut stress = Self {
            stage: Stage::default(),
            setup: chosen.map_or_else(Setup::default, |e| (e.setup)()),
            selected: None,
            field: Field::VonMises,
            show_mesh: false,
            deformed: true,
            magnification: None,
            outcome: Outcome::Idle,
            player: Player::preferred(),
            dragging: false,
            draft: None,
            example: chosen.map(|e| e.id),
            start: false,
            file: None,
            save_asked: false,
            send: None,
            asked: None,
            worker: None,
            last: None,
        };
        stress.setup.normalise();
        stress.whole_load();
        stress
    }

    /// Puts the ramp at the whole load, stopped.
    pub fn whole_load(&mut self) {
        self.player.rewind();
        self.player.frame = RAMP - 1;
    }

    pub fn load_example(&mut self, id: &str) {
        self.file = None;
        self.start = false;
        let fresh = Stress::new(id);
        self.setup = fresh.setup;
        self.example = fresh.example;
        self.selected = None;
        self.draft = None;
        self.whole_load();
    }

    /// Starts a study of `sketch`, a drawing made elsewhere, open so its conditions can be set.
    pub fn study_sketch(&mut self, sketch: &vortia_sketch::Sketch) {
        self.draw_own(Start::Rectangle);
        self.setup.drawn = Some(sketch.clone());
        self.setup.line_conditions.clear();
        self.setup.normalise();
        self.draft = Some(Draft::of(sketch));
    }

    /// Starts an outline of the person's own from `start`, in the place of the plate.
    pub fn draw_own(&mut self, start: Start) {
        self.file = None;
        self.start = false;
        let draft = Draft::new(start);
        self.setup.drawn = Some(draft.editor.sketch().clone());
        self.setup.line_conditions.clear();
        self.draft = Some(draft);
        self.example = None;
        self.selected = None;
        self.last = None;
        self.asked = None;
        self.outcome = Outcome::Idle;
        self.whole_load();
    }

    /// An L-shaped bracket drawn from scratch, held at the left and loaded on its lower right
    /// side, for the screenshots; `editing` shows the sketch instead of the results.
    pub fn demo_drawn(&mut self, editing: bool) {
        self.draw_own(Start::LShape);
        self.setup.material = 1;
        self.setup.normalise();
        for (name, c) in &mut self.setup.line_conditions {
            *c = match name.as_str() {
                "left" => StressCondition::FIXED,
                "right" => StressCondition::Traction { tx: 0.0, ty: -20e6 },
                _ => StressCondition::Free,
            };
        }
        if let Some(d) = &mut self.draft {
            d.editing = editing;
        }
    }

    /// Goes back to the parametric plate.
    pub fn use_parametric(&mut self) {
        self.setup.drawn = None;
        self.setup.line_conditions.clear();
        self.draft = None;
        self.selected = None;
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
        self.worker.is_some()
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
        if let Some(draft) = &self.draft {
            draft.sync(&mut self.setup.drawn);
        }
        self.setup.normalise();
        if let Some((setup, rx)) = &self.worker {
            match rx.try_recv() {
                Ok(reply) => {
                    let setup = setup.clone();
                    self.worker = None;
                    self.outcome = match reply {
                        Ok(solution) => {
                            let solved = Arc::new(Solved::new(solution, setup));
                            self.last = Some(Arc::clone(&solved));
                            Outcome::Solved(solved)
                        }
                        Err(message) => Outcome::Failed(message),
                    };
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(30))
                }
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.outcome = Outcome::Failed("The solver stopped unexpectedly".to_owned());
                }
            }
        }
        if self.worker.is_none()
            && self.asked.as_ref() != Some(&self.setup)
            && self.setup.solvable()
        {
            self.spawn(ctx);
        } else if self.worker.is_some() && !matches!(self.outcome, Outcome::Solved(_)) {
            self.outcome = Outcome::Solving;
        }
    }

    fn spawn(&mut self, ctx: &eframe::egui::Context) {
        let setup = self.setup.clone();
        self.asked = Some(setup.clone());
        let model = setup.model();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let reply = solve_elastic(&model).map_err(|e| e.to_string());
            let _ = tx.send(reply);
            ctx.request_repaint();
        });
        self.worker = Some((setup, rx));
        if !matches!(self.outcome, Outcome::Solved(_)) {
            self.outcome = Outcome::Solving;
        }
    }

    /// Solves the current setup on the calling thread (for tests and the command line).
    pub fn solve_now(&self) -> Result<ElasticSolution, String> {
        solve_elastic(&self.setup.model()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coarse(id: &str) -> Stress {
        let mut s = Stress::new(id);
        s.setup.fineness = Fineness::Coarse;
        s
    }

    #[test]
    fn every_example_solves_and_holds_itself_in_equilibrium() {
        for e in &EXAMPLES {
            let s = coarse(e.id)
                .solve_now()
                .unwrap_or_else(|m| panic!("{}: {m}", e.id));
            assert!(
                s.displacement
                    .iter()
                    .all(|u| u[0].is_finite() && u[1].is_finite())
            );
            let off = s.imbalance[0].hypot(s.imbalance[1]);
            assert!(off <= 1e-4 * s.load_scale.max(1.0), "{}: {off}", e.id);
        }
    }

    #[test]
    fn the_hole_in_tension_stresses_its_edge_more_than_the_plate() {
        let stress = coarse("plate");
        let solved = Solved::new(stress.solve_now().expect("solves"), stress.setup.clone());
        let (_, peak) = solved.range(Field::VonMises);
        // The plate is pulled at 100 MPa over its whole end; the hole concentrates that.
        assert!(peak > 200e6 && peak < 400e6, "{peak}");
        let safety = solved.safety().expect("a safety factor");
        assert!((safety - 250e6 / solved.solution.max_von_mises).abs() < 1e-9);
        assert!(
            safety < 1.0,
            "a hole in a plate at 100 MPa yields this steel: {safety}"
        );
    }

    #[test]
    fn a_cantilever_tip_goes_down_and_the_column_stretches_under_its_weight() {
        let beam = coarse("beam");
        let s = beam.solve_now().expect("solves");
        let tip = s
            .points
            .iter()
            .zip(&s.displacement)
            .filter(|(p, _)| p[0] > 0.99)
            .map(|(_, u)| u[1])
            .fold(0.0_f64, f64::min);
        assert!(tip < 0.0, "{tip}");
        let column = coarse("column");
        let s = column.solve_now().expect("solves");
        let bottom = s
            .points
            .iter()
            .zip(&s.displacement)
            .filter(|(p, _)| p[1] < 0.01)
            .map(|(_, u)| u[1])
            .fold(0.0_f64, f64::min);
        // Hanging: ρ g L² / 2E for a bar of one dimension; a plate is a little stiffer.
        let bar = 2400.0 * 9.81 / (2.0 * 30e9);
        assert!(
            bottom < 0.0 && -bottom < 1.3 * bar && -bottom > 0.7 * bar,
            "{bottom} vs {bar}"
        );
    }

    #[test]
    fn a_kind_keeps_the_pressure_it_can_and_a_roller_holds_across_its_side() {
        let c = Kind::Traction.convert(StressCondition::Pressure(30e6), 1);
        assert_eq!(c, StressCondition::Traction { tx: -30e6, ty: 0.0 });
        assert_eq!(Kind::of(c), Kind::Traction);
        assert_eq!(Kind::of(StressCondition::FIXED), Kind::Fixed);
        // The bottom (0) and top (2) hold y; the right (1) and left (3) hold x.
        assert_eq!(
            Kind::Roller.convert(StressCondition::Free, 0),
            StressCondition::Support {
                ux: None,
                uy: Some(0.0)
            }
        );
        assert_eq!(
            Kind::Roller.convert(StressCondition::Free, 3),
            StressCondition::Support {
                ux: Some(0.0),
                uy: None
            }
        );
        assert!(!Kind::Roller.fits(4));
        assert!(Kind::Fixed.fits(4));
    }

    #[test]
    fn bad_numbers_are_put_back_in_range_and_the_plate_still_solves() {
        let mut s = Setup {
            width: f64::NAN,
            thickness: -1.0,
            hole_size: 9.0,
            hole_at: [5.0, -3.0],
            conditions: [
                StressCondition::Pressure(f64::INFINITY),
                StressCondition::FIXED,
                StressCondition::Free,
                StressCondition::Free,
                StressCondition::Free,
            ],
            ..Setup::default()
        };
        s.normalise();
        assert!(s.width > 0.0 && s.thickness > 0.0);
        let r = s.hole_size;
        assert!(s.hole_at[0] - r > 0.0 && s.hole_at[0] + r < s.width);
        s.fineness = Fineness::Coarse;
        assert!(solve_elastic(&s.model()).is_ok());
    }

    fn drawn(start: drawn_plate::Start) -> Setup {
        let mut s = Setup {
            drawn: Some(start.sketch()),
            fineness: Fineness::Coarse,
            gravity: false,
            ..Setup::default()
        };
        s.normalise();
        s
    }

    #[test]
    fn a_drawn_rectangle_in_uniform_tension_stretches_by_the_closed_form() {
        let mut s = drawn(drawn_plate::Start::Rectangle);
        let sigma = 100e6;
        let lie = |name: &str| match name {
            "bottom" | "top" => Lie::Horizontal,
            _ => Lie::Vertical,
        };
        for (name, c) in &mut s.line_conditions {
            *c = match name.as_str() {
                "right" => StressCondition::Traction { tx: sigma, ty: 0.0 },
                "left" => Kind::Roller.convert_lie(StressCondition::Free, lie(name)),
                "bottom" => Kind::Roller.convert_lie(StressCondition::Free, lie(name)),
                _ => StressCondition::Free,
            };
        }
        s.kind = ElasticityKind::PlaneStress;
        s.normalise();
        let m = s.properties();
        let sol = solve_elastic(&s.model()).expect("solves");
        for (q, u) in sol.points.iter().zip(&sol.displacement) {
            let ex = sigma * q[0] / m.young;
            let ey = -m.poisson * sigma * q[1] / m.young;
            assert!(
                (u[0] - ex).abs() < 1e-9 * ex.abs().max(1e-6),
                "{q:?}: {u:?}"
            );
            assert!(
                (u[1] - ey).abs() < 1e-9 * ey.abs().max(1e-6),
                "{q:?}: {u:?}"
            );
        }
    }

    #[test]
    fn a_roller_follows_the_direction_of_its_line_and_lets_go_of_a_curved_one() {
        let mut s = drawn(drawn_plate::Start::Rectangle);
        for (name, c) in &mut s.line_conditions {
            if name == "left" {
                *c = Kind::Roller.convert_lie(StressCondition::Free, Lie::Vertical);
            }
        }
        // The plate is redrawn with a round hole whose line is named "left": a curved line.
        let mut sketch = drawn_plate::Start::RectangleWithHole.sketch();
        sketch.names.clear();
        let hole = sketch.entities.len() - 1;
        sketch.name(hole, "left");
        s.drawn = Some(sketch);
        s.normalise();
        let held = s
            .line_conditions
            .iter()
            .find(|(n, _)| n == "left")
            .map(|(_, c)| *c);
        assert_eq!(held, Some(StressCondition::Free));
    }

    #[test]
    fn the_drawn_bracket_bends_down_at_its_loaded_side() {
        let mut stress = Stress::new("plate");
        stress.demo_drawn(false);
        stress.setup.fineness = Fineness::Coarse;
        assert_eq!(stress.setup.line_count(), 6);
        let sol = stress.solve_now().expect("solves");
        let lowest = sol
            .displacement
            .iter()
            .map(|u| u[1])
            .fold(0.0_f64, f64::min);
        assert!(lowest < 0.0, "{lowest}");
        assert!(sol.max_von_mises.is_finite() && sol.max_von_mises > 0.0);
        let reaction: f64 = sol.reactions.iter().map(|r| r.force[1]).sum();
        // The wall holds the whole load: 20 MPa over the 0.3 - 0.12 m side, 0.01 m deep.
        let load = 20e6 * (0.3 - 0.12) * 0.01;
        assert!(
            (reaction - load).abs() < 1e-3 * load,
            "{reaction} against {load}"
        );
    }

    #[test]
    fn the_hole_is_a_line_only_when_there_is_one() {
        let mut s = Setup::default();
        assert_eq!(s.lines(), 5);
        s.hole = Hole::None;
        assert_eq!(s.lines(), 4);
        assert!(!s.has_line(4));
        assert_eq!(s.model().conditions.len(), 4);
    }

    #[test]
    fn every_field_has_a_value_at_every_point_and_a_sensible_range() {
        let stress = coarse("shear");
        let solved = Solved::new(stress.solve_now().expect("solves"), stress.setup.clone());
        for f in Field::ALL {
            assert_eq!(solved.field(f).len(), solved.solution.points.len(), "{f:?}");
            let (lo, hi) = solved.range(f);
            assert!(lo.is_finite() && hi >= lo, "{f:?}");
        }
        let (lo, _) = solved.range(Field::VonMises);
        assert!(lo >= 0.0);
        let (lo, hi) = solved.range(Field::Txy);
        assert!(hi > 0.0 && lo < hi);
        let (lo, hi) = solved.range(Field::Displacement);
        assert!(lo >= 0.0 && (hi - solved.solution.max_displacement).abs() <= 1e-9 * hi.max(1e-12));
    }

    #[test]
    fn the_magnification_is_a_round_number_that_makes_the_motion_readable() {
        assert_eq!(nice(0.3), 1.0);
        assert_eq!(nice(1.2), 1.0);
        assert_eq!(nice(130.0), 100.0);
        assert_eq!(nice(260.0), 200.0);
        assert_eq!(nice(480.0), 500.0);
        assert_eq!(nice(900.0), 1000.0);
        assert_eq!(nice(f64::NAN), 1.0);
        let stress = coarse("beam");
        let solved = Solved::new(stress.solve_now().expect("solves"), stress.setup.clone());
        let m = solved.auto_magnification();
        let drawn = m * solved.solution.max_displacement;
        let plate = stress.setup.width.max(stress.setup.height);
        assert!(
            drawn > 0.01 * plate && drawn < 0.12 * plate,
            "{drawn} of {plate}"
        );
        let moved = solved.moved(0, m);
        assert!(moved.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn the_ramp_starts_at_the_whole_load_and_a_new_example_puts_it_back() {
        let mut s = Stress::new("beam");
        assert_eq!(s.load_share(), 1.0);
        s.player.frame = 0;
        assert_eq!(s.load_share(), 0.0);
        s.player.frame = RAMP / 2;
        assert!(s.load_share() > 0.4 && s.load_share() < 0.6);
        s.player.playing = true;
        s.load_example("column");
        assert_eq!((s.player.frame, s.player.playing), (RAMP - 1, false));
    }
}
