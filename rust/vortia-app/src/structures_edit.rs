// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing a structure with the pointer: the tools, what each click or drag does to the model,
//! and undo. The window only turns pointer events into [`Event`]s in world coordinates; every
//! decision lives here, where it can be tested without one.

use crate::structures::Structures;
use vortia_struct::{Model, Result as StructResult, SpaceModel, space_to_text, text};

/// A node load made by a click on a node (N, along y): 10 kN down.
pub const CLICK_LOAD: f64 = -10_000.0;

/// How many edits undo remembers.
const HISTORY: usize = 100;

/// What the pointer does on the drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Drag a node to move it.
    #[default]
    Move,
    /// Click to put a node down.
    Node,
    /// Click a node, then the next one (or empty space for a new node) to draw members.
    Member,
    /// Click a node to change its support: pin, roller, fixed, none.
    Support,
    /// Click a node for a 10 kN load, or a member for a 10 kN/m one.
    Load,
    /// Click a node or a member to take it away.
    Erase,
}

impl Tool {
    /// The tools in the order of the toolbar.
    pub const ALL: [Tool; 6] = [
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
            Tool::Node => "Node",
            Tool::Member => "Member",
            Tool::Support => "Support",
            Tool::Load => "Load",
            Tool::Erase => "Erase",
        }
    }

    /// One line on what the tool does, for the hint under the drawing.
    pub fn hint(self) -> &'static str {
        match self {
            Tool::Move => "Drag a node to move it. Hold Shift to leave the grid.",
            Tool::Node => "Click to put a node down.",
            Tool::Member => {
                "Click a node, then another node or empty space to draw a member. Esc to stop."
            }
            Tool::Support => "Click a node to change its support: pin, roller, fixed, none.",
            Tool::Load => "Click a node for a 10 kN load, or a member for a 10 kN/m one.",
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
            other => other.hint(),
        }
    }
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
#[derive(Debug, Clone, Default)]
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
    /// The texts before each edit, newest last.
    history: Vec<String>,
}

impl Editor {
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
                    Tool::Move => {
                        self.editor.dragging = node;
                        if node.is_some() {
                            self.remember();
                        }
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
                            self.mutate(model, |m| m.cycle_support(n).map(|_| ()))
                        }
                        None => false,
                    },
                    Tool::Load => {
                        if let Some(n) = node {
                            self.remember();
                            self.mutate(model, |m| {
                                m.add_node_load(n, [0.0, CLICK_LOAD, 0.0]).map(|_| ())
                            })
                        } else if let Some(i) = model.nearest_member(x, y, reach) {
                            self.remember();
                            self.mutate(model, |m| m.add_uniform_load(i, CLICK_LOAD))
                        } else {
                            false
                        }
                    }
                    Tool::Erase => {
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
        let done = end.and_then(|end| m.add_member(from, end).map(|_| end));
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
                Tool::Move => {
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
                    if let Some(n) = node {
                        self.remember();
                        self.mutate_space(model, |m| {
                            m.add_node_load(n, [0.0, CLICK_LOAD, 0.0, 0.0, 0.0, 0.0])
                                .map(|_| ())
                        })
                    } else if let Some(i) = member {
                        self.remember();
                        self.mutate_space(model, |m| m.add_uniform_load(i, CLICK_LOAD))
                    } else {
                        false
                    }
                }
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
        press(&mut s, 0.0, 0.0);
        press(&mut s, 8.0, 0.0);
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
}
