// SPDX-License-Identifier: GPL-3.0-or-later
//! The Structures page's model of what is on screen: the text of a structure, what solving it
//! gave, and the geometry of its drawing (where members, supports and diagrams go). The
//! egui drawing itself is in `app/structures.rs`; everything that can be wrong lives here,
//! where it can be tested without a window.

use crate::space3d::{Camera, SpaceView};
use crate::stage::Stage;
use std::path::Path;
use vortia_struct::{
    Modal, Model, Solution, SpaceDirection, SpaceModal, SpaceModel, SpaceSeismic, SpaceSolution,
    examples, is_space, modal, parse_space, solve, solve_space, space_modal, space_seismic, text,
};

/// A model over this many nodes is solved when asked, not on every keystroke.
pub const AUTO_SOLVE_NODES: usize = 100;

/// Which diagram is drawn over the structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// The structure and its loads only.
    Loads,
    /// Axial force.
    Axial,
    /// Shear force.
    Shear,
    /// Bending moment.
    #[default]
    Moment,
    /// The deformed shape.
    Deflection,
    /// The natural modes: frequencies and shapes of free vibration.
    Modes,
    /// The buckling load factors and the buckled shapes.
    Buckling,
    /// The motion of the structure in time under a load that changes.
    Response,
    /// The peak response to a ground motion, by the response-spectrum method.
    Seismic,
}

impl View {
    /// The views in the order of the tabs.
    pub const ALL: [View; 9] = [
        View::Loads,
        View::Axial,
        View::Shear,
        View::Moment,
        View::Deflection,
        View::Modes,
        View::Buckling,
        View::Response,
        View::Seismic,
    ];

    /// Whether it is a picture of the structure at rest under its loads.
    pub fn is_still(self) -> bool {
        !matches!(
            self,
            View::Modes | View::Buckling | View::Response | View::Seismic
        )
    }

    /// The tab's name.
    pub fn title(self) -> &'static str {
        match self {
            View::Loads => "Loads",
            View::Axial => "Axial force",
            View::Shear => "Shear force",
            View::Moment => "Bending moment",
            View::Deflection => "Deflection",
            View::Modes => "Modes",
            View::Buckling => "Buckling",
            View::Response => "Response",
            View::Seismic => "Seismic",
        }
    }

    /// The unit the diagram is read in.
    pub fn unit(self) -> &'static str {
        match self {
            View::Loads | View::Modes | View::Buckling | View::Response | View::Seismic => "",
            View::Axial | View::Shear => "kN",
            View::Moment => "kN·m",
            View::Deflection => "mm",
        }
    }
}

/// What the text came to.
pub enum Outcome {
    /// Read and solved.
    Solved(Box<(Model, Solution)>),
    /// A space frame, read and solved.
    Space(Box<(SpaceModel, SpaceSolution)>),
    /// Read, but too large to solve on every keystroke: press Solve.
    Waiting(Box<Model>),
    /// A space frame, read but too large to solve on every keystroke: press Solve.
    SpaceWaiting(Box<SpaceModel>),
    /// Not a structure yet: why.
    Failed(String),
}

/// The state of the Structures page.
pub struct Structures {
    /// The model text being edited.
    pub text: String,
    /// The path typed in the file field.
    pub file: String,
    /// The diagram shown.
    pub view: View,
    /// What the text came to.
    pub outcome: Outcome,
    /// Something to tell the person (a file saved, a file that did not read).
    pub notice: Option<String>,
    /// The natural modes of the solved model, found when the Modes view first asks for them.
    pub modal: Option<Result<Modal, String>>,
    /// The mode drawn, from 0.
    pub mode: usize,
    /// The buckling load factors of the solved model, found when the Buckling view first asks.
    pub buckling: Option<Result<vortia_struct::Buckling, String>>,
    /// The buckling mode drawn, from 0.
    pub buckling_mode: usize,
    /// Whether the plane model is solved on its deformed shape (P-Δ).
    pub second_order: bool,
    /// How much the second-order solution moves more than the first-order one.
    pub amplification: Option<f64>,
    /// The playback of the mode's swing: one frame per step of its cycle.
    pub swing: crate::player::Player,
    /// What load acts in the Response view, chosen once the modes are known.
    pub setup: Option<crate::response::Setup>,
    /// What the structure does under it, found when the Response view first asks.
    pub response: Option<Result<vortia_struct::Dynamic, String>>,
    /// The node whose motion is plotted, from 0; the one that moves most when none was picked.
    pub response_node: Option<usize>,
    /// The playback of the response: one frame per time step.
    pub playback: crate::player::Player,
    /// What ground motion acts in the Seismic view.
    pub quake_setup: crate::seismic::Setup,
    /// What the structure does under it, found when the Seismic view first asks.
    pub quake: Option<Result<vortia_struct::spectral::Seismic, String>>,
    /// The mode drawn in the Seismic view; none shows the combined peak.
    pub quake_mode: Option<usize>,
    /// The playback of the shaking: one frame per step of the swing.
    pub shake: crate::player::Player,
    /// The natural modes of the solved space frame, found when the Modes view first asks.
    pub space_modal: Option<Result<SpaceModal, String>>,
    /// The mode drawn over a space frame, from 0.
    pub space_mode: usize,
    /// What a space frame does under the ground motion, found when the Seismic view first asks.
    pub space_quake: Option<Result<SpaceSeismic, String>>,
    /// The axis the ground moves along for a space frame.
    pub space_axis: SpaceDirection,
    /// The mode drawn in the Seismic view of a space frame; none shows the combined peak.
    pub space_quake_mode: Option<usize>,
    /// The diagram shown over a space frame.
    pub space_view: SpaceView,
    /// Where the 3D view looks from.
    pub camera: Camera,
    /// The last plane model the text read as, kept when it does not solve (a structure being
    /// drawn is a mechanism until the last support goes in), so the drawing can go on.
    pub draft: Option<Model>,
    /// The same for a space frame: the last one the text read as, solved or not.
    pub space_draft: Option<SpaceModel>,
    /// What the drawing's editing tools are doing.
    pub editor: crate::structures_edit::Editor,
    /// The numbers of the "Build a structure" section.
    pub builder: crate::structures_gen::Builder,
    /// The module shows its list of studies, not a study.
    pub start: bool,
    /// The step of the work on show.
    pub stage: Stage,
    /// How the model is being made.
    pub making: Making,
    /// Whether the diagram stays on show while the structure is drawn.
    pub live: bool,
    /// The member whose results are read, from 0; the hardest worked when none was picked.
    pub picked: Option<usize>,
}

/// The ways of making a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Making {
    /// Drawn with the tools.
    #[default]
    Drawing,
    /// Written out from its dimensions and loads.
    Dimensions,
    /// Typed, or read from a file.
    Text,
}

impl Making {
    /// Every way, in the order of the switch.
    pub const ALL: [Making; 3] = [Making::Drawing, Making::Dimensions, Making::Text];

    /// The English name on the switch.
    pub fn title(self) -> &'static str {
        match self {
            Making::Drawing => "Drawing",
            Making::Dimensions => "Dimensions",
            Making::Text => "Text",
        }
    }

    /// What tells it from the others.
    pub fn id(self) -> &'static str {
        match self {
            Making::Drawing => "drawing",
            Making::Dimensions => "dimensions",
            Making::Text => "text",
        }
    }
}

/// How many modes the page asks for.
pub const MODES_SHOWN: usize = 8;

impl Structures {
    /// The page on an example.
    pub fn new(example: &str) -> Self {
        let first = examples::find(example)
            .or_else(|| examples::find_space(example))
            .or_else(|| examples::ALL.first());
        // `built-<kind>` starts from what the builder writes with its defaults (screenshots).
        let built_kind = example.strip_prefix("built-").and_then(|k| match k {
            "beam" => Some(crate::structures_gen::Kind::Beam),
            "frame" => Some(crate::structures_gen::Kind::Frame),
            "truss" => Some(crate::structures_gen::Kind::Truss),
            "space" => Some(crate::structures_gen::Kind::SpaceFrame),
            _ => None,
        });
        let built = built_kind.and_then(|kind| {
            let b = crate::structures_gen::Builder {
                kind,
                ..Default::default()
            };
            b.generator().text().ok()
        });
        let mut page = Self {
            text: built
                .or_else(|| first.map(|e| e.text.to_owned()))
                .unwrap_or_default(),
            file: String::new(),
            view: View::default(),
            outcome: Outcome::Failed(String::new()),
            notice: None,
            modal: None,
            buckling: None,
            buckling_mode: 0,
            second_order: false,
            amplification: None,
            mode: 0,
            swing: crate::player::Player::swinging(),
            setup: None,
            response: None,
            response_node: None,
            start: false,
            stage: Stage::Results,
            making: Making::default(),
            live: false,
            picked: None,
            playback: {
                let mut run = crate::player::Player::cycling();
                run.playing = true;
                run
            },
            quake_setup: crate::seismic::Setup::default(),
            quake: None,
            quake_mode: None,
            shake: crate::player::Player::swinging(),
            space_modal: None,
            space_mode: 0,
            space_quake: None,
            space_axis: SpaceDirection::default(),
            space_quake_mode: None,
            space_view: SpaceView::default(),
            camera: Camera::iso(),
            draft: None,
            space_draft: None,
            editor: crate::structures_edit::Editor::default(),
            builder: crate::structures_gen::Builder::default(),
        };
        if let Some(kind) = built_kind {
            page.builder.kind = kind;
        }
        page.edited();
        page
    }

    /// Replaces the text with an example's.
    pub fn load_example(&mut self, id: &str) {
        self.start = false;
        if let Some(e) = examples::find(id).or_else(|| examples::find_space(id)) {
            self.text = e.text.to_owned();
            self.notice = None;
            self.camera = Camera::iso();
            self.editor = crate::structures_edit::Editor::default();
            self.edited();
        }
    }

    /// Starts from a text of the engineer's own making rather than from an example.
    pub fn load_text(&mut self, text: String) {
        self.start = false;
        self.text = text;
        self.file.clear();
        self.notice = None;
        self.camera = Camera::iso();
        self.editor = crate::structures_edit::Editor::default();
        self.edited();
    }

    /// A blank model, plane or space, with the drawing tools on.
    pub fn new_blank(&mut self, space: bool) {
        self.start = false;
        self.load_text(
            if space {
                crate::structures_gen::BLANK_SPACE
            } else {
                crate::structures_gen::BLANK_PLANE
            }
            .to_owned(),
        );
        self.editor.on = true;
        self.stage = Stage::Geometry;
        self.making = Making::Drawing;
    }

    /// Writes the structure the builder describes into the model, or says why it cannot.
    pub fn build(&mut self) {
        match self.builder.generator().text() {
            Ok(text) => {
                self.load_text(text);
                self.stage = Stage::Geometry;
            }
            Err(e) => self.notice = Some(e.to_string()),
        }
    }

    /// The text changed: read it again, and solve it if it is small.
    pub fn edited(&mut self) {
        self.picked = None;
        self.modal = None;
        self.buckling = None;
        self.setup = None;
        self.response = None;
        self.response_node = None;
        self.quake = None;
        self.space_modal = None;
        self.space_quake = None;
        if is_space(&self.text) {
            self.draft = None;
            match parse_space(&self.text) {
                Ok(model) => {
                    self.space_draft = Some(model.clone());
                    self.settle_space(model);
                }
                Err(e) => self.outcome = Outcome::Failed(e.to_string()),
            }
            return;
        }
        self.space_draft = None;
        match text::parse(&self.text) {
            Ok(model) => {
                self.draft = Some(model.clone());
                self.settle(model);
            }
            Err(e) => self.outcome = Outcome::Failed(e.to_string()),
        }
    }

    /// Solves a space frame, or leaves it waiting when it is large.
    pub fn settle_space(&mut self, model: SpaceModel) {
        self.outcome = if model.nodes.len() > AUTO_SOLVE_NODES {
            Outcome::SpaceWaiting(Box::new(model))
        } else {
            match solve_space(&model) {
                Ok(solution) => Outcome::Space(Box::new((model, solution))),
                Err(e) => Outcome::Failed(e.to_string()),
            }
        };
    }

    /// Solves a plane model, or leaves it waiting when it is large.
    pub fn settle(&mut self, model: Model) {
        self.outcome = if model.nodes.len() > AUTO_SOLVE_NODES {
            Outcome::Waiting(Box::new(model))
        } else {
            match self.solve_plane(&model) {
                Ok(solution) => Outcome::Solved(Box::new((model, solution))),
                Err(e) => Outcome::Failed(e),
            }
        };
    }

    /// Solves a plane model: on its deformed shape when the second-order switch is on, which
    /// also records how much that moves it.
    fn solve_plane(&mut self, model: &Model) -> Result<Solution, String> {
        self.amplification = None;
        if self.second_order {
            let r = vortia_struct::second_order(model).map_err(|e| e.to_string())?;
            self.amplification = Some(r.amplification);
            return Ok(r.solution);
        }
        solve(model).map_err(|e| e.to_string())
    }

    /// Turns the second-order solution on or off and solves the model again.
    pub fn set_second_order(&mut self, on: bool) {
        if self.second_order != on {
            self.second_order = on;
            self.edited();
        }
    }

    /// Solves a model that was waiting.
    pub fn solve_now(&mut self) {
        self.modal = None;
        self.buckling = None;
        self.setup = None;
        self.response = None;
        self.quake = None;
        self.space_modal = None;
        self.space_quake = None;
        match &self.outcome {
            Outcome::Waiting(model) => {
                let model = (**model).clone();
                self.outcome = match self.solve_plane(&model) {
                    Ok(solution) => Outcome::Solved(Box::new((model, solution))),
                    Err(e) => Outcome::Failed(e),
                };
            }
            Outcome::SpaceWaiting(model) => {
                self.outcome = match solve_space(model) {
                    Ok(solution) => Outcome::Space(Box::new(((**model).clone(), solution))),
                    Err(e) => Outcome::Failed(e.to_string()),
                };
            }
            _ => {}
        }
    }

    /// Finds the natural modes of the solved model once, and keeps them until it changes.
    pub fn ensure_modes(&mut self) {
        if self.modal.is_some() {
            return;
        }
        let Outcome::Solved(both) = &self.outcome else {
            return;
        };
        self.modal = Some(modal(&both.0, MODES_SHOWN).map_err(|e| e.to_string()));
        if let Some(Ok(found)) = &self.modal {
            self.mode = self.mode.min(found.modes.len().saturating_sub(1));
        }
    }

    /// Finds the buckling load factors of the solved model once, and keeps them until it changes.
    pub fn ensure_buckling(&mut self) {
        if self.buckling.is_some() {
            return;
        }
        let Outcome::Solved(both) = &self.outcome else {
            return;
        };
        self.buckling =
            Some(vortia_struct::buckling(&both.0, MODES_SHOWN).map_err(|e| e.to_string()));
        if let Some(Ok(found)) = &self.buckling {
            self.buckling_mode = self.buckling_mode.min(found.modes.len().saturating_sub(1));
        }
    }

    /// Finds the response in time once, and keeps it until the choices or the model change.
    /// Taking the response out (`self.response = None`) asks for it again.
    pub fn ensure_response(&mut self) {
        self.ensure_modes();
        let Some(Ok(found)) = &self.modal else {
            return;
        };
        if self.setup.is_none() {
            self.setup = Some(crate::response::Setup::seeded(found));
        }
        if self.response.is_some() {
            return;
        }
        let (Outcome::Solved(both), Some(setup)) = (&self.outcome, &self.setup) else {
            return;
        };
        let result = vortia_struct::respond(&both.0, &both.1, &setup.excitation());
        if let Ok(d) = &result {
            self.response_node.get_or_insert(d.peak.0);
            self.playback.clamp(d.times.len());
        }
        self.response = Some(result.map_err(|e| e.to_string()));
    }

    /// Finds the peak response to the ground motion once, and keeps it until the choices or the
    /// model change. Taking it out (`self.quake = None`) asks for it again.
    pub fn ensure_quake(&mut self) {
        if self.quake.is_some() {
            return;
        }
        let Outcome::Solved(both) = &self.outcome else {
            return;
        };
        let setup = &self.quake_setup;
        let result = vortia_struct::spectral::analyse(
            &both.0,
            &setup.spectrum(),
            setup.direction,
            setup.combination(),
            crate::seismic::MODES,
        );
        if let Ok(found) = &result {
            self.quake_mode = self.quake_mode.filter(|m| *m < found.modes.len());
        }
        self.quake = Some(result.map_err(|e| e.to_string()));
    }

    /// Finds the natural modes of the solved space frame once, and keeps them until it changes.
    pub fn ensure_space_modes(&mut self) {
        if self.space_modal.is_some() {
            return;
        }
        let Outcome::Space(both) = &self.outcome else {
            return;
        };
        self.space_modal = Some(space_modal(&both.0, MODES_SHOWN).map_err(|e| e.to_string()));
        if let Some(Ok(found)) = &self.space_modal {
            self.space_mode = self.space_mode.min(found.modes.len().saturating_sub(1));
        }
    }

    /// Finds the peak response of the solved space frame to the ground motion once, and keeps it
    /// until the choices or the model change. Taking it out (`self.space_quake = None`) asks for
    /// it again.
    pub fn ensure_space_quake(&mut self) {
        if self.space_quake.is_some() {
            return;
        }
        let Outcome::Space(both) = &self.outcome else {
            return;
        };
        let setup = &self.quake_setup;
        let result = space_seismic(
            &both.0,
            &setup.spectrum(),
            self.space_axis,
            setup.combination(),
            crate::seismic::MODES,
        );
        if let Ok(found) = &result {
            self.space_quake_mode = self.space_quake_mode.filter(|m| *m < found.modes.len());
        }
        self.space_quake = Some(result.map_err(|e| e.to_string()));
    }

    /// The solved model and its solution.
    pub fn solved(&self) -> Option<(&Model, &Solution)> {
        match &self.outcome {
            Outcome::Solved(both) => Some((&both.0, &both.1)),
            _ => None,
        }
    }

    /// The solved space frame and its solution.
    pub fn solved_space(&self) -> Option<(&SpaceModel, &SpaceSolution)> {
        match &self.outcome {
            Outcome::Space(both) => Some((&both.0, &both.1)),
            _ => None,
        }
    }

    /// Whether the text is a space frame, solved or not.
    pub fn is_space(&self) -> bool {
        matches!(self.outcome, Outcome::Space(_) | Outcome::SpaceWaiting(_)) || is_space(&self.text)
    }

    /// Reads a model file into the editor.
    pub fn open_file(&mut self, path: &Path) -> Result<(), FileError> {
        let shown = path.display().to_string();
        self.start = false;
        if let Some(format) = vortia_struct::exchange::Format::of(path) {
            self.text = vortia_struct::exchange::import_as_text(format, path)
                .map_err(|e| FileError::Foreign(shown.clone(), e.to_string()))?;
            // The deck stays where it is: saving goes to a model file of the same name.
            self.file = path.with_extension("vor").display().to_string();
            self.notice = None;
            self.edited();
            return Ok(());
        }
        let bytes =
            std::fs::read(path).map_err(|e| FileError::Unreadable(shown.clone(), e.to_string()))?;
        if bytes.len() > 4 << 20 {
            return Err(FileError::TooLarge(shown));
        }
        self.text = String::from_utf8(bytes).map_err(|_| FileError::NotText(shown))?;
        self.file = path.display().to_string();
        self.notice = None;
        self.edited();
        Ok(())
    }

    /// Writes the text to the file field's path.
    pub fn save_file(&mut self) -> Result<(), FileError> {
        let path = self.file.trim();
        if path.is_empty() {
            return Err(FileError::NoName);
        }
        let mut target = std::path::PathBuf::from(path);
        if target.extension().is_none() {
            target.set_extension("vor");
        }
        let contents = match vortia_struct::exchange::Format::of(&target) {
            Some(format) => {
                let foreign = |e: vortia_struct::Error| {
                    FileError::Foreign(target.display().to_string(), e.to_string())
                };
                if is_space(&self.text) {
                    format
                        .write_space(&parse_space(&self.text).map_err(foreign)?)
                        .map_err(foreign)?
                } else {
                    let model = vortia_struct::text::parse(&self.text).map_err(foreign)?;
                    format.write(&model).map_err(foreign)?
                }
            }
            None => self.text.clone(),
        };
        std::fs::write(&target, contents)
            .map_err(|e| FileError::Unwritable(target.display().to_string(), e.to_string()))?;
        self.file = target.display().to_string();
        Ok(())
    }
}

/// Why a model file could not be read or written. The page words it in the person's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// The file could not be read: its path and the system's reason.
    Unreadable(String, String),
    /// The file is too big to be a structure.
    TooLarge(String),
    /// The file is not text.
    NotText(String),
    /// No path was given to save to.
    NoName,
    /// The file could not be written: its path and the system's reason.
    Unwritable(String, String),
    /// A Nastran or Abaqus deck the engine refused: its path and what it said.
    Foreign(String, String),
}

// --- geometry --------------------------------------------------------------------------------

/// A point in the model's plane (metres, y up).
pub type Pt = [f64; 2];

/// How a node is held, for its symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// All three movements held.
    Fixed,
    /// Both translations held.
    Pin,
    /// Only the vertical translation held.
    RollerY,
    /// Only the horizontal translation held.
    RollerX,
    /// Only the rotation held.
    Guide,
    /// The vertical translation and the rotation held: a clamp that slides along x.
    SlideH,
    /// The horizontal translation and the rotation held: a clamp that slides along y.
    SlideV,
    /// A spring in some direction.
    Spring,
}

/// The symbol of a support.
pub fn glyph(support: &vortia_struct::Support) -> Glyph {
    let [x, y, r] = support.fixed;
    if support.spring.iter().any(|k| *k > 0.0) && !(x || y || r) {
        return Glyph::Spring;
    }
    match (x, y, r) {
        (true, true, true) => Glyph::Fixed,
        (true, true, false) => Glyph::Pin,
        (false, true, false) => Glyph::RollerY,
        (true, false, false) => Glyph::RollerX,
        (false, false, true) => Glyph::Guide,
        (true, false, true) => Glyph::SlideV,
        (false, true, true) => Glyph::SlideH,
        (false, false, false) => Glyph::Spring,
    }
}

/// The unit vectors along a member and to its left.
pub fn axes(angle: f64) -> (Pt, Pt) {
    let (s, c) = angle.sin_cos();
    ([c, s], [-s, c])
}

/// The drawing's reach: the larger side of the structure, never zero.
pub fn extent(model: &Model) -> f64 {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for n in &model.nodes {
        lo = [lo[0].min(n.x), lo[1].min(n.y)];
        hi = [hi[0].max(n.x), hi[1].max(n.y)];
    }
    let w = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if w.is_finite() && w > 0.0 { w } else { 1.0 }
}

/// The drawn height of the largest diagram, as a share of [`extent`].
const DIAGRAM_SHARE: f64 = 0.16;
/// The same for the deformed shape's largest movement.
const DEFORMED_SHARE: f64 = 0.10;

/// The value of a view's diagram at the station `i` of a member.
fn value_at(view: View, result: &vortia_struct::MemberResult, i: usize) -> f64 {
    let d = &result.diagram;
    match view {
        View::Axial => d.n.get(i).copied().unwrap_or(0.0),
        View::Shear => d.v.get(i).copied().unwrap_or(0.0),
        View::Moment => d.m.get(i).copied().unwrap_or(0.0),
        View::Deflection => d.defl.get(i).copied().unwrap_or(0.0),
        View::Loads | View::Modes | View::Buckling | View::Response | View::Seismic => 0.0,
    }
}

/// The largest absolute value of a view over every member, in the engine's units.
pub fn largest(view: View, solution: &Solution) -> f64 {
    let mut best = 0.0_f64;
    for r in &solution.members {
        for i in 0..r.diagram.x.len() {
            best = best.max(value_at(view, r, i).abs());
        }
        if view == View::Deflection {
            best = best
                .max(r.end_displacements[0].abs())
                .max(r.end_displacements[3].abs());
        }
    }
    best
}

/// World units per unit of the view's value, so the largest diagram is [`DIAGRAM_SHARE`] of the
/// structure (deformed shapes use [`DEFORMED_SHARE`]). Zero when the diagram is flat.
pub fn scale(view: View, model: &Model, solution: &Solution) -> f64 {
    let big = largest(view, solution);
    if !(big.is_finite() && big > 1e-30) {
        return 0.0;
    }
    let share = if view == View::Deflection {
        DEFORMED_SHARE
    } else {
        DIAGRAM_SHARE
    };
    extent(model) * share / big
}

/// The points of a member's diagram in the model's plane: the member line pushed sideways by the
/// value. Moments are drawn on the tension side, the others on the positive local-y side.
/// A deflection is the member's own shape, moved by its axial and transverse displacement.
pub fn diagram_points(
    model: &Model,
    solution: &Solution,
    member: usize,
    view: View,
    k: f64,
) -> Vec<Pt> {
    let (Some(m), Some(r)) = (model.members.get(member), solution.members.get(member)) else {
        return Vec::new();
    };
    let Some(a) = model.nodes.get(m.start) else {
        return Vec::new();
    };
    let (ex, ey) = axes(r.angle);
    let length = r.length;
    let u1 = r.end_displacements[0];
    let u2 = r.end_displacements[3];
    (0..r.diagram.x.len())
        .map(|i| {
            let s = r.diagram.x.get(i).copied().unwrap_or(0.0);
            let value = value_at(view, r, i);
            let (along, side) = match view {
                View::Deflection => {
                    let t = if length > 0.0 { s / length } else { 0.0 };
                    (s + (u1 + (u2 - u1) * t) * k, value * k)
                }
                View::Moment => (s, -value * k),
                _ => (s, value * k),
            };
            [
                a.x + ex[0] * along + ey[0] * side,
                a.y + ex[1] * along + ey[1] * side,
            ]
        })
        .collect()
}

/// The movement of the biggest translation of a drawn mode, as a share of [`extent`].
const MODE_SHARE: f64 = 0.10;

/// The size, in metres, of the biggest movement of a drawn mode.
pub fn mode_amplitude(model: &Model) -> f64 {
    extent(model) * MODE_SHARE
}

/// A member in a natural mode: its line moved by `amplitude` metres times the mode's shape, with
/// the transverse movement between the ends following the Hermite shape of the beam element
/// (a truss bar stays straight). `amplitude` carries the sign of the swing.
pub fn mode_curve(
    model: &Model,
    shape: &[[f64; 3]],
    member: usize,
    amplitude: f64,
    points: usize,
) -> Vec<Pt> {
    let Some(m) = model.members.get(member) else {
        return Vec::new();
    };
    let (Some(a), Some(b)) = (model.nodes.get(m.start), model.nodes.get(m.end)) else {
        return Vec::new();
    };
    let (Some(da), Some(db)) = (shape.get(m.start), shape.get(m.end)) else {
        return Vec::new();
    };
    let length = (b.x - a.x).hypot(b.y - a.y);
    if length <= 0.0 {
        return Vec::new();
    }
    let (ex, ey) = axes((b.y - a.y).atan2(b.x - a.x));
    let local = |d: &[f64; 3]| {
        let (dx, dy) = (d[0] * amplitude, d[1] * amplitude);
        (
            dx * ex[0] + dy * ex[1],
            dx * ey[0] + dy * ey[1],
            d[2] * amplitude,
        )
    };
    let (u1, v1, t1) = local(da);
    let (u2, v2, t2) = local(db);
    let bar = m.kind == vortia_struct::Kind::Truss;
    let steps = points.clamp(2, 400);
    (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let s = length * t;
            let along = s + u1 + (u2 - u1) * t;
            let side = if bar {
                v1 + (v2 - v1) * t
            } else {
                let n = vortia_struct::element::shape(length, s);
                n[0] * v1 + n[1] * t1 + n[2] * v2 + n[3] * t2
            };
            [
                a.x + ex[0] * along + ey[0] * side,
                a.y + ex[1] * along + ey[1] * side,
            ]
        })
        .collect()
}

/// What the diagrams say at a point of a member.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    /// Index of the member.
    pub member: usize,
    /// Distance from its start (m).
    pub at: f64,
    /// Axial force (N).
    pub n: f64,
    /// Shear force (N).
    pub v: f64,
    /// Bending moment (N·m).
    pub m: f64,
    /// Deflection (m).
    pub defl: f64,
}

/// The member nearest to `point` within `reach` (metres), read where the point projects on it.
pub fn probe(model: &Model, solution: &Solution, point: Pt, reach: f64) -> Option<Probe> {
    let mut best: Option<(f64, usize, f64)> = None;
    for (i, (m, r)) in model.members.iter().zip(&solution.members).enumerate() {
        let a = model.nodes.get(m.start)?;
        let (ex, _) = axes(r.angle);
        let d = [point[0] - a.x, point[1] - a.y];
        let s = (d[0] * ex[0] + d[1] * ex[1]).clamp(0.0, r.length);
        let off = (d[0] - ex[0] * s).hypot(d[1] - ex[1] * s);
        if off <= reach && best.is_none_or(|(o, _, _)| off < o) {
            best = Some((off, i, s));
        }
    }
    let (_, member, at) = best?;
    let r = solution.members.get(member)?;
    let d = &r.diagram;
    // The station at or just after `at`, and the interpolation with the one before it.
    let j =
        d.x.partition_point(|x| *x < at)
            .min(d.x.len().saturating_sub(1));
    let i = j.saturating_sub(1);
    let (x0, x1) = (d.x.get(i).copied()?, d.x.get(j).copied()?);
    let t = if x1 > x0 {
        ((at - x0) / (x1 - x0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let lerp = |v: &[f64]| {
        let (p, q) = (
            v.get(i).copied().unwrap_or(0.0),
            v.get(j).copied().unwrap_or(0.0),
        );
        p + (q - p) * t
    };
    Some(Probe {
        member,
        at,
        n: lerp(&d.n),
        v: lerp(&d.v),
        m: lerp(&d.m),
        defl: lerp(&d.defl),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(id: &str) -> Structures {
        Structures::new(id)
    }

    #[test]
    fn every_example_solves_on_the_page() {
        for e in examples::ALL {
            let p = page(e.id);
            assert!(
                p.solved().is_some(),
                "{}: {}",
                e.id,
                match &p.outcome {
                    Outcome::Failed(m) => m.clone(),
                    _ => String::new(),
                }
            );
        }
    }

    #[test]
    fn a_text_that_is_not_a_structure_says_why_and_a_fix_solves_again() {
        let mut p = page("simple");
        p.text.push_str("support Z fixed\n");
        p.edited();
        let Outcome::Failed(why) = &p.outcome else {
            panic!("a support on no node is refused")
        };
        assert!(why.contains('Z'), "{why}");
        p.load_example("simple");
        assert!(p.solved().is_some());
        // A structure that can move is reported as one, not solved to nonsense.
        p.text =
            "material S275\nsection IPE200\nnode A 0 0\nnode B 4 0\nmember AB A B\nsupport A pin\n"
                .into();
        p.edited();
        assert!(matches!(&p.outcome, Outcome::Failed(m) if !m.is_empty()));
    }

    #[test]
    fn the_moment_diagram_of_a_simple_beam_sags_below_it() {
        let p = page("simple");
        let (model, sol) = p.solved().unwrap();
        let k = scale(View::Moment, model, sol);
        assert!(k > 0.0);
        let pts = diagram_points(model, sol, 0, View::Moment, k);
        let mid = pts.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        // 16 % of the 6 m span, below the beam.
        assert!((mid + 6.0 * DIAGRAM_SHARE).abs() < 1e-3, "{mid}");
        // The ends sit on the supports.
        assert!(pts.first().unwrap()[1].abs() < 1e-9 && pts.last().unwrap()[1].abs() < 1e-9);
    }

    #[test]
    fn the_deformed_shape_of_a_cantilever_hangs_at_the_tip() {
        let p = page("cantilever");
        let (model, sol) = p.solved().unwrap();
        let k = scale(View::Deflection, model, sol);
        let pts = diagram_points(model, sol, 0, View::Deflection, k);
        let tip = pts.last().unwrap();
        assert!(tip[1] < 0.0, "a downward load moves the tip down: {tip:?}");
        assert!(
            (pts[0][0]).abs() < 1e-12 && pts[0][1].abs() < 1e-12,
            "the fixed end stays"
        );
    }

    #[test]
    fn a_flat_diagram_has_no_scale_and_draws_flat() {
        let mut p = page("simple");
        p.text = p
            .text
            .replace("load member AB udl w=-20\n", "load node B fx=0\n");
        p.edited();
        let (model, sol) = p.solved().unwrap();
        assert_eq!(scale(View::Moment, model, sol), 0.0);
        assert!(
            diagram_points(model, sol, 0, View::Moment, 0.0)
                .iter()
                .all(|p| p[1].abs() < 1e-12)
        );
    }

    #[test]
    fn the_probe_reads_the_diagrams_where_the_pointer_is() {
        let p = page("simple");
        let (model, sol) = p.solved().unwrap();
        let hit = probe(model, sol, [3.0, 0.1], 0.3).unwrap();
        assert!((hit.at - 3.0).abs() < 1e-9);
        assert!((hit.m - 90e3).abs() < 1e-3 * 90e3, "{}", hit.m);
        assert!(
            hit.v.abs() < 1e3,
            "the shear passes through zero at midspan: {}",
            hit.v
        );
        assert!(probe(model, sol, [3.0, 2.0], 0.3).is_none());
        let end = probe(model, sol, [-1.0, 0.0], 2.0).unwrap();
        assert_eq!(end.at, 0.0);
    }

    #[test]
    fn supports_get_the_symbol_of_how_they_hold() {
        let p = page("portal");
        let (model, _) = p.solved().unwrap();
        let kinds: Vec<_> = model.supports.iter().map(glyph).collect();
        assert_eq!(kinds, vec![Glyph::Fixed, Glyph::Pin]);
        let beam = page("simple");
        let (m, _) = beam.solved().unwrap();
        assert_eq!(
            m.supports.iter().map(glyph).collect::<Vec<_>>(),
            vec![Glyph::Pin, Glyph::RollerY]
        );
    }

    #[test]
    fn a_large_model_waits_to_be_solved() {
        let mut p = page("simple");
        let mut text = String::from("material S275\nsection IPE200\n");
        for i in 0..=AUTO_SOLVE_NODES {
            text.push_str(&format!("node N{i} {i} 0\n"));
        }
        for i in 0..AUTO_SOLVE_NODES {
            text.push_str(&format!("member M{i} N{i} N{} \n", i + 1));
        }
        text.push_str("support N0 pin\nsupport N100 roller\nload member M0 udl w=-1\n");
        p.text = text;
        p.edited();
        assert!(matches!(p.outcome, Outcome::Waiting(_)));
        p.solve_now();
        assert!(p.solved().is_some());
    }

    #[test]
    fn every_space_example_solves_on_the_page_and_is_taken_for_one() {
        for e in examples::SPACE {
            let p = page(e.id);
            assert!(p.is_space(), "{}", e.id);
            assert!(p.solved_space().is_some(), "{}", e.id);
            assert!(p.solved().is_none(), "{}", e.id);
        }
        // A plane example is not one.
        let p = page("simple");
        assert!(!p.is_space());
        assert!(p.solved().is_some() && p.solved_space().is_none());
    }

    #[test]
    fn a_space_frame_finds_its_modes_and_its_quake_once_and_forgets_them_when_it_changes() {
        let mut p = page("tower");
        assert!(p.space_modal.is_none() && p.space_quake.is_none());
        p.ensure_space_modes();
        let Some(Ok(found)) = &p.space_modal else {
            panic!("the tower has modes: {:?}", p.space_modal);
        };
        assert!(!found.modes.is_empty());
        assert!(found.modes[0].frequency > 0.0);
        p.ensure_space_quake();
        let Some(Ok(quake)) = &p.space_quake else {
            panic!("the tower has a seismic response: {:?}", p.space_quake);
        };
        assert!(quake.base_shear > 0.0);
        // Another axis is another answer, asked for by taking the old one out.
        p.space_axis = SpaceDirection::Z;
        p.space_quake = None;
        p.ensure_space_quake();
        let Some(Ok(along_z)) = &p.space_quake else {
            panic!("along Z: {:?}", p.space_quake);
        };
        assert!(along_z.base_shear > 0.0);
        // A change of the text forgets both, and a plane page never fills them.
        p.edited();
        assert!(p.space_modal.is_none() && p.space_quake.is_none());
        let mut plane = page("simple");
        plane.ensure_space_modes();
        plane.ensure_space_quake();
        assert!(plane.space_modal.is_none() && plane.space_quake.is_none());
    }

    #[test]
    fn the_column_buckles_once_and_the_second_order_switch_moves_it_more() {
        let mut p = page("column");
        let tip = |p: &Structures| p.solved().map(|(_, s)| s.displacements[4][0]);
        let first = tip(&p).unwrap_or(0.0);
        assert!(first > 0.0);
        assert!(p.buckling.is_none());
        p.ensure_buckling();
        let Some(Ok(found)) = &p.buckling else {
            panic!("the column has buckling modes: {:?}", p.buckling);
        };
        // A fixed-free HEA160 of 5 m under 120 kN: the Euler load is about 347 kN.
        assert!((found.modes[0].factor - 2.89).abs() < 0.02, "{found:?}");
        // Changing the model forgets it; the switch solves again on the deformed shape.
        p.set_second_order(true);
        assert!(p.buckling.is_none());
        let amplification = p.amplification.unwrap_or(0.0);
        let second = tip(&p).unwrap_or(0.0);
        assert!(
            amplification > 1.4 && amplification < 1.7,
            "{amplification}"
        );
        assert!(second > first * 1.4, "{second} against {first}");
        p.set_second_order(false);
        assert_eq!(p.amplification, None);
        assert!((tip(&p).unwrap_or(0.0) - first).abs() < 1e-12);
    }

    #[test]
    fn a_column_beyond_its_buckling_load_says_so_instead_of_drawing() {
        let mut p = page("column");
        p.text = p.text.replace("fy=-120", "fy=-400");
        p.set_second_order(true);
        let Outcome::Failed(why) = &p.outcome else {
            panic!("the load is beyond the Euler load");
        };
        assert!(why.contains("buckling"), "{why}");
    }

    #[test]
    fn loading_an_example_switches_between_plane_and_space_and_resets_the_camera() {
        let mut p = page("simple");
        p.camera.zoom = 5.0;
        p.load_example("frame3d");
        assert!(p.is_space());
        assert_eq!(p.camera, Camera::iso());
        p.load_example("simple");
        assert!(!p.is_space());
        assert!(p.solved().is_some());
    }

    #[test]
    fn a_space_text_that_is_not_a_structure_says_why() {
        let mut p = page("frame3d");
        p.text = "space\nnode A 0 0 0\n".into();
        p.edited();
        let Outcome::Failed(why) = &p.outcome else {
            panic!("expected a failure");
        };
        assert!(!why.is_empty());
        // Fixing it solves again.
        p.load_example("tripod");
        assert!(p.solved_space().is_some());
    }

    #[test]
    fn a_large_space_model_waits_to_be_solved() {
        let mut p = page("simple");
        let mut text = String::from("space\nmaterial S275\nsection IPE200\n");
        for i in 0..=AUTO_SOLVE_NODES {
            text.push_str(&format!("node N{i} {i} 0 0\n"));
        }
        for i in 0..AUTO_SOLVE_NODES {
            text.push_str(&format!("member M{i} N{i} N{}\n", i + 1));
        }
        text.push_str("support N0 fixed\nload node N100 fy=-1\n");
        p.text = text;
        p.edited();
        assert!(matches!(p.outcome, Outcome::SpaceWaiting(_)));
        assert!(p.is_space());
        p.solve_now();
        assert!(p.solved_space().is_some());
    }

    #[test]
    fn files_round_trip_and_hostile_ones_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = page("continuous");
        p.file = dir.path().join("beam").display().to_string();
        p.save_file().unwrap();
        assert!(p.file.ends_with("beam.vor"));
        let mut q = page("simple");
        q.open_file(Path::new(&p.file)).unwrap();
        assert_eq!(q.text, p.text);
        assert!(q.solved().is_some());
        let bad = dir.path().join("bin.vor");
        std::fs::write(&bad, [0xff, 0xfe, 0x00]).unwrap();
        assert!(q.open_file(&bad).is_err());
        assert!(q.open_file(&dir.path().join("missing.vor")).is_err());
        q.file.clear();
        assert!(q.save_file().is_err());
    }
}
