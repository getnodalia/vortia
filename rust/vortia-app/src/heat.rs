// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of the Heat page: a plate, perhaps with a hole, with a condition on each of its
//! lines, solved on a worker thread whenever anything changes. The drawing and the panels are
//! in `app/heat.rs`; everything here can be tested without a window.

use crate::drawn_plate::{self, Draft, Start};
use crate::player::Player;
use crate::stage::Stage;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use vortia_fem::shapes;
use vortia_fem::{Condition, HeatModel, HeatSolution, Material, Transient, solve_heat};
use vortia_mesh::tri2d::Region;
use vortia_sketch::{Loops, Sketch};

/// The four sides of the plate, counter-clockwise from the bottom, and the hole.
pub const EDGES: [&str; 4] = ["bottom", "right", "top", "left"];
pub const HOLE: &str = "hole";
/// The chords of a round hole.
const CHORDS: usize = 72;
/// The least a hole leaves of the plate around it, as a fraction of the smaller side.
const WALL: f64 = 0.04;

/// The boundary lines in the order the page lists them: the sides, then the hole.
pub fn line_name(index: usize) -> &'static str {
    EDGES.get(index).copied().unwrap_or(HOLE)
}

/// What the hole is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hole {
    None,
    Round,
    Square,
}

impl Hole {
    pub const ALL: [Hole; 3] = [Hole::None, Hole::Round, Hole::Square];

    pub fn title(self) -> &'static str {
        match self {
            Hole::None => "No hole",
            Hole::Round => "Round hole",
            Hole::Square => "Square hole",
        }
    }
}

/// The kinds of condition a line can have, without their numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Insulated,
    Temperature,
    Flux,
    Convection,
}

impl Kind {
    pub const ALL: [Kind; 4] = [
        Kind::Insulated,
        Kind::Temperature,
        Kind::Flux,
        Kind::Convection,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Kind::Insulated => "Insulated",
            Kind::Temperature => "Fixed temperature",
            Kind::Flux => "Heat flux",
            Kind::Convection => "Convection",
        }
    }

    pub fn of(condition: Condition) -> Kind {
        match condition {
            Condition::Insulated => Kind::Insulated,
            Condition::Temperature(_) => Kind::Temperature,
            Condition::Flux(_) => Kind::Flux,
            Condition::Convection { .. } => Kind::Convection,
        }
    }

    /// A condition of this kind that keeps what the old one said where it can.
    pub fn convert(self, from: Condition) -> Condition {
        let (temperature, flux, h, ambient) = match from {
            Condition::Insulated => (20.0, 0.0, 15.0, 20.0),
            Condition::Temperature(t) => (t, 0.0, 15.0, t),
            Condition::Flux(q) => (20.0, q, 15.0, 20.0),
            Condition::Convection { h, ambient } => (ambient, 0.0, h, ambient),
        };
        match self {
            Kind::Insulated => Condition::Insulated,
            Kind::Temperature => Condition::Temperature(temperature),
            Kind::Flux => Condition::Flux(if flux == 0.0 { 500.0 } else { flux }),
            Kind::Convection => Condition::Convection { h, ambient },
        }
    }
}

/// How fine the mesh is: the triangles along the larger side of the plate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fineness {
    Coarse,
    Medium,
    Fine,
}

impl Fineness {
    pub const ALL: [Fineness; 3] = [Fineness::Coarse, Fineness::Medium, Fineness::Fine];

    pub fn title(self) -> &'static str {
        match self {
            Fineness::Coarse => "Coarse",
            Fineness::Medium => "Medium",
            Fineness::Fine => "Fine",
        }
    }

    pub fn cells(self) -> f64 {
        match self {
            Fineness::Coarse => 24.0,
            Fineness::Medium => 48.0,
            Fineness::Fine => 96.0,
        }
    }
}

/// The materials the page offers, with their properties at room temperature.
pub const MATERIALS: [(&str, Material); 6] = [
    ("Copper", Material::COPPER),
    ("Aluminium", Material::ALUMINIUM),
    ("Steel", Material::STEEL),
    ("Concrete", Material::CONCRETE),
    ("Glass", Material::GLASS),
    ("Wood", Material::WOOD),
];

/// Everything the person chooses: the same values give the same answer, so a change is
/// whatever differs from what was last asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// Width and height of the plate, in metres.
    pub width: f64,
    pub height: f64,
    /// The depth of the plate, in metres.
    pub thickness: f64,
    pub hole: Hole,
    /// The centre of the hole.
    pub hole_at: [f64; 2],
    /// The radius of a round hole, or the half side of a square one.
    pub hole_size: f64,
    /// An index into [`MATERIALS`], or `MATERIALS.len()` for the custom one.
    pub material: usize,
    pub custom: Material,
    /// Heat generated per unit volume, in W/m³.
    pub source: f64,
    /// The condition on each line: the four sides, then the hole.
    pub conditions: [Condition; 5],
    /// A drawn outline (millimetres) that replaces the rectangle and its hole, or `None` for
    /// the parametric plate.
    pub drawn: Option<Sketch>,
    /// The condition on each line of the drawn outline, by the name its edges carry.
    pub line_conditions: Vec<(String, Condition)>,
    pub fineness: Fineness,
    pub transient: bool,
    pub initial: f64,
    pub duration: f64,
    pub steps: usize,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            width: 0.4,
            height: 0.3,
            thickness: 0.02,
            hole: Hole::Round,
            hole_at: [0.2, 0.15],
            hole_size: 0.06,
            material: 1,
            custom: Material::ALUMINIUM,
            source: 0.0,
            conditions: [
                Condition::Insulated,
                Condition::Temperature(20.0),
                Condition::Insulated,
                Condition::Temperature(100.0),
                Condition::Insulated,
            ],
            drawn: None,
            line_conditions: Vec::new(),
            fineness: Fineness::Medium,
            transient: false,
            initial: 20.0,
            duration: 600.0,
            steps: 120,
        }
    }
}

/// A condition with its numbers put back inside what is physical.
fn clean(c: Condition) -> Condition {
    let fix = |v: f64, lo: f64, hi: f64| if v.is_finite() { v.clamp(lo, hi) } else { lo };
    match c {
        Condition::Insulated => Condition::Insulated,
        Condition::Temperature(t) => Condition::Temperature(fix(t, -273.15, 5000.0)),
        Condition::Flux(q) => Condition::Flux(fix(q, -1e9, 1e9)),
        Condition::Convection { h, ambient } => Condition::Convection {
            h: fix(h, 0.01, 1e6),
            ambient: fix(ambient, -273.15, 5000.0),
        },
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
    pub fn condition(&self, index: usize) -> Option<Condition> {
        if self.drawn.is_some() {
            self.line_conditions.get(index).map(|(_, c)| *c)
        } else if index < self.lines() {
            self.conditions.get(index).copied()
        } else {
            None
        }
    }

    /// The condition on line `index`, to change.
    pub fn condition_mut(&mut self, index: usize) -> Option<&mut Condition> {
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

    /// The properties of the material in use.
    pub fn properties(&self) -> Material {
        MATERIALS
            .get(self.material)
            .map_or(self.custom, |(_, m)| *m)
    }

    /// Whether the hole is drawn at all.
    pub fn has_hole(&self) -> bool {
        self.hole != Hole::None
    }

    /// Whether the line (a side, or the hole) exists in this plate.
    pub fn has_line(&self, index: usize) -> bool {
        index < EDGES.len() || self.has_hole()
    }

    /// How many lines the plate has.
    pub fn lines(&self) -> usize {
        EDGES.len() + usize::from(self.has_hole())
    }

    /// The largest hole size that still leaves a wall around it.
    pub fn most_hole(&self) -> f64 {
        (self.width.min(self.height) / 2.0 - self.width.min(self.height) * WALL).max(0.001)
    }

    /// Puts every number back inside what the plate can be: positive sizes, a hole that fits.
    pub fn normalise(&mut self) {
        let fix = |v: &mut f64, lo: f64, hi: f64| {
            *v = if v.is_finite() { v.clamp(lo, hi) } else { lo };
        };
        fix(&mut self.width, 0.01, 100.0);
        fix(&mut self.height, 0.01, 100.0);
        fix(&mut self.thickness, 0.0001, 100.0);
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
        fix(&mut self.initial, -273.15, 5000.0);
        fix(&mut self.duration, 1e-3, 1e9);
        self.steps = self.steps.clamp(1, 2000);
        fix(&mut self.source, -1e9, 1e9);
        for c in &mut self.conditions {
            *c = clean(*c);
        }
        if let Some(loops) = self.drawn_loops() {
            drawn_plate::reconcile(
                &mut self.line_conditions,
                &drawn_plate::names(&loops),
                Condition::Insulated,
            );
            if let Some([x0, y0, x1, y1]) = drawn_plate::bounds(&loops) {
                self.width = (x1 - x0).max(0.01);
                self.height = (y1 - y0).max(0.01);
            }
        }
        for (_, c) in &mut self.line_conditions {
            *c = clean(*c);
        }
        let m = &mut self.custom;
        fix(&mut m.conductivity, 0.001, 1e4);
        fix(&mut m.density, 1.0, 1e5);
        fix(&mut m.specific_heat, 10.0, 1e5);
    }

    /// The region the mesher cuts.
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
    pub fn model(&self) -> HeatModel {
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
        HeatModel {
            region: self.region(),
            size,
            thickness: self.thickness,
            material: self.properties(),
            source: self.source,
            conditions,
            transient: self.transient.then_some(Transient {
                initial: self.initial,
                duration: self.duration,
                steps: self.steps,
                theta: 1.0,
            }),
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

fn plate_with_a_hole() -> Setup {
    Setup::default()
}

fn pipe_in_a_wall() -> Setup {
    Setup {
        width: 0.6,
        height: 0.6,
        thickness: 1.0,
        hole: Hole::Round,
        hole_at: [0.3, 0.3],
        hole_size: 0.1,
        material: 3,
        conditions: [
            Condition::Convection {
                h: 10.0,
                ambient: 5.0,
            },
            Condition::Convection {
                h: 10.0,
                ambient: 5.0,
            },
            Condition::Convection {
                h: 10.0,
                ambient: 5.0,
            },
            Condition::Convection {
                h: 10.0,
                ambient: 5.0,
            },
            Condition::Temperature(80.0),
        ],
        ..Setup::default()
    }
}

fn chip_on_a_board() -> Setup {
    Setup {
        width: 0.1,
        height: 0.06,
        thickness: 0.05,
        hole: Hole::None,
        material: 1,
        source: 1.5e5,
        conditions: [
            Condition::Convection {
                h: 250.0,
                ambient: 25.0,
            },
            Condition::Insulated,
            Condition::Convection {
                h: 40.0,
                ambient: 25.0,
            },
            Condition::Insulated,
            Condition::Insulated,
        ],
        ..Setup::default()
    }
}

fn cooling_block() -> Setup {
    let sides = Condition::Convection {
        h: 40.0,
        ambient: 20.0,
    };
    Setup {
        width: 0.2,
        height: 0.2,
        thickness: 0.2,
        hole: Hole::None,
        material: 2,
        conditions: [sides, sides, sides, sides, Condition::Insulated],
        transient: true,
        initial: 300.0,
        duration: 3600.0,
        steps: 120,
        ..Setup::default()
    }
}

fn quenched_wall() -> Setup {
    Setup {
        width: 0.4,
        height: 0.12,
        thickness: 1.0,
        hole: Hole::None,
        material: 3,
        conditions: [
            Condition::Insulated,
            Condition::Insulated,
            Condition::Insulated,
            Condition::Temperature(60.0),
            Condition::Insulated,
        ],
        transient: true,
        initial: 10.0,
        duration: 86_400.0,
        steps: 120,
        ..Setup::default()
    }
}

pub const EXAMPLES: [Example; 5] = [
    Example {
        id: "plate",
        title: "Plate with a hole between two temperatures",
        detail: "A hot side, a cold side and a hole the heat has to go round.",
        setup: plate_with_a_hole,
    },
    Example {
        id: "pipe",
        title: "Hot pipe through a wall",
        detail: "A pipe held at 80 °C in a concrete wall cooled by the air outside.",
        setup: pipe_in_a_wall,
    },
    Example {
        id: "chip",
        title: "Chip generating heat",
        detail: "A block with a volumetric heat source, cooled from below and above.",
        setup: chip_on_a_board,
    },
    Example {
        id: "block",
        title: "Steel block cooling in the air",
        detail: "A hot block losing heat by convection, in time.",
        setup: cooling_block,
    },
    Example {
        id: "wall",
        title: "Heat soaking into a wall",
        detail: "A cold wall heated from one face for a day.",
        setup: quenched_wall,
    },
];

/// What the solver has said about the current setup.
#[derive(Clone)]
pub enum Outcome {
    /// Nothing asked yet.
    Idle,
    /// A solve is running; the last good answer, if any, stays on screen.
    Solving,
    Solved(Arc<Solved>),
    Failed(String),
}

/// A solution with the range its colours span.
pub struct Solved {
    pub solution: HeatSolution,
    /// The setup it answers.
    pub setup: Setup,
    /// The lowest and highest temperature over the whole run, so the colours do not jump
    /// from frame to frame.
    pub range: (f64, f64),
    /// The largest heat flux over the whole run, so the arrows do not change scale from frame
    /// to frame.
    pub flux_peak: f64,
}

impl Solved {
    fn new(solution: HeatSolution, setup: Setup) -> Self {
        let mut range = (solution.min, solution.max);
        for (_, frame) in &solution.frames {
            for &v in frame {
                range = (range.0.min(v), range.1.max(v));
            }
        }
        if !(range.0.is_finite() && range.1.is_finite()) {
            range = (0.0, 1.0);
        }
        let magnitude = |q: &[f64; 2]| q[0].hypot(q[1]);
        let mut flux_peak = solution.flux.iter().map(magnitude).fold(0.0_f64, f64::max);
        for (_, frame) in &solution.frames {
            let peak = solution
                .flux_of(frame)
                .iter()
                .map(magnitude)
                .fold(0.0_f64, f64::max);
            flux_peak = flux_peak.max(peak);
        }
        Self {
            solution,
            setup,
            range,
            flux_peak,
        }
    }

    /// The heat flux in each triangle at a frame, or the final one.
    pub fn flux(&self, frame: usize) -> Vec<[f64; 2]> {
        match self.solution.frames.get(frame) {
            Some((_, field)) => self.solution.flux_of(field),
            None => self.solution.flux.clone(),
        }
    }

    /// The temperatures at a frame of a transient run, or the final ones.
    pub fn field(&self, frame: usize) -> &[f64] {
        self.solution
            .frames
            .get(frame)
            .map_or(self.solution.temperature.as_slice(), |(_, f)| f.as_slice())
    }

    /// The time of a frame, in seconds.
    pub fn time(&self, frame: usize) -> f64 {
        self.solution.frames.get(frame).map_or(0.0, |(t, _)| *t)
    }

    /// How many frames a transient run kept (zero for a steady solution).
    pub fn frames(&self) -> usize {
        self.solution.frames.len()
    }
}

type Reply = Result<HeatSolution, String>;

/// The Heat page's state.
pub struct Heat {
    /// The step its window is open on.
    pub stage: Stage,
    pub setup: Setup,
    /// The line that is picked (an index for [`line_name`]).
    pub selected: Option<usize>,
    pub show_mesh: bool,
    pub show_flux: bool,
    pub outcome: Outcome,
    /// The frame of a transient run on show, and the playback of the run.
    pub player: Player,
    /// Whether the hole is being dragged.
    pub dragging: bool,
    /// The outline being drawn, when the plate is a drawn one.
    pub draft: Option<Draft>,
    /// The example it was started from.
    pub example: Option<&'static str>,
    /// What was last handed to the worker, to tell when something changed.
    asked: Option<Setup>,
    worker: Option<(Setup, Receiver<Reply>)>,
    /// The last solution that answers a setup, shown while a newer one is being solved.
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

impl Default for Heat {
    fn default() -> Self {
        Self::new("")
    }
}

impl Heat {
    /// A page started from an example (the first when the id is unknown).
    pub fn new(example: &str) -> Self {
        let chosen = EXAMPLES
            .iter()
            .find(|e| e.id == example)
            .or_else(|| EXAMPLES.first());
        let mut heat = Self {
            stage: Stage::default(),
            setup: chosen.map_or_else(Setup::default, |e| (e.setup)()),
            selected: None,
            show_mesh: false,
            show_flux: false,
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
        heat.setup.normalise();
        heat
    }

    /// Replaces the plate with an example.
    pub fn load_example(&mut self, id: &str) {
        self.file = None;
        self.start = false;
        let fresh = Heat::new(id);
        self.setup = fresh.setup;
        self.example = fresh.example;
        self.selected = None;
        self.draft = None;
        self.player.rewind();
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
        self.player.rewind();
    }

    /// An L-shaped plate drawn from scratch with heat going in at the left and out through the
    /// notch, for the screenshots; `editing` shows the sketch instead of the results.
    pub fn demo_drawn(&mut self, editing: bool) {
        self.draw_own(Start::LShape);
        self.setup.normalise();
        let air = Condition::Convection {
            h: 60.0,
            ambient: 20.0,
        };
        for (name, c) in &mut self.setup.line_conditions {
            *c = match name.as_str() {
                "left" => Condition::Temperature(120.0),
                "right" => Condition::Temperature(20.0),
                "notch_top" | "notch_side" => air,
                _ => Condition::Insulated,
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

    /// What is on screen: the newest solution that answers some setup.
    pub fn shown(&self) -> Option<&Arc<Solved>> {
        match &self.outcome {
            Outcome::Solved(s) => Some(s),
            _ => self.last.as_ref(),
        }
    }

    /// Whether a solve is running.
    pub fn solving(&self) -> bool {
        self.worker.is_some()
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
                            self.player.clamp(solved.frames());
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
            let reply = solve_heat(&model).map_err(|e| e.to_string());
            let _ = tx.send(reply);
            ctx.request_repaint();
        });
        self.worker = Some((setup, rx));
        if !matches!(self.outcome, Outcome::Solved(_)) {
            self.outcome = Outcome::Solving;
        }
    }

    /// Solves the current setup on the calling thread (for tests and the command line).
    pub fn solve_now(&self) -> Result<HeatSolution, String> {
        solve_heat(&self.setup.model()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_example_solves() {
        for e in &EXAMPLES {
            let mut heat = Heat::new(e.id);
            heat.setup.fineness = Fineness::Coarse;
            let s = heat.solve_now().unwrap_or_else(|m| panic!("{}: {m}", e.id));
            assert!(s.max >= s.min, "{}", e.id);
            assert!(s.temperature.iter().all(|t| t.is_finite()), "{}", e.id);
        }
    }

    #[test]
    fn the_plate_with_a_hole_stays_between_its_two_temperatures() {
        let mut heat = Heat::new("plate");
        heat.setup.fineness = Fineness::Coarse;
        let s = heat.solve_now().expect("solves");
        assert!(s.min > 19.999 && s.max < 100.001, "{} {}", s.min, s.max);
        let b = s.balance.expect("a balance");
        assert!(
            b.imbalance.abs()
                < 1e-3
                    * b.boundaries
                        .iter()
                        .map(|x| x.heat.abs())
                        .fold(1.0, f64::max)
        );
    }

    fn drawn(start: drawn_plate::Start) -> Setup {
        let mut s = Setup {
            drawn: Some(start.sketch()),
            fineness: Fineness::Coarse,
            ..Setup::default()
        };
        s.normalise();
        s
    }

    #[test]
    fn a_drawn_rectangle_conducts_like_the_one_dimensional_closed_form() {
        let mut s = drawn(drawn_plate::Start::Rectangle);
        // The drawn lines are named bottom, right, top and left; hot on the left, cold on the
        // right, insulated above and below: the temperature falls linearly along x.
        for (name, c) in &mut s.line_conditions {
            *c = match name.as_str() {
                "left" => Condition::Temperature(100.0),
                "right" => Condition::Temperature(20.0),
                _ => Condition::Insulated,
            };
        }
        assert!((s.width - 0.4).abs() < 1e-12 && (s.height - 0.3).abs() < 1e-12);
        let sol = solve_heat(&s.model()).expect("solves");
        for (q, t) in sol.points.iter().zip(&sol.temperature) {
            let exact = 100.0 - 80.0 * q[0] / 0.4;
            assert!((t - exact).abs() < 1e-6, "{q:?}: {t} against {exact}");
        }
    }

    #[test]
    fn a_drawn_plate_with_a_hole_keeps_its_area_and_balances() {
        let mut s = drawn(drawn_plate::Start::RectangleWithHole);
        for (name, c) in &mut s.line_conditions {
            *c = match name.as_str() {
                "left" => Condition::Temperature(100.0),
                "right" => Condition::Temperature(20.0),
                _ => Condition::Insulated,
            };
        }
        let sol = solve_heat(&s.model()).expect("solves");
        let area: f64 = sol
            .triangles
            .iter()
            .map(|t| {
                let p = |i: usize| sol.points.get(t[i]).copied().unwrap_or([0.0; 2]);
                let (a, b, c) = (p(0), p(1), p(2));
                0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs()
            })
            .sum();
        let exact = 0.4 * 0.3 - std::f64::consts::PI * 0.06 * 0.06;
        // The 72 chords of the hole are polygons inside the circle, so the mesh is a hair larger.
        assert!(
            (area - exact).abs() < 2e-3 * exact,
            "{area} against {exact}"
        );
        let b = sol.balance.expect("a balance");
        let scale = b
            .boundaries
            .iter()
            .map(|x| x.heat.abs())
            .fold(1.0, f64::max);
        assert!(b.imbalance.abs() < 1e-3 * scale, "{}", b.imbalance);
    }

    #[test]
    fn the_conditions_of_a_drawn_plate_follow_the_names_of_its_lines() {
        let mut s = drawn(drawn_plate::Start::LShape);
        let names: Vec<_> = s.line_conditions.iter().map(|(n, _)| n.clone()).collect();
        assert_eq!(names.len(), 6, "{names:?}");
        if let Some((_, c)) = s.line_conditions.iter_mut().find(|(n, _)| n == "left") {
            *c = Condition::Temperature(70.0);
        }
        // Drawing a new outline keeps what is still named the same and starts new lines insulated.
        s.drawn = Some(drawn_plate::Start::Rectangle.sketch());
        s.normalise();
        assert_eq!(s.line_conditions.len(), 4);
        assert!(
            s.line_conditions
                .iter()
                .any(|(n, c)| n == "left" && *c == Condition::Temperature(70.0))
        );
    }

    #[test]
    fn drawing_an_own_plate_replaces_the_example_and_a_blank_one_waits_to_be_closed() {
        let mut heat = Heat::new("plate");
        heat.draw_own(Start::Rectangle);
        heat.setup.normalise();
        assert!(heat.setup.solvable() && heat.example.is_none());
        assert_eq!(heat.setup.line_count(), 4);
        heat.draw_own(Start::Blank);
        heat.setup.normalise();
        assert!(
            !heat.setup.solvable(),
            "an outline with no edges has nothing to solve"
        );
        assert_eq!(heat.setup.line_count(), 0);
        heat.use_parametric();
        assert!(heat.setup.solvable() && heat.draft.is_none());
        assert_eq!(heat.setup.line_count(), 5);
    }

    #[test]
    fn the_drawn_demo_solves_between_its_two_temperatures() {
        let mut heat = Heat::new("plate");
        heat.demo_drawn(false);
        heat.setup.fineness = Fineness::Coarse;
        let s = heat.solve_now().expect("solves");
        assert!(s.min > 19.999 && s.max < 120.001, "{} {}", s.min, s.max);
    }

    #[test]
    fn a_hole_is_kept_inside_the_plate() {
        let mut s = Setup {
            hole_at: [5.0, -3.0],
            hole_size: 9.0,
            ..Setup::default()
        };
        s.normalise();
        let r = s.hole_size;
        assert!(s.hole_at[0] - r > 0.0 && s.hole_at[0] + r < s.width);
        assert!(s.hole_at[1] - r > 0.0 && s.hole_at[1] + r < s.height);
    }

    #[test]
    fn bad_numbers_are_put_back_in_range() {
        let mut s = Setup {
            width: f64::NAN,
            thickness: -1.0,
            steps: 0,
            source: f64::INFINITY,
            conditions: [
                Condition::Convection {
                    h: -5.0,
                    ambient: f64::NAN,
                },
                Condition::Insulated,
                Condition::Insulated,
                Condition::Insulated,
                Condition::Insulated,
            ],
            ..Setup::default()
        };
        s.normalise();
        assert!(s.width > 0.0 && s.thickness > 0.0 && s.steps >= 1 && s.source.is_finite());
        assert!(solve_heat(&s.model()).is_ok());
    }

    #[test]
    fn a_kind_keeps_the_temperature_it_can() {
        let c = Kind::Convection.convert(Condition::Temperature(80.0));
        assert_eq!(
            c,
            Condition::Convection {
                h: 15.0,
                ambient: 80.0
            }
        );
        assert_eq!(Kind::of(c), Kind::Convection);
        assert_eq!(Kind::Insulated.convert(c), Condition::Insulated);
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
    fn a_square_hole_meshes_and_is_clockwise() {
        let mut heat = Heat::new("plate");
        heat.setup.hole = Hole::Square;
        heat.setup.fineness = Fineness::Coarse;
        let s = heat.solve_now().expect("solves");
        // The hole removes its own area from the plate.
        let area: f64 = s
            .triangles
            .iter()
            .map(|t| {
                let p = |i: usize| s.points[t[i]];
                0.5 * ((p(1)[0] - p(0)[0]) * (p(2)[1] - p(0)[1])
                    - (p(2)[0] - p(0)[0]) * (p(1)[1] - p(0)[1]))
            })
            .sum();
        let expected = 0.4 * 0.3 - (2.0 * 0.06) * (2.0 * 0.06);
        assert!((area - expected).abs() < 1e-9, "{area} {expected}");
    }

    #[test]
    fn a_transient_example_keeps_frames_and_a_steady_one_does_not() {
        let mut heat = Heat::new("block");
        heat.setup.fineness = Fineness::Coarse;
        let s = Solved::new(heat.solve_now().expect("solves"), heat.setup.clone());
        assert!(s.frames() > 2);
        assert!(s.range.1 >= 299.9, "{:?}", s.range);
        assert!(s.time(s.frames() - 1) > 3599.0);
        let steady = Heat::new("plate");
        let s = Solved::new(steady.solve_now().expect("solves"), steady.setup.clone());
        assert_eq!(s.frames(), 0);
        assert_eq!(s.field(0).len(), s.solution.temperature.len());
    }

    #[test]
    fn the_heat_flux_follows_the_frames_of_a_run_on_one_scale() {
        let mut heat = Heat::new("block");
        heat.setup.fineness = Fineness::Coarse;
        let s = Solved::new(heat.solve_now().expect("solves"), heat.setup.clone());
        let size = |frame: usize| {
            s.flux(frame)
                .iter()
                .map(|q| q[0].hypot(q[1]))
                .fold(0.0_f64, f64::max)
        };
        let last = s.frames() - 1;
        // The block starts at one temperature, so it has no heat flux, and then cools from its
        // faces: the flux has to be taken for the frame on show and not once for the run.
        assert!(size(0) < 1e-6, "{}", size(0));
        assert!(size(last / 2) > 1.0, "{}", size(last / 2));
        let peak = (0..=last).map(size).fold(0.0_f64, f64::max);
        assert!(
            (s.flux_peak - peak).abs() <= 1e-9 * peak.max(1.0),
            "{} {peak}",
            s.flux_peak
        );
        assert!((0..=last).all(|f| size(f) <= s.flux_peak + 1e-9));
        // A steady plate has the one flux it solved for.
        let steady = Heat::new("plate");
        let p = Solved::new(steady.solve_now().expect("solves"), steady.setup.clone());
        assert_eq!(p.flux(0), p.solution.flux);
        assert!(p.flux_peak > 0.0);
    }

    #[test]
    fn a_new_example_puts_the_playback_back_at_the_start() {
        let mut heat = Heat::new("block");
        heat.player.frame = 5;
        heat.player.playing = true;
        heat.load_example("chip");
        assert_eq!((heat.player.frame, heat.player.playing), (0, false));
    }
}
