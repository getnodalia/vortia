// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing a structure with the pointer: the tools, what each click or drag does to the model,
//! and undo. The window only turns pointer events into [`Event`]s in world coordinates; every
//! decision lives here, where it can be tested without one.

use crate::structures::Structures;
use vortia_struct::edit::SupportKind;
use vortia_struct::{
    Kind, LoadKind, Model, Result as StructResult, SpaceModel, space_to_text, text,
};

/// The load a click puts on (kN, or kN/m on a member), until the person types another.
pub const DEFAULT_LOAD: f64 = 10.0;

/// The stiffness a spring support starts with (kN/m, or kN·m/rad).
pub const DEFAULT_SPRING: f64 = 10_000.0;

/// The most a load typed into the tool may be (kN or kN/m), either way.
pub const MAX_LOAD: f64 = 1.0e6;

/// How many edits undo remembers.
const HISTORY: usize = 100;

/// What the pointer does on the drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Drag a node to move it (in a space frame).
    #[default]
    Move,
    /// Click a node or a member to select it; drag a node to move it.
    Select,
    /// Click to put a node down.
    Node,
    /// Click a node, then the next one (or empty space for a new node) to draw members.
    Member,
    /// Click a node to give it the support chosen in the options.
    Support,
    /// Click near an end of a member to hinge it there, or to take the hinge off.
    Hinge,
    /// Click a node, or a member, to put the load typed in the options on it.
    Load,
    /// Click a node or a member to take it away.
    Erase,
}

impl Tool {
    /// The tools of a plane drawing, in the order of the palette.
    pub const PLANE: [Tool; 7] = [
        Tool::Select,
        Tool::Node,
        Tool::Member,
        Tool::Support,
        Tool::Hinge,
        Tool::Load,
        Tool::Erase,
    ];

    /// The tools of a space frame (it has no hinges to draw yet).
    pub const SPACE: [Tool; 6] = [
        Tool::Move,
        Tool::Node,
        Tool::Member,
        Tool::Support,
        Tool::Load,
        Tool::Erase,
    ];

    /// The English name shown on the button (translated where it is drawn).
    pub fn title(self) -> &'static str {
        match self {
            Tool::Move => "Move",
            Tool::Select => "Select",
            Tool::Node => "Node",
            Tool::Member => "Member",
            Tool::Support => "Support",
            Tool::Hinge => "Hinge",
            Tool::Load => "Load",
            Tool::Erase => "Erase",
        }
    }

    /// The name of its icon in the drafting set the Engineering suite shares.
    pub fn icon(self) -> &'static str {
        match self {
            Tool::Move => "move",
            Tool::Select => "select",
            Tool::Node => "point",
            Tool::Member => "line",
            Tool::Support => "support",
            Tool::Hinge => "hinge",
            Tool::Load => "load",
            Tool::Erase => "erase",
        }
    }

    /// One line on what the tool does, for the hint under the drawing.
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Move => "Drag a node to move it. Hold Shift to leave the grid.",
            Tool::Select => {
                "Click a node or a member to see and change it. Drag a node to move it. Hold Shift to leave the grid."
            }
            Tool::Node => "Click to put a node down.",
            Tool::Member => {
                "Click a node, then another node or empty space to draw a member. Esc to stop."
            }
            Tool::Support => {
                "Choose a support above, then click a node. The same one again takes it off."
            }
            Tool::Hinge => "Click a member near the end where the hinge goes. Again takes it off.",
            Tool::Load => "Click a node, or a member, to put the load above on it.",
            Tool::Erase => "Click a node or a member to remove it.",
        }
    }
}

impl Tool {
    /// The hint under a space frame's drawing: the plane one, except where 3D differs.
    pub fn space_hint(self) -> &'static str {
        match self {
            Tool::Move => "Drag a node across the floor. Ctrl lifts it, Shift leaves the grid.",
            Tool::Support => "Click a node to change its support: pin, fixed, none.",
            Tool::Load => "Click a node for a load in kN, or a member for one in kN/m.",
            other => other.hint(),
        }
    }
}

impl Tool {
    /// The hint for a plane drawing or a space frame's.
    pub fn hint_for(self, space: bool) -> &'static str {
        if space {
            self.space_hint()
        } else {
            self.hint()
        }
    }
}

/// What a click with the load tool puts on, and along which direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoadMode {
    /// Downwards: a force on a node, or across a member.
    #[default]
    Vertical,
    /// Along x on a node, or along a member.
    Horizontal,
    /// A moment, counter-clockwise when positive.
    Moment,
}

impl LoadMode {
    /// Every mode, in the order of the options.
    pub const ALL: [LoadMode; 3] = [LoadMode::Vertical, LoadMode::Horizontal, LoadMode::Moment];

    /// The English name for a button.
    pub fn title(self) -> &'static str {
        match self {
            LoadMode::Vertical => "Vertical",
            LoadMode::Horizontal => "Horizontal",
            LoadMode::Moment => "Moment",
        }
    }

    /// The unit of the value typed with it, on a node.
    pub fn unit(self) -> &'static str {
        match self {
            LoadMode::Moment => " kN·m",
            _ => " kN",
        }
    }
}

/// How a load goes on a member: over all of it, or at one point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Spread {
    /// Per metre over the whole member.
    #[default]
    Uniform,
    /// At the point that was clicked.
    Point,
}

impl Spread {
    /// The English name for a button.
    pub fn title(self) -> &'static str {
        match self {
            Spread::Uniform => "Along the member",
            Spread::Point => "At the click",
        }
    }
}

/// What is picked on a plane drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// A node, by index.
    Node(usize),
    /// A member, by index.
    Member(usize),
}

/// What the pointer did, in the structure's own coordinates (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// The button went down here.
    Press {
        /// Horizontal position.
        x: f64,
        /// Vertical position.
        y: f64,
    },
    /// The pointer moved with the button down.
    Drag {
        /// Horizontal position.
        x: f64,
        /// Vertical position.
        y: f64,
    },
    /// The button came up.
    Release,
    /// Escape: let go of whatever is half done.
    Cancel,
}

/// What the pointer did over a space frame. The window works out which node or member is under
/// it and where on the working plane it is; everything else is decided here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpaceEvent {
    /// The button went down (or a click was made, for the tools that act on a click).
    Press {
        /// Where a new node would go (m), snapped; none when the view cannot say.
        at: Option<[f64; 3]>,
        /// The node under the pointer.
        node: Option<usize>,
        /// The member under it, when no node is.
        member: Option<usize>,
    },
    /// The pointer moved with a node grabbed: where the node goes (m).
    Drag {
        /// The new position.
        at: [f64; 3],
    },
    /// The button came up.
    Release,
    /// Escape: let go of whatever is half done.
    Cancel,
}

/// The state of the editing tools.
#[derive(Debug, Clone)]
pub struct Editor {
    /// Whether the drawing edits at all (otherwise it only shows and probes).
    pub on: bool,
    /// The tool in hand.
    pub tool: Tool,
    /// The node the next member starts from.
    pub from: Option<usize>,
    /// The node being dragged.
    pub dragging: Option<usize>,
    /// The box the drawing was fitted to when a node was grabbed, so that it holds still.
    pub bounds: Option<[[f64; 2]; 2]>,
    /// The same for a 3D view: the middle and radius it was fitted to.
    pub frame: Option<([f64; 3], f64)>,
    /// What the load tool puts on: kN (or kN·m) on a node, kN/m on a member; downwards, to the
    /// right and counter-clockwise when positive.
    pub load: f64,
    /// Which way the load tool pushes.
    pub load_mode: LoadMode,
    /// Over all of a member, or at the click.
    pub spread: Spread,
    /// The support the support tool gives.
    pub support: SupportKind,
    /// Its springs, where it is a spring: kN/m, kN/m and kN·m/rad.
    pub spring: [f64; 3],
    /// What the member tool draws: a beam or a truss bar.
    pub bar: Kind,
    /// What is picked.
    pub selection: Option<Selection>,
    /// The pointer over the drawing, in the structure's coordinates (m).
    pub cursor: Option<[f64; 2]>,
    /// Whether nodes snap to the grid (Shift leaves it for as long as it is held).
    pub snap: bool,
    /// Whether the grid is drawn.
    pub grid: bool,
    /// The texts before each edit, newest last.
    history: Vec<String>,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            on: false,
            tool: Tool::default(),
            from: None,
            dragging: None,
            bounds: None,
            frame: None,
            load: DEFAULT_LOAD,
            load_mode: LoadMode::default(),
            spread: Spread::default(),
            support: SupportKind::default(),
            spring: [DEFAULT_SPRING; 3],
            bar: Kind::Frame,
            selection: None,
            cursor: None,
            snap: true,
            grid: true,
            history: Vec::new(),
        }
    }
}

impl Editor {
    /// The load a click puts on, as a force along the vertical axis (N or N/m, down is negative).
    /// None when the typed value is nothing, or not a number.
    fn click_load(&self) -> Option<f64> {
        self.typed().map(|v| -v)
    }

    /// What was typed for the load tool, in N (or N·m, or N/m), as typed: none when it is
    /// nothing or not a number.
    fn typed(&self) -> Option<f64> {
        (self.load.is_finite() && self.load != 0.0)
            .then(|| self.load.clamp(-MAX_LOAD, MAX_LOAD) * 1000.0)
    }

    /// The springs of a spring support in N/m, N/m and N·m/rad.
    fn spring_si(&self) -> [f64; 3] {
        self.spring.map(|k| {
            if k.is_finite() {
                k.max(0.0) * 1000.0
            } else {
                0.0
            }
        })
    }

    /// Whether there is something to undo.
    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }
}

/// Rounds a position to the grid, unless `step` is zero (no snapping).
pub fn snap(v: f64, step: f64) -> f64 {
    if step > 0.0 && step.is_finite() {
        (v / step).round() * step
    } else {
        v
    }
}

/// A grid step that fits the structure: a round number giving about twenty cells across it.
pub fn grid_step(extent: f64) -> f64 {
    let raw = (extent / 20.0).max(1e-3);
    let magnitude = 10f64.powf(raw.log10().floor());
    let unit = raw / magnitude;
    let nice = if unit < 1.5 {
        1.0
    } else if unit < 3.5 {
        2.5
    } else if unit < 7.5 {
        5.0
    } else {
        10.0
    };
    // 2.5 reads as 0.25, 2.5, 25 …: a quarter of the decade, which is what a drawing wants.
    nice * magnitude
}

impl Structures {
    /// Applies one pointer event with the tool in hand. `reach` is how close (m) the pointer must
    /// be to pick a node or a member, and `step` the grid to snap to (0 for none). Returns
    /// whether the model changed.
    pub fn edit_event(&mut self, event: Event, reach: f64, step: f64) -> bool {
        let Some(model) = self.draft.clone() else {
            return false;
        };
        match event {
            Event::Cancel => {
                self.editor.from = None;
                self.editor.dragging = None;
                false
            }
            Event::Release => {
                self.editor.dragging = None;
                false
            }
            Event::Drag { x, y } => match self.editor.dragging {
                Some(node) => {
                    self.mutate(model, |m| m.move_node(node, snap(x, step), snap(y, step)))
                }
                None => false,
            },
            Event::Press { x, y } => {
                let at = (snap(x, step), snap(y, step));
                let node = model.nearest_node(x, y, reach);
                match self.editor.tool {
                    Tool::Move | Tool::Select => {
                        self.editor.dragging = node;
                        if node.is_some() {
                            self.remember();
                        }
                        self.editor.selection = match node {
                            Some(n) => Some(Selection::Node(n)),
                            None => model.nearest_member(x, y, reach).map(Selection::Member),
                        };
                        false
                    }
                    Tool::Node => {
                        if node.is_some() {
                            return false;
                        }
                        self.remember();
                        self.mutate(model, |m| m.add_node(at.0, at.1).map(|_| ()))
                    }
                    Tool::Member => self.press_member(model, node, at),
                    Tool::Support => match node {
                        Some(n) => {
                            self.remember();
                            let (kind, spring) = (self.editor.support, self.editor.spring_si());
                            self.editor.selection = Some(Selection::Node(n));
                            self.mutate(model, |m| m.set_support(n, kind, spring).map(|_| ()))
                        }
                        None => false,
                    },
                    Tool::Hinge => match model.nearest_member(x, y, reach) {
                        Some(i) => {
                            let at_start = model.along(i, x, y).is_some_and(|t| t < 0.5);
                            self.editor.selection = Some(Selection::Member(i));
                            self.remember();
                            self.mutate(model, |m| m.toggle_hinge(i, at_start).map(|_| ()))
                        }
                        None => false,
                    },
                    Tool::Load => self.press_load(model, node, (x, y), reach, step),
                    Tool::Erase => {
                        self.editor.selection = None;
                        if let Some(n) = node {
                            self.editor.from = None;
                            self.remember();
                            self.mutate(model, |m| m.remove_node(n))
                        } else if let Some(i) = model.nearest_member(x, y, reach) {
                            self.remember();
                            self.mutate(model, |m| m.remove_member(i))
                        } else {
                            false
                        }
                    }
                }
            }
        }
    }

    /// A press with the load tool: what goes on depends on the direction and the spread chosen.
    fn press_load(
        &mut self,
        model: Model,
        node: Option<usize>,
        (x, y): (f64, f64),
        reach: f64,
        step: f64,
    ) -> bool {
        let Some(value) = self.editor.typed() else {
            return false;
        };
        let mode = self.editor.load_mode;
        if let Some(n) = node {
            // Down is negative, to the right and counter-clockwise are positive.
            let f = match mode {
                LoadMode::Vertical => [0.0, -value, 0.0],
                LoadMode::Horizontal => [value, 0.0, 0.0],
                LoadMode::Moment => [0.0, 0.0, value],
            };
            self.remember();
            self.editor.selection = Some(Selection::Node(n));
            return self.mutate(model, |m| m.add_node_load(n, f).map(|_| ()));
        }
        let Some(i) = model.nearest_member(x, y, reach) else {
            return false;
        };
        // How far along the member the click was, on the grid when there is one.
        let length = model.member_length(i).unwrap_or(0.0);
        let a = model
            .along(i, x, y)
            .map_or(0.0, |t| snap(t * length, step).clamp(0.0, length));
        let kind = match (mode, self.editor.spread) {
            (LoadMode::Vertical, Spread::Uniform) => LoadKind::Distributed {
                w1: -value,
                w2: -value,
                from: 0.0,
                to: length,
            },
            (LoadMode::Vertical, Spread::Point) => LoadKind::Point { p: -value, a },
            (LoadMode::Horizontal, Spread::Uniform) => LoadKind::AxialUniform { q: value },
            (LoadMode::Horizontal, Spread::Point) => LoadKind::AxialPoint { p: value, a },
            (LoadMode::Moment, _) => LoadKind::Moment { m: value, a },
        };
        self.remember();
        self.editor.selection = Some(Selection::Member(i));
        self.mutate(model, |m| m.add_member_load(i, kind))
    }

    /// A press with the member tool: pick the start, or finish a member and carry on from its end.
    fn press_member(&mut self, model: Model, node: Option<usize>, at: (f64, f64)) -> bool {
        let Some(from) = self.editor.from else {
            // The first press: start from a node, or from a new one where it landed.
            match node {
                Some(n) => self.editor.from = Some(n),
                None => {
                    self.remember();
                    let mut m = model;
                    match m.add_node(at.0, at.1) {
                        Ok(n) => {
                            self.editor.from = Some(n);
                            self.commit(m);
                            return true;
                        }
                        Err(e) => self.notice = Some(e.to_string()),
                    }
                }
            }
            return false;
        };
        self.remember();
        let mut m = model;
        let end = match node {
            Some(n) => Ok(n),
            None => m.add_node(at.0, at.1),
        };
        let bar = self.editor.bar;
        let done = end.and_then(|end| {
            let i = m.add_member(from, end)?;
            m.set_member_kind(i, bar)?;
            Ok(end)
        });
        match done {
            Ok(end) => {
                self.editor.from = Some(end);
                self.commit(m);
                true
            }
            Err(e) => {
                self.forget();
                self.notice = Some(e.to_string());
                false
            }
        }
    }

    /// Applies one pointer event over a space frame with the tool in hand. Returns whether the
    /// model changed.
    pub fn space_edit_event(&mut self, event: SpaceEvent) -> bool {
        let Some(model) = self.space_draft.clone() else {
            return false;
        };
        match event {
            SpaceEvent::Cancel => {
                self.editor.from = None;
                self.editor.dragging = None;
                false
            }
            SpaceEvent::Release => {
                self.editor.dragging = None;
                false
            }
            SpaceEvent::Drag { at } => match self.editor.dragging {
                Some(node) => self.mutate_space(model, |m| m.move_node(node, at)),
                None => false,
            },
            SpaceEvent::Press { at, node, member } => match self.editor.tool {
                Tool::Move | Tool::Select => {
                    self.editor.dragging = node;
                    if node.is_some() {
                        self.remember();
                    }
                    false
                }
                Tool::Node => match (node, at) {
                    (None, Some(at)) => {
                        self.remember();
                        self.mutate_space(model, |m| m.add_node(at).map(|_| ()))
                    }
                    _ => false,
                },
                Tool::Member => self.press_space_member(model, node, at),
                Tool::Support => match node {
                    Some(n) => {
                        self.remember();
                        self.mutate_space(model, |m| m.cycle_support(n).map(|_| ()))
                    }
                    None => false,
                },
                Tool::Load => {
                    let Some(load) = self.editor.click_load() else {
                        return false;
                    };
                    if let Some(n) = node {
                        self.remember();
                        self.mutate_space(model, |m| {
                            m.add_node_load(n, [0.0, load, 0.0, 0.0, 0.0, 0.0])
                                .map(|_| ())
                        })
                    } else if let Some(i) = member {
                        self.remember();
                        self.mutate_space(model, |m| m.add_uniform_load(i, load))
                    } else {
                        false
                    }
                }
                Tool::Hinge => false,
                Tool::Erase => {
                    if let Some(n) = node {
                        self.editor.from = None;
                        self.remember();
                        self.mutate_space(model, |m| m.remove_node(n))
                    } else if let Some(i) = member {
                        self.remember();
                        self.mutate_space(model, |m| m.remove_member(i))
                    } else {
                        false
                    }
                }
            },
        }
    }

    /// A press with the member tool over a space frame: pick the start, or finish a member and
    /// carry on from its end.
    fn press_space_member(
        &mut self,
        model: SpaceModel,
        node: Option<usize>,
        at: Option<[f64; 3]>,
    ) -> bool {
        let Some(from) = self.editor.from else {
            match (node, at) {
                (Some(n), _) => self.editor.from = Some(n),
                (None, Some(at)) => {
                    self.remember();
                    let mut m = model;
                    match m.add_node(at) {
                        Ok(n) => {
                            self.editor.from = Some(n);
                            self.commit_space(m);
                            return true;
                        }
                        Err(e) => {
                            self.forget();
                            self.notice = Some(e.to_string());
                        }
                    }
                }
                (None, None) => {}
            }
            return false;
        };
        self.remember();
        let mut m = model;
        let end = match (node, at) {
            (Some(n), _) => Ok(n),
            (None, Some(at)) => m.add_node(at),
            (None, None) => {
                self.forget();
                return false;
            }
        };
        match end.and_then(|end| m.add_member(from, end).map(|_| end)) {
            Ok(end) => {
                self.editor.from = Some(end);
                self.commit_space(m);
                true
            }
            Err(e) => {
                self.forget();
                self.notice = Some(e.to_string());
                false
            }
        }
    }

    /// Runs an edit on a space frame; on success writes it back and solves it again.
    fn mutate_space(
        &mut self,
        mut model: SpaceModel,
        edit: impl FnOnce(&mut SpaceModel) -> StructResult<()>,
    ) -> bool {
        match edit(&mut model) {
            Ok(()) => {
                self.commit_space(model);
                true
            }
            Err(e) => {
                self.notice = Some(e.to_string());
                false
            }
        }
    }

    /// Takes a space frame as the one on the page: its text, and what solving it gives.
    fn commit_space(&mut self, model: SpaceModel) {
        self.text = space_to_text(&model);
        self.notice = None;
        self.modal = None;
        self.space_modal = None;
        self.space_quake = None;
        self.space_draft = Some(model.clone());
        self.settle_space(model);
    }

    /// Runs an edit on the model; on success writes it back and solves it again.
    fn mutate(
        &mut self,
        mut model: Model,
        edit: impl FnOnce(&mut Model) -> StructResult<()>,
    ) -> bool {
        match edit(&mut model) {
            Ok(()) => {
                self.commit(model);
                true
            }
            Err(e) => {
                self.notice = Some(e.to_string());
                false
            }
        }
    }

    /// Takes a model as the one on the page: its text, and what solving it gives.
    fn commit(&mut self, model: Model) {
        self.text = text::to_text(&model);
        self.notice = None;
        self.modal = None;
        self.draft = Some(model.clone());
        self.settle(model);
    }

    /// Runs an edit the properties panel asks for on the plane model. `fresh` starts a new undo
    /// step; a drag across a field passes false after the first change so that it is one step.
    pub fn edit_draft(
        &mut self,
        fresh: bool,
        edit: impl FnOnce(&mut Model) -> StructResult<()>,
    ) -> bool {
        let Some(model) = self.draft.clone() else {
            return false;
        };
        if fresh {
            self.remember();
        }
        let done = self.mutate(model, edit);
        if !done {
            self.forget();
        }
        done
    }

    /// Starts an undo step for the field about to be changed.
    pub fn begin_edit(&mut self) {
        self.remember();
    }

    /// Keeps the text as it is now, for undo.
    fn remember(&mut self) {
        if self.editor.history.last() != Some(&self.text) {
            self.editor.history.push(self.text.clone());
            if self.editor.history.len() > HISTORY {
                self.editor.history.remove(0);
            }
        }
    }

    /// Drops the last remembered text: an edit that was refused changed nothing.
    fn forget(&mut self) {
        if self.editor.history.last() == Some(&self.text) {
            self.editor.history.pop();
        }
    }

    /// Goes back one edit.
    pub fn undo(&mut self) {
        if let Some(previous) = self.editor.history.pop() {
            self.text = previous;
            self.editor.from = None;
            self.editor.dragging = None;
            self.edited();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structures::Outcome;
    use vortia_struct::{LoadKind, edit::SupportKind};

    #[test]
    fn every_drawing_tool_has_an_icon_of_the_drafting_set() {
        for tool in Tool::PLANE.iter().chain(&Tool::SPACE) {
            let icon = nodalia_theme::icons::drafting::get(tool.icon());
            assert!(icon.is_some(), "{}", tool.title());
        }
    }

    fn page(id: &str) -> Structures {
        let mut s = Structures::new(id);
        s.editor.on = true;
        s
    }

    fn press(s: &mut Structures, x: f64, y: f64) -> bool {
        s.edit_event(Event::Press { x, y }, 0.3, 0.0)
    }

    #[test]
    fn the_grid_step_is_a_round_number_that_fits_the_structure() {
        assert_eq!(grid_step(20.0), 1.0);
        assert_eq!(grid_step(5.0), 0.25);
        assert_eq!(grid_step(100.0), 5.0);
        assert!(grid_step(0.0) > 0.0);
        assert_eq!(snap(1.26, 0.25), 1.25);
        assert_eq!(snap(1.26, 0.0), 1.26);
    }

    #[test]
    fn dragging_a_node_moves_it_solves_again_and_undo_puts_it_back() {
        let mut s = page("portal");
        let before = s.text.clone();
        let (nx, ny) = {
            let m = s.draft.as_ref().unwrap();
            (m.nodes[1].x, m.nodes[1].y)
        };
        assert!(!press(&mut s, nx, ny));
        assert_eq!(s.editor.dragging, Some(1));
        assert!(s.edit_event(Event::Drag { x: nx + 0.5, y: ny }, 0.3, 0.0));
        s.edit_event(Event::Release, 0.3, 0.0);
        assert_eq!(s.editor.dragging, None);
        let moved = s.draft.as_ref().unwrap().nodes[1].x;
        assert!((moved - (nx + 0.5)).abs() < 1e-9);
        assert!(
            matches!(s.outcome, Outcome::Solved(_)),
            "{:?}",
            match &s.outcome {
                Outcome::Failed(w) => w.clone(),
                _ => String::new(),
            }
        );
        assert!(s.editor.can_undo());
        s.undo();
        assert_eq!(s.text, before);
        assert!((s.draft.as_ref().unwrap().nodes[1].x - nx).abs() < 1e-9);
    }

    #[test]
    fn a_drag_to_an_awkward_spot_still_solves_and_reads_back() {
        // A load that spans a whole member must stay inside it through the text's nine decimals.
        let mut s = page("portal");
        let (nx, ny) = {
            let m = s.draft.as_ref().unwrap();
            (m.nodes[2].x, m.nodes[2].y)
        };
        press(&mut s, nx, ny);
        for k in 1..60 {
            let t = f64::from(k);
            let (x, y) = (nx - 0.013_7 * t + 1e-7 * t * t, ny + 0.031_3 * t + 3e-8 * t);
            s.edit_event(Event::Drag { x, y }, 0.3, 0.0);
            assert!(
                matches!(s.outcome, Outcome::Solved(_)),
                "{k}: {:?}",
                match &s.outcome {
                    Outcome::Failed(w) => w.clone(),
                    _ => String::new(),
                }
            );
            assert!(text::parse(&s.text).is_ok());
        }
    }

    #[test]
    fn a_whole_drag_is_one_undo_step() {
        let mut s = page("portal");
        let before = s.text.clone();
        let (nx, ny) = {
            let m = s.draft.as_ref().unwrap();
            (m.nodes[1].x, m.nodes[1].y)
        };
        press(&mut s, nx, ny);
        for k in 1..=5 {
            s.edit_event(
                Event::Drag {
                    x: nx + 0.1 * f64::from(k),
                    y: ny,
                },
                0.3,
                0.0,
            );
        }
        s.edit_event(Event::Release, 0.3, 0.0);
        s.undo();
        assert_eq!(s.text, before);
        assert!(!s.editor.can_undo());
    }

    #[test]
    fn a_structure_can_be_drawn_from_nothing_and_stays_on_screen_while_a_mechanism() {
        let mut s = page("simple");
        // Take everything away: no members is no structure, but the drawing stays.
        s.editor.tool = Tool::Erase;
        while let Some(m) = s.draft.as_ref().filter(|m| !m.nodes.is_empty()) {
            let (x, y) = (m.nodes[0].x, m.nodes[0].y);
            assert!(press(&mut s, x, y));
        }
        assert!(matches!(s.outcome, Outcome::Failed(_)));
        assert!(s.draft.is_some());
        // Draw two members with the member tool: click, click, click.
        s.editor.tool = Tool::Member;
        press(&mut s, 0.0, 0.0);
        press(&mut s, 4.0, 0.0);
        press(&mut s, 8.0, 0.0);
        assert_eq!(s.draft.as_ref().unwrap().members.len(), 2);
        assert!(matches!(s.outcome, Outcome::Failed(_)), "no supports yet");
        // Pin the left end, roll the right one, load the middle.
        s.editor.tool = Tool::Support;
        s.editor.support = SupportKind::Pin;
        press(&mut s, 0.0, 0.0);
        s.editor.support = SupportKind::RollerH;
        press(&mut s, 8.0, 0.0);
        s.editor.tool = Tool::Load;
        press(&mut s, 4.0, 0.0);
        assert!(matches!(s.outcome, Outcome::Solved(_)), "{:?}", s.notice);
        // The text on the page is the drawing, and reads back to it.
        let back = text::parse(&s.text).unwrap();
        assert_eq!(back.members.len(), 2);
    }

    #[test]
    fn the_member_tool_chains_and_refuses_what_makes_no_sense() {
        let mut s = page("simple");
        s.editor.tool = Tool::Member;
        let nodes = s.draft.as_ref().unwrap().nodes.len();
        press(&mut s, 50.0, 50.0);
        assert_eq!(s.editor.from, Some(nodes));
        // The same node twice is no member and says so, and the start stays.
        let history = s.editor.can_undo();
        assert!(!press(&mut s, 50.0, 50.0));
        assert!(s.notice.is_some());
        assert_eq!(s.editor.from, Some(nodes));
        let _ = history;
        s.edit_event(Event::Cancel, 0.3, 0.0);
        assert_eq!(s.editor.from, None);
    }

    #[test]
    fn a_click_on_a_member_loads_it_and_a_click_on_nothing_changes_nothing() {
        let mut s = page("simple");
        s.editor.tool = Tool::Load;
        let loads = s.draft.as_ref().unwrap().member_loads.len();
        let (a, b) = {
            let m = s.draft.as_ref().unwrap();
            (
                m.nodes[m.members[0].start].clone(),
                m.nodes[m.members[0].end].clone(),
            )
        };
        assert!(press(&mut s, (a.x + b.x) / 2.0, (a.y + b.y) / 2.0 + 0.05));
        assert_eq!(s.draft.as_ref().unwrap().member_loads.len(), loads + 1);
        let text = s.text.clone();
        assert!(!press(&mut s, 1e3, 1e3));
        assert_eq!(s.text, text);
    }

    #[test]
    fn space_frames_and_broken_text_are_not_edited() {
        let mut s = Structures::new("tower");
        s.editor.on = true;
        assert!(s.draft.is_none());
        assert!(!press(&mut s, 0.0, 0.0));
        let mut s = page("portal");
        s.text = "this is not a model".into();
        s.edited();
        // The last good drawing is still there to edit.
        assert!(s.draft.is_some());
    }

    fn space_page(id: &str) -> Structures {
        let mut s = Structures::new(id);
        s.editor.on = true;
        assert!(s.space_draft.is_some(), "{id}");
        s
    }

    fn space_press(s: &mut Structures, at: [f64; 3], node: Option<usize>) -> bool {
        s.space_edit_event(SpaceEvent::Press {
            at: Some(at),
            node,
            member: None,
        })
    }

    #[test]
    fn dragging_a_space_node_moves_it_solves_again_and_undo_puts_it_back() {
        let id = vortia_struct::examples::SPACE.first().map_or("", |e| e.id);
        let mut s = space_page(id);
        let before = s.text.clone();
        let start = s.space_draft.as_ref().unwrap().nodes[1].position();
        assert!(!space_press(&mut s, start, Some(1)));
        assert_eq!(s.editor.dragging, Some(1));
        let to = [start[0] + 0.5, start[1], start[2] + 0.25];
        assert!(s.space_edit_event(SpaceEvent::Drag { at: to }));
        s.space_edit_event(SpaceEvent::Release);
        assert_eq!(s.editor.dragging, None);
        assert_eq!(s.space_draft.as_ref().unwrap().nodes[1].position(), to);
        assert!(matches!(s.outcome, Outcome::Space(_)), "{:?}", s.notice);
        s.undo();
        assert_eq!(s.text, before);
        assert_eq!(s.space_draft.as_ref().unwrap().nodes[1].position(), start);
    }

    #[test]
    fn a_space_frame_can_be_drawn_from_nothing_and_stays_on_screen_while_a_mechanism() {
        let id = vortia_struct::examples::SPACE.first().map_or("", |e| e.id);
        let mut s = space_page(id);
        s.editor.tool = Tool::Erase;
        while let Some(m) = s.space_draft.as_ref().filter(|m| !m.nodes.is_empty()) {
            let at = m.nodes[0].position();
            assert!(space_press(&mut s, at, Some(0)));
        }
        assert!(matches!(s.outcome, Outcome::Failed(_)));
        assert!(s.space_draft.is_some());
        // Member tool: click, click, click, in the air and then on the same nodes.
        s.editor.tool = Tool::Member;
        space_press(&mut s, [0.0, 0.0, 0.0], None);
        space_press(&mut s, [0.0, 4.0, 0.0], None);
        space_press(&mut s, [5.0, 4.0, 2.0], None);
        assert_eq!(s.space_draft.as_ref().unwrap().members.len(), 2);
        assert!(matches!(s.outcome, Outcome::Failed(_)), "no supports yet");
        s.editor.tool = Tool::Support;
        space_press(&mut s, [0.0; 3], Some(0));
        space_press(&mut s, [0.0; 3], Some(0));
        s.editor.tool = Tool::Load;
        space_press(&mut s, [5.0, 4.0, 2.0], Some(2));
        assert!(matches!(s.outcome, Outcome::Space(_)), "{:?}", s.notice);
        let back = vortia_struct::parse_space(&s.text).unwrap();
        assert_eq!((back.nodes.len(), back.members.len()), (3, 2));
    }

    #[test]
    fn the_space_member_tool_refuses_what_makes_no_sense_and_a_wall_of_nothing_changes_nothing() {
        let id = vortia_struct::examples::SPACE.first().map_or("", |e| e.id);
        let mut s = space_page(id);
        s.editor.tool = Tool::Member;
        space_press(&mut s, [90.0, 0.0, 0.0], None);
        let from = s.editor.from;
        assert!(from.is_some());
        // The same spot again is a zero-length member: refused, and the start stays.
        assert!(!space_press(&mut s, [90.0, 0.0, 0.0], None));
        assert!(s.notice.is_some());
        assert_eq!(s.editor.from, from);
        // A press with no node and no spot (the view could not say) does nothing.
        let text = s.text.clone();
        assert!(!s.space_edit_event(SpaceEvent::Press {
            at: None,
            node: None,
            member: None
        }));
        assert_eq!(s.text, text);
        s.space_edit_event(SpaceEvent::Cancel);
        assert_eq!(s.editor.from, None);
        // Plane pages ignore space events, and space pages ignore plane ones.
        let mut p = page("portal");
        assert!(!p.space_edit_event(SpaceEvent::Release));
        assert!(!s.edit_event(Event::Press { x: 0.0, y: 0.0 }, 0.3, 0.0));
    }

    #[test]
    fn a_click_on_a_space_member_loads_it_with_ten_kilonewtons_down() {
        let id = vortia_struct::examples::SPACE.first().map_or("", |e| e.id);
        let mut s = space_page(id);
        s.editor.tool = Tool::Load;
        let loads = s.space_draft.as_ref().unwrap().member_loads.len();
        assert!(s.space_edit_event(SpaceEvent::Press {
            at: None,
            node: None,
            member: Some(0)
        }));
        let m = s.space_draft.as_ref().unwrap();
        assert_eq!(m.member_loads.len(), loads + 1);
        assert!(matches!(s.outcome, Outcome::Space(_)), "{:?}", s.notice);
    }

    #[test]
    fn the_load_tool_puts_on_what_was_typed_and_nothing_for_nothing() {
        let mut s = page("simple");
        s.editor.tool = Tool::Load;
        let node = s.draft.as_ref().unwrap().nodes[0].clone();
        let carried = |s: &Structures| {
            s.draft
                .as_ref()
                .unwrap()
                .node_loads
                .iter()
                .find(|l| l.node == 0)
                .map_or(0.0, |l| l.f[1])
        };
        let before = carried(&s);
        s.editor.load = 25.0;
        assert!(press(&mut s, node.x, node.y));
        assert_eq!(carried(&s), before - 25_000.0);
        // Zero and junk change nothing.
        let text = s.text.clone();
        for bad in [0.0, f64::NAN, f64::INFINITY] {
            s.editor.load = bad;
            assert!(!press(&mut s, node.x, node.y));
            assert_eq!(s.text, text);
        }
        // An absurd value is held to the limit rather than overflowing the model.
        s.editor.load = 1.0e300;
        assert!(press(&mut s, node.x, node.y));
        assert!(carried(&s).is_finite());
    }

    /// A page with a straight beam of two 4 m members, a pin at each end, and the editor on.
    fn beam_page() -> Structures {
        let mut s = page("simple");
        s.editor.tool = Tool::Erase;
        while let Some(m) = s.draft.as_ref().filter(|m| !m.nodes.is_empty()) {
            let (x, y) = (m.nodes[0].x, m.nodes[0].y);
            press(&mut s, x, y);
        }
        s.editor.tool = Tool::Member;
        for x in [0.0, 4.0, 8.0] {
            press(&mut s, x, 0.0);
        }
        s.edit_event(Event::Cancel, 0.3, 0.0);
        s
    }

    #[test]
    fn the_support_tool_gives_the_chosen_support_and_the_same_again_takes_it_off() {
        let mut s = beam_page();
        s.editor.tool = Tool::Support;
        for kind in SupportKind::ALL {
            s.editor.support = kind;
            assert!(press(&mut s, 0.0, 0.0));
            let held = s.draft.as_ref().unwrap().supports[0].fixed;
            assert_eq!(held, kind.held(), "{kind:?}");
            assert!(press(&mut s, 0.0, 0.0), "{kind:?} off again");
            assert!(s.draft.as_ref().unwrap().supports.is_empty());
        }
        // A spring takes the stiffnesses typed in the options, in kN/m.
        s.editor.support = SupportKind::Spring;
        s.editor.spring = [0.0, 250.0, 0.0];
        assert!(press(&mut s, 8.0, 0.0));
        let support = s.draft.as_ref().unwrap().supports[0].clone();
        assert_eq!(support.spring, [0.0, 250_000.0, 0.0]);
        // Nothing typed is no spring and says so; the node is left as it was.
        s.editor.spring = [0.0; 3];
        assert!(!press(&mut s, 4.0, 0.0));
        assert!(s.notice.is_some());
        assert_eq!(s.draft.as_ref().unwrap().supports.len(), 1);
        // Undo takes the last support off again.
        s.editor.spring = [1.0; 3];
        press(&mut s, 0.0, 0.0);
        s.undo();
        assert_eq!(s.draft.as_ref().unwrap().supports.len(), 1);
    }

    #[test]
    fn the_hinge_tool_hinges_the_end_of_the_member_that_was_clicked_near() {
        let mut s = beam_page();
        s.editor.tool = Tool::Hinge;
        // Near the joint the first member ends at.
        assert!(press(&mut s, 3.5, 0.1));
        let m = &s.draft.as_ref().unwrap().members;
        assert!(m[0].release_end && !m[0].release_start && !m[1].release_start);
        // And near the start of the second one (the same joint, the other side).
        assert!(press(&mut s, 4.5, 0.1));
        let m = &s.draft.as_ref().unwrap().members;
        assert!(m[1].release_start);
        // Again takes it off; undo puts it back.
        assert!(press(&mut s, 3.5, 0.1));
        assert!(!s.draft.as_ref().unwrap().members[0].release_end);
        s.undo();
        assert!(s.draft.as_ref().unwrap().members[0].release_end);
        // A click on nothing changes nothing.
        assert!(!press(&mut s, 50.0, 50.0));
        // A truss bar is hinged already and says so.
        assert!(s.edit_draft(true, |m| m.set_member_kind(1, vortia_struct::Kind::Truss)));
        assert!(!press(&mut s, 5.0, 0.1));
        assert!(s.notice.is_some());
        assert!(!s.draft.as_ref().unwrap().members[1].release_start);
    }

    #[test]
    fn the_select_tool_picks_what_is_under_the_click_and_a_click_on_nothing_lets_go() {
        let mut s = beam_page();
        s.editor.tool = Tool::Select;
        press(&mut s, 4.0, 0.0);
        assert_eq!(s.editor.selection, Some(Selection::Node(1)));
        press(&mut s, 2.0, 0.1);
        assert_eq!(s.editor.selection, Some(Selection::Member(0)));
        assert_eq!(s.editor.dragging, None, "a member is not dragged");
        press(&mut s, 50.0, 50.0);
        assert_eq!(s.editor.selection, None);
        // Taking away what is picked leaves nothing picked.
        press(&mut s, 4.0, 0.0);
        s.editor.tool = Tool::Erase;
        press(&mut s, 4.0, 0.0);
        assert_eq!(s.editor.selection, None);
    }

    #[test]
    fn the_load_tool_follows_the_direction_and_the_spread_chosen() {
        let mut s = beam_page();
        s.editor.tool = Tool::Load;
        s.editor.load = 6.0;
        // Vertical on a node: down.
        s.editor.load_mode = LoadMode::Vertical;
        press(&mut s, 4.0, 0.0);
        assert_eq!(s.draft.as_ref().unwrap().node_loads[0].f, [0.0, -6e3, 0.0]);
        // Horizontal to the right, and a moment counter-clockwise, add to the same node.
        s.editor.load_mode = LoadMode::Horizontal;
        press(&mut s, 4.0, 0.0);
        s.editor.load_mode = LoadMode::Moment;
        press(&mut s, 4.0, 0.0);
        assert_eq!(s.draft.as_ref().unwrap().node_loads[0].f, [6e3, -6e3, 6e3]);
        // On a member: uniform, then at the click (the step snaps it to the grid), then axial.
        s.editor.load_mode = LoadMode::Vertical;
        s.editor.spread = Spread::Uniform;
        press(&mut s, 1.0, 0.1);
        s.editor.spread = Spread::Point;
        s.edit_event(Event::Press { x: 1.2, y: 0.1 }, 0.3, 0.5);
        s.editor.load_mode = LoadMode::Horizontal;
        s.editor.spread = Spread::Uniform;
        press(&mut s, 1.0, 0.1);
        s.editor.load_mode = LoadMode::Moment;
        s.edit_event(Event::Press { x: 3.1, y: 0.1 }, 0.3, 0.5);
        let loads = &s.draft.as_ref().unwrap().member_loads;
        assert!(matches!(
            loads[0].kind,
            LoadKind::Distributed { w1, w2, from, to } if w1 == -6e3 && w2 == -6e3 && from == 0.0 && to == 4.0
        ));
        assert!(matches!(loads[1].kind, LoadKind::Point { p, a } if p == -6e3 && a == 1.0));
        assert!(matches!(loads[2].kind, LoadKind::AxialUniform { q } if q == 6e3));
        assert!(matches!(loads[3].kind, LoadKind::Moment { m, a } if m == 6e3 && a == 3.0));
        assert!(
            !s.text.is_empty() && text::parse(&s.text).is_ok(),
            "reads back"
        );
    }

    #[test]
    fn the_member_tool_draws_truss_bars_when_asked_and_a_truss_bar_takes_no_span_load() {
        let mut s = page("simple");
        s.editor.tool = Tool::Member;
        s.editor.bar = vortia_struct::Kind::Truss;
        let before = s.draft.as_ref().unwrap().members.len();
        press(&mut s, 30.0, 30.0);
        press(&mut s, 34.0, 30.0);
        let m = s.draft.as_ref().unwrap();
        assert_eq!(m.members.len(), before + 1);
        assert_eq!(m.members.last().unwrap().kind, vortia_struct::Kind::Truss);
        // A load along a truss bar is across it: refused with a reason, nothing changes.
        s.editor.tool = Tool::Load;
        s.editor.spread = Spread::Uniform;
        let loads = s.draft.as_ref().unwrap().member_loads.len();
        assert!(!press(&mut s, 32.0, 30.0));
        assert!(s.notice.is_some());
        assert_eq!(s.draft.as_ref().unwrap().member_loads.len(), loads);
    }

    #[test]
    fn a_field_in_the_properties_panel_is_one_undo_step_however_far_it_is_dragged() {
        let mut s = beam_page();
        let start = s.text.clone();
        s.begin_edit();
        for x in [4.5, 5.0, 5.5] {
            assert!(s.edit_draft(false, |m| m.move_node(1, x, 0.0)));
        }
        assert_eq!(s.draft.as_ref().unwrap().nodes[1].x, 5.5);
        s.undo();
        assert_eq!(s.text, start);
        // A refused value leaves the model and the undo history as they were.
        let steps = s.editor.can_undo();
        assert!(!s.edit_draft(true, |m| m.move_node(1, f64::NAN, 0.0)));
        assert_eq!(s.editor.can_undo(), steps);
        assert_eq!(s.text, start);
    }
}
