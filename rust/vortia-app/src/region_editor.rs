//! The sketch behind "New > Drawn region" (R2/R3 of `docs/architecture/rust-only.md`): a closed
//! outline to dimension, whose edges carry names that say what each one does (`inlet`, `outlet`,
//! `symmetry`, anything else a wall). The state is plain data so everything but the drawing is
//! tested without a window.

use std::path::Path;

use vortia_sketch::{
    Constraint, DEFAULT_PATCH, Entity, MAX_SIDES, Measure, PointId, Sketch, SketchError, Transform,
    templates,
};

mod more;
use crate::i18n::{tr, trf};
use crate::sketch_editor::{Dimension, dimensions_of, with_dimension};
pub use more::Marquee;

/// The outlines the editor starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outline {
    /// A channel with a square block standing in it.
    ChannelWithBlock,
    /// Nothing: the outline is drawn from scratch.
    Blank,
}

impl Outline {
    pub const ALL: [Outline; 2] = [Outline::ChannelWithBlock, Outline::Blank];

    pub fn title(self) -> &'static str {
        match self {
            Outline::ChannelWithBlock => tr("Channel with a block"),
            Outline::Blank => tr("Blank"),
        }
    }

    fn sketch(self) -> Sketch {
        match self {
            Outline::ChannelWithBlock => {
                templates::channel_with_block(400.0, 100.0, 30.0, 120.0, 35.0)
            }
            Outline::Blank => Sketch::default(),
        }
    }
}

/// One edge of the region, drawn: its points in millimetres and the patch it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnEdge {
    pub patch: String,
    pub points: Vec<(f64, f64)>,
}

impl DrawnEdge {
    /// The middle of the edge along its points: where its name and its marks are drawn.
    pub fn middle(&self) -> Option<(f64, f64)> {
        let n = self.points.len();
        let b = self.points.get(n / 2).copied()?;
        if n % 2 == 1 {
            return Some(b);
        }
        let a = self.points.get(n / 2 - 1).copied()?;
        Some(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0))
    }
}

/// What an edge does, which its name decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Inlet,
    Outlet,
    Symmetry,
    Wall,
}

impl Role {
    pub fn of(patch: &str) -> Self {
        match patch {
            "inlet" => Role::Inlet,
            "outlet" => Role::Outlet,
            "symmetry" => Role::Symmetry,
            _ => Role::Wall,
        }
    }
}

/// How many edits Undo can take back.
const MAX_HISTORY: usize = 200;

/// What a click on the drawing does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Click edges to pick them for the transforms; drag a point to move it.
    Select,
    /// Click the start, a point on the arc and the end.
    Arc3,
    /// Click three points of the circle.
    Circle3,
    /// Drag an outline of any shape over what is to be picked.
    Lasso,
    /// Click the centre and a corner.
    CenterRectangle,
    /// Click two corners of a side, then how far the other side reaches.
    Rectangle3,
    /// Click the end of a line or arc, then where the arc ends.
    TangentArc,
    /// Click an edge where it is to be cut in two.
    Break,
    /// Click two points to read the distance between them.
    Measure,
    /// Click the side of an edge to draw the parallel of its chain.
    Offset,
    /// Move what is selected from one point to another.
    Translate,
    Copy,
    /// Turn what is selected about a centre.
    Rotate,
    /// Size what is selected about a centre.
    Scale,
    /// Click two points of an axis to mirror what is selected.
    Mirror,
    /// Copy what is selected in rows and columns.
    Array,
    /// Copy what is selected around a centre.
    Polar,
    /// Click where a line starts and where it ends; the next click goes on from the end.
    Line,
    /// Click the centre, where the arc starts and the direction of its end, counter-clockwise.
    Arc,
    /// Click two opposite corners: four lines held horizontal and vertical.
    Rectangle,
    /// Click the centre and a point on the circle.
    Circle,
    /// Click the two centres of the round ends, then a point at the width.
    Slot,
    /// Click the centre and a corner; the number of sides is set beside the tools.
    Polygon,
    /// Click a corner of two lines to round it with an arc of the radius set beside the tools.
    Fillet,
    /// Click a corner of two lines to cut it at the distance set beside the tools.
    Chamfer,
    /// Click two points to hold them at the measure they have.
    Dimension,
    /// Click what the relation set beside the tools is between, and it is held.
    Constrain,
    /// Click an edge to delete it.
    Delete,
    /// Click the piece of an edge to take away, up to the edges that cross it.
    Trim,
    /// Click a line near the end to carry on to the next edge.
    Extend,
}

impl Tool {
    /// Whether it puts new geometry on the drawing.
    fn draws(self) -> bool {
        matches!(
            self,
            Tool::Line
                | Tool::Arc
                | Tool::Arc3
                | Tool::TangentArc
                | Tool::Circle
                | Tool::Circle3
                | Tool::Rectangle
                | Tool::CenterRectangle
                | Tool::Rectangle3
                | Tool::Slot
                | Tool::Polygon
        )
    }
}

impl Tool {
    /// The tools that make shapes.
    pub const DRAW: [Tool; 11] = [
        Tool::Line,
        Tool::Arc,
        Tool::Arc3,
        Tool::TangentArc,
        Tool::Rectangle,
        Tool::CenterRectangle,
        Tool::Rectangle3,
        Tool::Circle,
        Tool::Circle3,
        Tool::Slot,
        Tool::Polygon,
    ];
    /// The tools that change what is drawn.
    pub const MODIFY: [Tool; 9] = [
        Tool::Select,
        Tool::Lasso,
        Tool::Trim,
        Tool::Extend,
        Tool::Break,
        Tool::Fillet,
        Tool::Chamfer,
        Tool::Offset,
        Tool::Delete,
    ];
    /// The tools that move or repeat what is selected.
    pub const TRANSFORM: [Tool; 7] = [
        Tool::Translate,
        Tool::Copy,
        Tool::Rotate,
        Tool::Scale,
        Tool::Mirror,
        Tool::Array,
        Tool::Polar,
    ];
    /// The tools that hold the drawing to a size or a relation.
    pub const HOLD: [Tool; 3] = [Tool::Dimension, Tool::Constrain, Tool::Measure];

    /// Whether the tool works on the selection.
    pub fn transforms(self) -> bool {
        Self::TRANSFORM.contains(&self)
    }

    pub fn title(self) -> &'static str {
        match self {
            Tool::Select => tr("Select"),
            Tool::Arc3 => tr("Arc, 3 points"),
            Tool::Circle3 => tr("Circle, 3 points"),
            Tool::Offset => tr("Offset"),
            Tool::Lasso => tr("Lasso select"),
            Tool::CenterRectangle => tr("Rectangle from the centre"),
            Tool::Rectangle3 => tr("Rectangle, 3 points"),
            Tool::TangentArc => tr("Tangent arc"),
            Tool::Break => tr("Break"),
            Tool::Measure => tr("Measure"),
            Tool::Translate => tr("Move"),
            Tool::Copy => tr("Copy"),
            Tool::Rotate => tr("Rotate"),
            Tool::Scale => tr("Scale"),
            Tool::Mirror => tr("Mirror"),
            Tool::Array => tr("Array"),
            Tool::Polar => tr("Polar array"),
            Tool::Line => tr("Line"),
            Tool::Arc => tr("Arc"),
            Tool::Rectangle => tr("Rectangle"),
            Tool::Circle => tr("Circle"),
            Tool::Slot => tr("Slot"),
            Tool::Polygon => tr("Polygon"),
            Tool::Fillet => tr("Fillet"),
            Tool::Chamfer => tr("Chamfer"),
            Tool::Dimension => tr("Dimension"),
            Tool::Constrain => tr("Constrain"),
            Tool::Delete => tr("Delete"),
            Tool::Trim => tr("Trim"),
            Tool::Extend => tr("Extend"),
        }
    }

    /// The name of the tool's icon in [`crate::cad_icons`].
    pub fn icon(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Line => "line",
            Tool::Arc => "arc",
            Tool::Arc3 => "arc3",
            Tool::Rectangle => "rectangle",
            Tool::Circle => "circle",
            Tool::Circle3 => "circle3",
            Tool::Slot => "slot",
            Tool::Polygon => "polygon",
            Tool::Fillet => "fillet",
            Tool::Chamfer => "chamfer",
            Tool::Trim => "trim",
            Tool::Extend => "extend",
            Tool::Offset => "offset",
            Tool::Lasso => "lasso",
            Tool::CenterRectangle => "rect-center",
            Tool::Rectangle3 => "rect3",
            Tool::TangentArc => "arc-tangent",
            Tool::Break => "break",
            Tool::Measure => "measure",
            Tool::Delete => "delete",
            Tool::Translate => "move",
            Tool::Copy => "copy",
            Tool::Rotate => "rotate",
            Tool::Scale => "scale",
            Tool::Mirror => "mirror",
            Tool::Array => "array",
            Tool::Polar => "polar",
            Tool::Dimension => "dimension",
            Tool::Constrain => "coincident",
        }
    }

    /// What the next click is for, in words; `picked` is how many the tool has been given.
    pub fn hint(self, picked: usize, relation: Relation) -> &'static str {
        match (self, picked) {
            (Tool::Select, _) => {
                tr("Click or drag: rightwards takes what is inside, leftwards what it touches.")
            }
            (Tool::Lasso, _) => tr("Drag an outline around the edges to pick."),
            (Tool::CenterRectangle, 0) => tr("Click the centre."),
            (Tool::CenterRectangle, _) => tr("Click a corner."),
            (Tool::Rectangle3, 0) => tr("Click where a side starts."),
            (Tool::Rectangle3, 1) => tr("Click where that side ends."),
            (Tool::Rectangle3, _) => tr("Click how far the other side reaches."),
            (Tool::TangentArc, 0) => tr("Click the end of a line or an arc."),
            (Tool::TangentArc, _) => tr("Click where it ends."),
            (Tool::Break, _) => tr("Click an edge where it is to be cut."),
            (Tool::Measure, 1) => tr("Click the second point."),
            (Tool::Measure, _) => tr("Click the first point."),
            (Tool::Arc3, 0) => tr("Click where the arc starts."),
            (Tool::Arc3, 1) => tr("Click a point the arc passes through."),
            (Tool::Arc3, _) => tr("Click where it ends."),
            (Tool::Circle3, 0) => tr("Click a first point of the circle."),
            (Tool::Circle3, 1) => tr("Click a second point of the circle."),
            (Tool::Circle3, _) => tr("Click a third point of the circle."),
            (Tool::Offset, _) => tr("Click the side the parallel goes on."),
            (Tool::Translate | Tool::Copy, 0) => tr("Select edges, then click a base point."),
            (Tool::Translate | Tool::Copy, _) => tr("Click where the base point goes."),
            (Tool::Rotate | Tool::Scale, 0) => tr("Select edges, then click the centre."),
            (Tool::Rotate, 1) => tr("Click a reference point, or type the degrees."),
            (Tool::Rotate, _) => tr("Click where the reference point turns to."),
            (Tool::Scale, 1) => tr("Click a reference point, or type the factor."),
            (Tool::Scale, _) => tr("Click where the reference point goes."),
            (Tool::Mirror, 0) => tr("Select edges, then click a point of the mirror line."),
            (Tool::Mirror, _) => tr("Click a second point of the mirror line."),
            (Tool::Array, _) => tr("Select edges, then click the drawing to repeat them."),
            (Tool::Polar, _) => tr("Select edges, then click the centre of the circle."),
            (Tool::Line, 0) => tr("Click where the line starts."),
            (Tool::Line, _) => tr("Click where it ends; Escape stops."),
            (Tool::Arc, 0) => tr("Click the centre of the arc."),
            (Tool::Arc, 1) => tr("Click where the arc starts."),
            (Tool::Arc, _) => tr("Click towards where it ends, counter-clockwise."),
            (Tool::Rectangle, 0) => tr("Click a corner of the rectangle."),
            (Tool::Rectangle, _) => tr("Click the opposite corner."),
            (Tool::Circle, 0) => tr("Click the centre of the circle."),
            (Tool::Circle, _) => tr("Click a point on the circle."),
            (Tool::Slot, 0) => tr("Click the centre of one round end."),
            (Tool::Slot, 1) => tr("Click the centre of the other end."),
            (Tool::Slot, _) => tr("Click a point as far from the axis as the slot is wide."),
            (Tool::Polygon, 0) => tr("Click the centre of the polygon."),
            (Tool::Polygon, _) => tr("Click a corner."),
            (Tool::Fillet, _) => tr("Click the corner to round."),
            (Tool::Chamfer, _) => tr("Click the corner to cut."),
            (Tool::Dimension, 0) => tr("Click a line, an arc, a circle, or the first point."),
            (Tool::Dimension, _) => tr("Click the second point."),
            (Tool::Constrain, _) => relation.hint(picked),
            (Tool::Delete, _) => tr("Click an edge to delete it."),
            (Tool::Trim, _) => tr("Click the piece of an edge to cut away."),
            (Tool::Extend, _) => tr("Click a line near the end to carry on."),
        }
    }
}

/// What a constraint holds, picked with the Constrain tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// Two points at the same height.
    Horizontal,
    /// Two points at the same `x`.
    Vertical,
    /// Two lines running the same way.
    Parallel,
    /// Two lines at a right angle.
    Perpendicular,
    /// Two edges of the same size.
    Equal,
    /// A line touching an arc or circle.
    Tangent,
    /// Two points that are one.
    Coincident,
    /// A point held where it is.
    Fix,
}

impl Relation {
    pub const ALL: [Relation; 8] = [
        Relation::Horizontal,
        Relation::Vertical,
        Relation::Parallel,
        Relation::Perpendicular,
        Relation::Equal,
        Relation::Tangent,
        Relation::Coincident,
        Relation::Fix,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Relation::Horizontal => tr("Horizontal"),
            Relation::Vertical => tr("Vertical"),
            Relation::Parallel => tr("Parallel"),
            Relation::Perpendicular => tr("Perpendicular"),
            Relation::Equal => tr("Equal"),
            Relation::Tangent => tr("Tangent"),
            Relation::Coincident => tr("Coincident"),
            Relation::Fix => tr("Fix"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Relation::Horizontal => "horizontal",
            Relation::Vertical => "vertical",
            Relation::Parallel => "parallel",
            Relation::Perpendicular => "perpendicular",
            Relation::Equal => "equal",
            Relation::Tangent => "tangent",
            Relation::Coincident => "coincident",
            Relation::Fix => "fix",
        }
    }

    /// What it is picked from: points or edges, and how many.
    fn takes(self) -> (Pick, usize) {
        match self {
            Relation::Horizontal | Relation::Vertical | Relation::Coincident => (Pick::Point, 2),
            Relation::Fix => (Pick::Point, 1),
            Relation::Parallel | Relation::Perpendicular | Relation::Equal | Relation::Tangent => {
                (Pick::Edge, 2)
            }
        }
    }

    fn hint(self, picked: usize) -> &'static str {
        match (self.takes().0, picked) {
            (Pick::Point, 0) if self == Relation::Fix => tr("Click the point to hold in place."),
            (Pick::Point, 0) => tr("Click the first point."),
            (Pick::Point, _) => tr("Click the second point."),
            (Pick::Edge, 0) => tr("Click the first edge."),
            (Pick::Edge, _) => tr("Click the second edge."),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Point,
    Edge,
}

/// What an object snap caught.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapKind {
    End,
    Intersection,
    Midpoint,
    Quadrant,
}

impl SnapKind {
    pub fn title(self) -> &'static str {
        match self {
            SnapKind::End => tr("End"),
            SnapKind::Intersection => tr("Intersection"),
            SnapKind::Midpoint => tr("Midpoint"),
            SnapKind::Quadrant => tr("Quadrant"),
        }
    }
}

/// A mark the canvas draws where a constraint holds, in millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub at: (f64, f64),
    pub relation: Relation,
}

/// A sketch and where its edges cross.
type Crossed = (Sketch, Vec<(f64, f64)>);

/// A sketch that is always solved and whose edits are whole or refused. It reads as a region once
/// its outline is closed; until then it can still be drawn and dimensioned.
#[derive(Clone, Debug)]
pub struct RegionEditor {
    pub outline: Outline,
    /// Whether the region is a solid body (a plate): its edges are only named, and nothing in
    /// the sketch has to be an inlet or an outlet.
    pub solid: bool,
    /// Whether the drawing is a duct wall, an open chain, rather than a closed outline.
    pub wall: bool,
    sketch: Sketch,
    /// Why the last edit was refused, until the next one that works.
    pub problem: Option<String>,
    pub tool: Tool,
    /// What the Constrain tool holds.
    pub relation: Relation,
    /// The sides of a polygon the Polygon tool draws.
    pub sides: usize,
    /// The radius, in millimetres, the Fillet tool rounds a corner with.
    pub radius: f64,
    /// How far back along each line, in millimetres, the Chamfer tool cuts.
    pub distance: f64,
    /// How a dimension measures: along the line between the points, or along an axis.
    pub measure: Measure,
    /// Points are put on this grid, in millimetres; `0` for no grid.
    pub grid: f64,
    /// What the drawing tool has been given so far, in millimetres.
    picked: Vec<(f64, f64)>,
    /// The points a dimension was given.
    picked_points: Vec<PointId>,
    /// The edges (entities) the Constrain tool was given.
    picked_edges: Vec<usize>,
    dragging: Option<PointId>,
    /// The sketch when a drag began, to be kept for Undo if the drag changed it.
    drag_origin: Option<Sketch>,
    /// The sketches before each edit, latest last, and the ones Undo took back.
    history: Vec<Sketch>,
    future: Vec<Sketch>,
    /// The box the canvas shows, `(x0, x1, y0, y1)` in millimetres: it only grows as the drawing
    /// does, so what is drawn does not shift under the pointer.
    pub view: (f64, f64, f64, f64),
    /// Points are caught on the ends, crossings, midpoints and quadrants of what is drawn.
    pub snaps: bool,
    /// The next point is level with the last one or straight above it.
    pub ortho: bool,
    /// What is typed on the command line and not sent yet.
    pub command: String,
    /// Where the pointer last was over the drawing, in millimetres.
    pub pointer: Option<(f64, f64)>,
    /// The edges picked for the transforms.
    pub selection: Vec<usize>,
    /// The crossings of the sketch they were worked out from.
    crossed: std::cell::RefCell<Option<Crossed>>,
    /// The window or lasso being dragged.
    pub marquee: Option<Marquee>,
    /// How far, in millimetres, the Offset tool draws the parallel.
    pub offset: f64,
    /// Columns, rows and the steps between them, in millimetres, of the Array tool.
    pub array: (usize, usize, f64, f64),
    /// How many there are around the centre, the original among them.
    pub around: usize,
}

impl Default for RegionEditor {
    fn default() -> Self {
        Self::new(Outline::ChannelWithBlock)
    }
}

impl RegionEditor {
    pub fn new(outline: Outline) -> Self {
        let mut sketch = outline.sketch();
        let problem = sketch.solve().err().map(|e| e.to_string());
        let mut editor = Self {
            outline,
            solid: false,
            wall: false,
            sketch,
            problem,
            tool: Tool::Select,
            relation: Relation::Horizontal,
            sides: 6,
            radius: 10.0,
            distance: 10.0,
            measure: Measure::Distance,
            grid: 5.0,
            picked: Vec::new(),
            picked_points: Vec::new(),
            picked_edges: Vec::new(),
            dragging: None,
            drag_origin: None,
            history: Vec::new(),
            future: Vec::new(),
            view: (0.0, 400.0, 0.0, 200.0),
            snaps: true,
            ortho: false,
            command: String::new(),
            pointer: None,
            selection: Vec::new(),
            marquee: None,
            crossed: std::cell::RefCell::default(),
            offset: 10.0,
            array: (3, 1, 50.0, 50.0),
            around: 6,
        };
        editor.fit();
        editor
    }

    pub fn sketch(&self) -> &Sketch {
        &self.sketch
    }

    /// An editor over `sketch` for a solid body: the plate pages draw their own outline with it.
    pub fn solid(sketch: Sketch) -> Self {
        let mut editor = Self::new(Outline::Blank);
        editor.solid = true;
        editor.sketch = sketch;
        editor.problem = editor.sketch.solve().err().map(|e| e.to_string());
        editor.fit();
        editor
    }

    pub fn restart(&mut self, outline: Outline) {
        *self = Self::new(outline);
    }

    pub fn dimensions(&self) -> Vec<Dimension> {
        dimensions_of(&self.sketch)
    }

    /// Gives dimension `index` a new value and solves again.
    pub fn set_dimension(&mut self, index: usize, value: f64) -> Result<(), SketchError> {
        let done = with_dimension(&self.sketch, index, value).and_then(|mut next| {
            next.solve()?;
            Ok(next)
        });
        self.keep(done)
    }

    /// The patch of every edge, by the entity it belongs to.
    pub fn names(&self) -> Vec<(usize, String)> {
        (0..self.sketch.entities.len())
            .map(|i| {
                let name = self
                    .sketch
                    .names
                    .get(&i)
                    .map_or(DEFAULT_PATCH, String::as_str);
                (i, name.to_owned())
            })
            .collect()
    }

    /// Gives the edge of `entity` the patch `name`; an empty name puts it back in `wall`.
    pub fn rename(&mut self, entity: usize, name: &str) -> Result<(), SketchError> {
        let name = name.trim();
        let mut next = self.sketch.clone();
        if entity >= next.entities.len() {
            let e = SketchError::Invalid(format!("edge {entity} is not in the sketch"));
            self.problem = Some(e.to_string());
            return Err(e);
        }
        if name.is_empty() || name == DEFAULT_PATCH {
            next.names.remove(&entity);
        } else {
            next.name(entity, name);
        }
        let done = next.validate().map(|()| next);
        self.keep(done)
    }

    fn keep(&mut self, next: Result<Sketch, SketchError>) -> Result<(), SketchError> {
        match next {
            Ok(next) => {
                let before = std::mem::replace(&mut self.sketch, next);
                self.problem = None;
                self.remember(before);
                Ok(())
            }
            Err(e) => {
                self.problem = Some(e.to_string());
                Err(e)
            }
        }
    }

    /// Keeps `before` for Undo when the sketch is no longer it.
    fn remember(&mut self, before: Sketch) {
        if before != self.sketch {
            self.selection.clear();
            self.history.push(before);
            if self.history.len() > MAX_HISTORY {
                self.history.remove(0);
            }
            self.future.clear();
        }
    }

    /// Runs `change` on the sketch: it is kept, and Undo can take it back, or it is refused and
    /// the sketch is as it was.
    fn edit<T>(&mut self, change: impl FnOnce(&mut Sketch) -> Result<T, SketchError>) -> Option<T> {
        let before = self.sketch.clone();
        match change(&mut self.sketch) {
            Ok(v) => {
                self.problem = None;
                self.remember(before);
                Some(v)
            }
            Err(e) => {
                self.sketch = before;
                self.problem = Some(e.to_string());
                None
            }
        }
    }

    /// Takes back the last edit; whether there was one.
    pub fn undo(&mut self) -> bool {
        self.cancel();
        let whole = self.shows_all();
        self.selection.clear();
        let Some(before) = self.history.pop() else {
            return false;
        };
        self.future
            .push(std::mem::replace(&mut self.sketch, before));
        self.problem = None;
        if whole {
            self.grow();
        }
        true
    }

    /// Does again what Undo took back; whether there was something.
    pub fn redo(&mut self) -> bool {
        self.cancel();
        let whole = self.shows_all();
        let Some(after) = self.future.pop() else {
            return false;
        };
        self.selection.clear();
        self.history
            .push(std::mem::replace(&mut self.sketch, after));
        self.problem = None;
        if whole {
            self.grow();
        }
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// How many ways the drawing can still move: `0` when it is held in every direction. `None`
    /// when it cannot be worked out.
    pub fn freedom(&self) -> Option<usize> {
        self.sketch.degrees_of_freedom().ok()
    }

    /// A mark for every constraint that is not a measure: where the canvas shows it holds.
    pub fn markers(&self) -> Vec<Marker> {
        let drawing = self.drawing();
        let point = |id: PointId| self.sketch.points.get(id).map(|p| (p.x, p.y));
        let middle = |e: usize| drawing.get(e).and_then(DrawnEdge::middle);
        let mut out = Vec::new();
        let mut mark = |at: Option<(f64, f64)>, relation| {
            if let Some(at) = at {
                out.push(Marker { at, relation });
            }
        };
        for c in &self.sketch.constraints {
            match *c {
                Constraint::Horizontal { a, b } => {
                    mark(midway(point(a), point(b)), Relation::Horizontal);
                }
                Constraint::Vertical { a, b } => {
                    mark(midway(point(a), point(b)), Relation::Vertical);
                }
                Constraint::Coincident { a, .. } => mark(point(a), Relation::Coincident),
                Constraint::Parallel { a, b } => {
                    mark(middle(a), Relation::Parallel);
                    mark(middle(b), Relation::Parallel);
                }
                Constraint::Perpendicular { a, b } => {
                    mark(middle(a), Relation::Perpendicular);
                    mark(middle(b), Relation::Perpendicular);
                }
                Constraint::Equal { a, b } => {
                    mark(middle(a), Relation::Equal);
                    mark(middle(b), Relation::Equal);
                }
                Constraint::Tangent { line, round } => {
                    mark(
                        self.touch(line, round).or_else(|| middle(line)),
                        Relation::Tangent,
                    );
                }
                _ => {}
            }
        }
        out
    }

    /// The point a line and an arc or circle share, where they touch.
    fn touch(&self, line: usize, round: usize) -> Option<(f64, f64)> {
        let (a, b) = self.sketch.entities.get(line)?.ends()?;
        let round = self.sketch.entities.get(round)?;
        round
            .points()
            .into_iter()
            .find(|p| *p == a || *p == b)
            .and_then(|id| self.sketch.points.get(id))
            .map(|p| (p.x, p.y))
    }

    /// Every edge as it is drawn, closed outline or not.
    pub fn drawing(&self) -> Vec<DrawnEdge> {
        self.sketch
            .edges(5.0)
            .map(|edges| {
                edges
                    .into_iter()
                    .map(|e| DrawnEdge {
                        patch: e.patch,
                        points: e.points,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Why the sketch is not a region yet, or `None` when it is.
    pub fn open_because(&self) -> Option<String> {
        if self.wall {
            return None;
        }
        self.sketch.loops(5.0).err().map(|e| e.to_string())
    }

    /// The points of the sketch, with whether each is fixed.
    pub fn points(&self) -> Vec<(f64, f64, bool)> {
        self.sketch
            .points
            .iter()
            .map(|p| (p.x, p.y, p.fixed))
            .collect()
    }

    /// What the drawing tool has been given: where to draw a rubber band from.
    pub fn picked(&self) -> &[(f64, f64)] {
        &self.picked
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.cancel();
    }

    /// Forgets what the tool was given.
    pub fn cancel(&mut self) {
        self.picked.clear();
        self.picked_points.clear();
        self.picked_edges.clear();
        self.dragging = None;
        self.drag_origin = None;
        self.marquee = None;
    }

    /// Shows `factor` times as much of the drawing, keeping `about` where it is.
    pub fn zoom(&mut self, about: (f64, f64), factor: f64) {
        let (x0, x1, y0, y1) = self.view;
        let width = (x1 - x0) * factor;
        if !(factor.is_finite() && factor > 0.0 && (1.0..=1.0e7).contains(&width)) {
            return;
        }
        let (x, y) = about;
        self.view = (
            x + (x0 - x) * factor,
            x + (x1 - x) * factor,
            y + (y0 - y) * factor,
            y + (y1 - y) * factor,
        );
    }

    /// Moves what is shown by `(dx, dy)` millimetres.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        let v = self.view;
        self.view = (v.0 + dx, v.1 + dx, v.2 + dy, v.3 + dy);
    }

    /// Shows the whole drawing, with room around it to draw more.
    pub fn fit(&mut self) {
        let edges = self.drawing();
        let (x0, x1, y0, y1) = bounds(&edges).unwrap_or((0.0, 400.0, 0.0, 200.0));
        let (w, h) = ((x1 - x0).max(50.0), (y1 - y0).max(50.0));
        self.view = (x0 - 0.14 * w, x1 + 0.14 * w, y0 - 0.14 * h, y1 + 0.14 * h);
    }

    /// Where a click at `(x, y)` lands: on the point of the sketch within `tolerance`, else on
    /// the grid.
    pub fn landing(&self, x: f64, y: f64, tolerance: f64) -> (f64, f64) {
        self.snap(x, y, tolerance)
    }

    /// What an object snap would catch at `(x, y)`: the ends and centres first, then crossings,
    /// midpoints and quadrants.
    pub fn snap_hit(&self, x: f64, y: f64, tolerance: f64) -> Option<(f64, f64, SnapKind)> {
        let near = |p: (f64, f64)| (p.0 - x).hypot(p.1 - y);
        if !self.snaps {
            return None;
        }
        if let Some(p) = self
            .sketch
            .point_near(x, y, tolerance)
            .and_then(|id| self.sketch.points.get(id))
        {
            return Some((p.x, p.y, SnapKind::End));
        }
        let nearest = |points: Vec<(f64, f64)>| {
            points
                .into_iter()
                .filter(|p| near(*p) <= tolerance)
                .min_by(|a, b| near(*a).total_cmp(&near(*b)))
        };
        if let Some(p) = nearest(self.crossings()) {
            return Some((p.0, p.1, SnapKind::Intersection));
        }
        let drawing = self.drawing();
        let middles = drawing
            .iter()
            .zip(&self.sketch.entities)
            .filter(|(_, e)| !matches!(e, Entity::Circle { .. }))
            .filter_map(|(edge, _)| edge.middle())
            .collect();
        if let Some(p) = nearest(middles) {
            return Some((p.0, p.1, SnapKind::Midpoint));
        }
        let quadrants = self
            .sketch
            .entities
            .iter()
            .filter_map(|e| match *e {
                Entity::Circle { center, rim } => {
                    let c = self.sketch.points.get(center)?;
                    let p = self.sketch.points.get(rim)?;
                    let r = (p.x - c.x).hypot(p.y - c.y);
                    Some([
                        (c.x + r, c.y),
                        (c.x, c.y + r),
                        (c.x - r, c.y),
                        (c.x, c.y - r),
                    ])
                }
                _ => None,
            })
            .flatten()
            .collect();
        nearest(quadrants).map(|p| (p.0, p.1, SnapKind::Quadrant))
    }

    /// Where edges cross, worked out again only when the drawing has changed: it is asked for on
    /// every frame the pointer is over the canvas, and takes every pair of edges.
    fn crossings(&self) -> Vec<(f64, f64)> {
        let mut cache = self.crossed.borrow_mut();
        match &*cache {
            Some((sketch, found)) if *sketch == self.sketch => found.clone(),
            _ => {
                let found = self.sketch.crossings();
                *cache = Some((self.sketch.clone(), found.clone()));
                found
            }
        }
    }

    /// The point the last click gave, that the next one is measured from.
    pub fn anchor(&self) -> Option<(f64, f64)> {
        self.picked.last().copied()
    }

    fn snap(&self, x: f64, y: f64, tolerance: f64) -> (f64, f64) {
        if let Some((px, py, _)) = self.snap_hit(x, y, tolerance) {
            return (px, py);
        }
        let (mut x, mut y) = if self.grid > 0.0 {
            (
                (x / self.grid).round() * self.grid,
                (y / self.grid).round() * self.grid,
            )
        } else {
            (x, y)
        };
        if self.ortho
            && let Some((ax, ay)) = self.anchor()
        {
            if (x - ax).abs() >= (y - ay).abs() {
                y = ay;
            } else {
                x = ax;
            }
        }
        (x, y)
    }

    /// Does what is on the command line, and empties it when it was understood.
    pub fn run_command(&mut self) {
        use crate::cad_command::Command;
        let Some(command) = crate::cad_command::read(&self.command, self.anchor()) else {
            self.problem = Some(trf("Not a command: {}", &[&self.command.trim()]));
            return;
        };
        self.command.clear();
        match command {
            Command::Use(tool) => self.set_tool(tool),
            Command::Point(x, y) => self.type_point(x, y),
            Command::Number(n) => self.type_number(n),
            Command::Undo => {
                self.undo();
            }
            Command::Redo => {
                self.redo();
            }
            Command::Fit => self.fit(),
            Command::Finish => self.cancel(),
        }
    }

    /// A point typed as numbers: it goes exactly there, off the grid or not.
    fn type_point(&mut self, x: f64, y: f64) {
        let tolerance = 1.0e-6 * x.abs().max(y.abs()).max(1.0);
        self.act(x, y, (x, y), tolerance);
        self.grow();
    }

    /// A number on its own: the size the tool in use is waiting for.
    fn type_number(&mut self, n: f64) {
        match (self.tool, self.anchor()) {
            (Tool::Fillet, _) if n > 0.0 => self.radius = n,
            (Tool::Offset, _) if n > 0.0 => self.offset = n,
            (Tool::Polar, None) if n >= 2.0 => self.around = (n.round() as usize).min(360),
            (Tool::Rotate, Some(centre)) if self.picked.len() == 1 => {
                self.apply(Transform::rotate(centre, n.to_radians()));
            }
            (Tool::Scale, Some(centre)) if self.picked.len() == 1 && n > 0.0 => {
                self.apply(Transform::scale(centre, n));
            }
            (Tool::Chamfer, _) if n > 0.0 => self.distance = n,
            (Tool::Polygon, None) if n >= 3.0 => {
                self.sides = (n.round() as usize).min(MAX_SIDES);
            }
            (Tool::Circle, Some((x, y))) if n > 0.0 => self.type_point(x + n, y),
            // A distance from the last point, towards where the pointer is.
            (Tool::Line, Some((x, y))) if n > 0.0 => {
                let (tx, ty) = self.pointer.unwrap_or((x + 1.0, y));
                let (mut dx, mut dy) = (tx - x, ty - y);
                if self.ortho {
                    if dx.abs() >= dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                let length = dx.hypot(dy);
                let (ux, uy) = if length > 0.0 {
                    (dx / length, dy / length)
                } else {
                    (1.0, 0.0)
                };
                self.type_point(x + n * ux, y + n * uy);
            }
            _ => self.problem = Some(tr("Type a point as x,y.").into()),
        }
    }

    fn keep_edit<T>(&mut self, done: Result<T, SketchError>) -> Option<T> {
        match done {
            Ok(v) => {
                self.problem = None;
                Some(v)
            }
            Err(e) => {
                self.problem = Some(e.to_string());
                None
            }
        }
    }

    /// A click on the drawing at `(x, y)`; `tolerance` is how near, in millimetres, counts as on a
    /// point or an edge.
    pub fn click(&mut self, x: f64, y: f64, tolerance: f64) {
        let landed = self.snap(x, y, tolerance);
        let whole = self.shows_all();
        // With object snap off, a new shape joins an old point only when it lands exactly on it.
        let tolerance = if !self.snaps && self.tool.draws() {
            1.0e-6
        } else {
            tolerance
        };
        self.act(x, y, landed, tolerance);
        if whole {
            self.grow();
        }
    }

    /// Whether everything drawn is on the canvas, as opposed to a part zoomed into.
    fn shows_all(&self) -> bool {
        bounds(&self.drawing()).is_none_or(|(x0, x1, y0, y1)| {
            let v = self.view;
            v.0 <= x0 && v.1 >= x1 && v.2 <= y0 && v.3 >= y1
        })
    }

    /// Makes the canvas show everything that is drawn.
    fn grow(&mut self) {
        if let Some((x0, x1, y0, y1)) = bounds(&self.drawing()) {
            let v = &mut self.view;
            *v = (v.0.min(x0), v.1.max(x1), v.2.min(y0), v.3.max(y1));
        }
    }

    fn act(&mut self, x: f64, y: f64, (sx, sy): (f64, f64), tolerance: f64) {
        match self.tool {
            Tool::Select => match self.sketch.entity_near(x, y, tolerance) {
                Some(entity) => self.toggle(entity),
                None => self.selection.clear(),
            },
            Tool::Arc3 => {
                self.picked.push((sx, sy));
                if let &[a, b, c] = self.picked.as_slice() {
                    match circle_through(a, b, c) {
                        Some(centre) => {
                            // Arcs run counter-clockwise: start at the end that makes it pass by `b`.
                            let angle = |p: (f64, f64)| (p.1 - centre.1).atan2(p.0 - centre.0);
                            let turn = |to: (f64, f64)| {
                                (angle(to) - angle(a)).rem_euclid(std::f64::consts::TAU)
                            };
                            let (from, to) = if turn(b) <= turn(c) { (a, c) } else { (c, a) };
                            self.edit(|s| s.draw_arc(centre, from, to, tolerance));
                        }
                        None => self.problem = Some(tr("The three points are in a line.").into()),
                    }
                    self.picked.clear();
                }
            }
            Tool::Circle3 => {
                self.picked.push((sx, sy));
                if let &[a, b, c] = self.picked.as_slice() {
                    match circle_through(a, b, c) {
                        Some(centre) => {
                            self.edit(|s| s.draw_circle(centre, a, tolerance));
                        }
                        None => self.problem = Some(tr("The three points are in a line.").into()),
                    }
                    self.picked.clear();
                }
            }
            Tool::Lasso => match self.sketch.entity_near(x, y, tolerance) {
                Some(entity) => self.toggle(entity),
                None => self.selection.clear(),
            },
            Tool::CenterRectangle
            | Tool::Rectangle3
            | Tool::TangentArc
            | Tool::Break
            | Tool::Measure => self.act_more(x, y, (sx, sy), tolerance),
            Tool::Offset => match self.sketch.entity_near(x, y, f64::MAX) {
                Some(entity) => {
                    let distance = self.offset;
                    self.edit(|s| s.offset(entity, distance, (x, y)));
                }
                None => self.problem = Some(tr("Draw something first.").into()),
            },
            Tool::Translate
            | Tool::Copy
            | Tool::Rotate
            | Tool::Scale
            | Tool::Mirror
            | Tool::Array
            | Tool::Polar => {
                // With nothing selected yet, the first click picks the chain under it.
                if self.selection.is_empty() {
                    match self.sketch.entity_near(x, y, tolerance) {
                        Some(entity) => self.toggle(entity),
                        None => self.problem = Some(tr("Select the edges first.").into()),
                    }
                    return;
                }
                self.picked.push((sx, sy));
                self.transform_picked();
            }
            Tool::Line => match self.picked.first().copied() {
                None => self.picked.push((sx, sy)),
                Some(from) => {
                    if self
                        .edit(|s| {
                            // The grid may land a hair off a slanted edge: put such an end
                            // on it, so that it can be split there.
                            let on_edge = |s: &Sketch, (x, y): (f64, f64)| {
                                if s.point_near(x, y, tolerance).is_some() {
                                    return (x, y);
                                }
                                s.entity_near(x, y, tolerance)
                                    .and_then(|e| s.foot(e, x, y))
                                    .unwrap_or((x, y))
                            };
                            let (from, to) = (on_edge(s, from), on_edge(s, (sx, sy)));
                            s.draw_line(from, to, tolerance)?;
                            // An end in the middle of an edge makes a corner there.
                            for (x, y) in [from, to] {
                                if let Some(id) = s.point_near(x, y, tolerance) {
                                    s.split_at(id)?;
                                }
                            }
                            Ok(())
                        })
                        .is_some()
                    {
                        // Go on from the end, unless it joined a corner that is complete.
                        let closed = self
                            .sketch
                            .point_near(sx, sy, tolerance)
                            .is_some_and(|id| self.degree(id) >= 2);
                        self.picked.clear();
                        if !closed {
                            self.picked.push((sx, sy));
                        }
                    }
                }
            },
            Tool::Arc => {
                self.picked.push((sx, sy));
                if let &[centre, start, toward] = self.picked.as_slice() {
                    self.edit(|s| s.draw_arc(centre, start, toward, tolerance));
                    self.picked.clear();
                }
            }
            Tool::Rectangle => {
                self.picked.push((sx, sy));
                if let &[a, b] = self.picked.as_slice() {
                    self.edit(|s| s.draw_rectangle(a, b, tolerance));
                    self.picked.clear();
                }
            }
            Tool::Circle => {
                self.picked.push((sx, sy));
                if let &[centre, through] = self.picked.as_slice() {
                    self.edit(|s| s.draw_circle(centre, through, tolerance));
                    self.picked.clear();
                }
            }
            Tool::Slot => {
                self.picked.push((sx, sy));
                if let &[a, b, third] = self.picked.as_slice() {
                    let half = distance_to_line(third, a, b);
                    self.edit(|s| s.draw_slot(a, b, half, tolerance));
                    self.picked.clear();
                }
            }
            Tool::Polygon => {
                self.picked.push((sx, sy));
                if let &[centre, vertex] = self.picked.as_slice() {
                    let sides = self.sides;
                    self.edit(|s| s.draw_polygon(centre, vertex, sides, tolerance));
                    self.picked.clear();
                }
            }
            Tool::Fillet | Tool::Chamfer => {
                let Some(corner) = self.sketch.point_near(x, y, tolerance) else {
                    self.problem = Some(tr("Click on a corner.").into());
                    return;
                };
                if self.tool == Tool::Fillet {
                    let radius = self.radius;
                    self.edit(|s| s.fillet(corner, radius));
                } else {
                    let distance = self.distance;
                    self.edit(|s| s.chamfer(corner, distance));
                }
            }
            Tool::Dimension => {
                let Some(id) = self.sketch.point_near(x, y, tolerance) else {
                    // An edge takes its own dimension: a length, or a radius.
                    match self.sketch.entity_near(x, y, tolerance) {
                        Some(edge) if self.picked_points.is_empty() => self.dimension_edge(edge),
                        _ => self.problem = Some(tr("Click on a point or an edge.").into()),
                    }
                    return;
                };
                match self.picked_points.first().copied() {
                    None => {
                        self.picked_points.push(id);
                        self.picked.push((sx, sy));
                        self.problem = None;
                    }
                    Some(first) => {
                        let measure = self.measure;
                        self.edit(|s| s.dimension_points(first, id, measure));
                        self.cancel();
                    }
                }
            }
            Tool::Constrain => self.constrain(x, y, tolerance),
            Tool::Delete => match self.sketch.entity_near(x, y, tolerance) {
                Some(entity) => {
                    self.edit(|s| s.remove_edge(entity));
                }
                None => self.problem = Some(tr("Click on an edge.").into()),
            },
            Tool::Trim | Tool::Extend => match self.sketch.entity_near(x, y, tolerance) {
                Some(entity) => {
                    let trim = self.tool == Tool::Trim;
                    self.edit(|s| {
                        if trim {
                            s.trim(entity, x, y)
                        } else {
                            s.extend(entity, x, y)
                        }
                    });
                }
                None => self.problem = Some(tr("Click on an edge.").into()),
            },
        }
    }

    /// Adds the chain of `entity` to the selection, or takes it out.
    fn toggle(&mut self, entity: usize) {
        let chain = self.sketch.chain(entity);
        if self.selection.contains(&entity) {
            self.selection.retain(|e| !chain.contains(e));
        } else {
            self.selection.extend(chain);
        }
        self.problem = None;
    }

    /// The change the transform in use makes when its last point is `to`.
    fn change(&self, picked: &[(f64, f64)], to: (f64, f64)) -> Option<Transform> {
        let angle = |c: (f64, f64), p: (f64, f64)| (p.1 - c.1).atan2(p.0 - c.0);
        let apart = |c: (f64, f64), p: (f64, f64)| (p.0 - c.0).hypot(p.1 - c.1);
        match (self.tool, picked) {
            (Tool::Translate | Tool::Copy, &[from]) => {
                Some(Transform::translate(to.0 - from.0, to.1 - from.1))
            }
            (Tool::Rotate, &[c, from]) => Some(Transform::rotate(c, angle(c, to) - angle(c, from))),
            (Tool::Scale, &[c, from]) => {
                let factor = apart(c, to) / apart(c, from);
                (factor.is_finite() && factor > 0.0).then(|| Transform::scale(c, factor))
            }
            (Tool::Mirror, &[a]) => Transform::mirror(a, to),
            _ => None,
        }
    }

    /// Runs the transform once it has all its points.
    fn transform_picked(&mut self) {
        let picked = self.picked.clone();
        let selection = self.selection.clone();
        match self.tool {
            Tool::Array => {
                self.picked.clear();
                let (columns, rows, dx, dy) = self.array;
                let copies: Vec<Transform> = (0..rows)
                    .flat_map(|r| (0..columns).map(move |c| (c, r)))
                    .filter(|&(c, r)| (c, r) != (0, 0))
                    .map(|(c, r)| Transform::translate(dx * c as f64, dy * r as f64))
                    .collect();
                self.repeat(&selection, &copies);
            }
            Tool::Polar => {
                self.picked.clear();
                let Some(&centre) = picked.first() else {
                    return;
                };
                let count = self.around;
                let copies: Vec<Transform> = (1..count)
                    .map(|i| {
                        let turn = std::f64::consts::TAU * i as f64 / count as f64;
                        Transform::rotate(centre, turn)
                    })
                    .collect();
                self.repeat(&selection, &copies);
            }
            tool => {
                let Some((&to, before)) = picked.split_last() else {
                    return;
                };
                let needed = match tool {
                    Tool::Rotate | Tool::Scale => 2,
                    _ => 1,
                };
                if before.len() < needed {
                    return;
                }
                let Some(by) = self.change(before, to) else {
                    self.picked.clear();
                    return;
                };
                self.apply(by);
            }
        }
    }

    /// Applies `by` to the selection, as the tool in use does: moving it or copying it.
    fn apply(&mut self, by: Transform) {
        let selection = self.selection.clone();
        let copy = matches!(self.tool, Tool::Copy | Tool::Mirror);
        let done = self.edit(|s| s.transform(&selection, by, copy));
        if let Some(edges) = done {
            // A moved selection stays picked; a copy leaves the original picked to copy again.
            self.selection = if copy { selection } else { edges };
        }
        if self.tool == Tool::Copy {
            self.picked.truncate(1);
        } else {
            self.picked.clear();
        }
    }

    fn repeat(&mut self, selection: &[usize], copies: &[Transform]) {
        self.edit(|s| {
            let mut next = s.clone();
            for by in copies {
                next.transform(selection, *by, true)?;
            }
            *s = next;
            Ok(())
        });
    }

    /// Takes the selected edges off the drawing.
    pub fn delete_selection(&mut self) {
        let mut edges = self.selection.clone();
        edges.sort_unstable();
        edges.dedup();
        if edges.is_empty() {
            return;
        }
        self.edit(|s| {
            for &e in edges.iter().rev() {
                s.remove_edge(e)?;
            }
            Ok(())
        });
    }

    /// A click for the Constrain tool: it collects what the relation is between, then holds it.
    fn constrain(&mut self, x: f64, y: f64, tolerance: f64) {
        let relation = self.relation;
        let (kind, wanted) = relation.takes();
        match kind {
            Pick::Point => {
                let Some(id) = self.sketch.point_near(x, y, tolerance) else {
                    self.problem = Some(tr("Click on a point.").into());
                    return;
                };
                self.picked_points.push(id);
                if let Some(p) = self.sketch.points.get(id) {
                    self.picked.push((p.x, p.y));
                }
            }
            Pick::Edge => {
                let Some(edge) = self.sketch.entity_near(x, y, tolerance) else {
                    self.problem = Some(tr("Click on an edge.").into());
                    return;
                };
                self.picked_edges.push(edge);
            }
        }
        self.problem = None;
        if self.picked_points.len().max(self.picked_edges.len()) < wanted {
            return;
        }
        let (points, edges) = (self.picked_points.clone(), self.picked_edges.clone());
        self.cancel();
        match (relation, points.as_slice(), edges.as_slice()) {
            (Relation::Fix, &[id], _) => {
                let fixed = self.sketch.points.get(id).is_some_and(|p| p.fixed);
                self.edit(|s| s.set_fixed(id, !fixed));
            }
            (Relation::Horizontal | Relation::Vertical | Relation::Coincident, &[a, b], _) => {
                if a == b {
                    self.problem = Some(tr("Pick two different points.").into());
                    return;
                }
                let constraint = match relation {
                    Relation::Horizontal => Constraint::Horizontal { a, b },
                    Relation::Vertical => Constraint::Vertical { a, b },
                    _ => Constraint::Coincident { a, b },
                };
                self.edit(|s| s.add_constraint(constraint));
            }
            (_, _, &[a, b]) => {
                if a == b {
                    self.problem = Some(tr("Pick two different edges.").into());
                    return;
                }
                match self.between_edges(relation, a, b) {
                    Some(constraint) => {
                        self.edit(|s| s.add_constraint(constraint));
                    }
                    None => {
                        self.problem = Some(
                            match relation {
                                Relation::Tangent => tr("Pick a line and an arc or circle."),
                                Relation::Equal => tr("Pick two lines, or two arcs or circles."),
                                _ => tr("Pick two lines."),
                            }
                            .into(),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// The constraint of `relation` between edges `a` and `b`, when they are the kinds it needs.
    fn between_edges(&self, relation: Relation, a: usize, b: usize) -> Option<Constraint> {
        let line = |e: usize| matches!(self.sketch.entities.get(e), Some(Entity::Line { .. }));
        let round = |e: usize| {
            matches!(
                self.sketch.entities.get(e),
                Some(Entity::Arc { .. } | Entity::Circle { .. })
            )
        };
        match relation {
            Relation::Parallel if line(a) && line(b) => Some(Constraint::Parallel { a, b }),
            Relation::Perpendicular if line(a) && line(b) => {
                Some(Constraint::Perpendicular { a, b })
            }
            Relation::Equal if (line(a) && line(b)) || (round(a) && round(b)) => {
                Some(Constraint::Equal { a, b })
            }
            Relation::Tangent if line(a) && round(b) => {
                Some(Constraint::Tangent { line: a, round: b })
            }
            Relation::Tangent if line(b) && round(a) => {
                Some(Constraint::Tangent { line: b, round: a })
            }
            _ => None,
        }
    }

    /// How far into the current pick the tool is: how many clicks it has been given.
    pub fn progress(&self) -> usize {
        self.picked
            .len()
            .max(self.picked_points.len())
            .max(self.picked_edges.len())
    }

    /// The shape the tool would make if the next click were at `to`, as lines of points in
    /// millimetres: what the canvas draws under the pointer.
    pub fn preview(&self, to: (f64, f64)) -> Vec<Vec<(f64, f64)>> {
        let tau = std::f64::consts::TAU;
        let circle = |c: (f64, f64), r: f64| -> Vec<(f64, f64)> {
            (0..=48)
                .map(|i| {
                    let a = tau * f64::from(i) / 48.0;
                    (c.0 + r * a.cos(), c.1 + r * a.sin())
                })
                .collect()
        };
        if self.tool.transforms()
            && let Some(by) = self.change(&self.picked, to)
        {
            let drawing = self.drawing();
            return self
                .selection
                .iter()
                .filter_map(|i| drawing.get(*i))
                .map(|e| e.points.iter().map(|&p| by.apply(p)).collect())
                .collect();
        }
        match (self.tool, self.picked.as_slice()) {
            (Tool::Line | Tool::Arc3 | Tool::Circle3, &[from]) => vec![vec![from, to]],
            (Tool::Arc3 | Tool::Circle3, &[a, b]) => match circle_through(a, b, to) {
                Some(c) => vec![circle(c, (a.0 - c.0).hypot(a.1 - c.1))],
                None => vec![vec![a, b, to]],
            },
            (Tool::Rotate | Tool::Scale, &[c]) => vec![vec![c, to]],
            (Tool::CenterRectangle, &[c]) => {
                let o = (2.0 * c.0 - to.0, 2.0 * c.1 - to.1);
                vec![vec![o, (to.0, o.1), to, (o.0, to.1), o]]
            }
            (Tool::Rectangle3 | Tool::TangentArc | Tool::Measure, &[a]) => vec![vec![a, to]],
            (Tool::Rectangle3, &[a, b]) => match more::rectangle3(a, b, to) {
                Some([a, b, c, d]) => vec![vec![a, b, c, d, a]],
                None => vec![vec![a, b]],
            },
            (Tool::Arc, &[c]) => vec![vec![c, to]],
            (Tool::Arc, &[c, start]) => {
                let r = (start.0 - c.0).hypot(start.1 - c.1);
                let a0 = (start.1 - c.1).atan2(start.0 - c.0);
                let a1 = (to.1 - c.1).atan2(to.0 - c.0);
                let sweep = (a1 - a0).rem_euclid(tau);
                let arc = (0..=32)
                    .map(|i| {
                        let a = a0 + sweep * f64::from(i) / 32.0;
                        (c.0 + r * a.cos(), c.1 + r * a.sin())
                    })
                    .collect();
                vec![arc]
            }
            (Tool::Rectangle, &[a]) => vec![vec![a, (to.0, a.1), to, (a.0, to.1), a]],
            (Tool::Circle, &[c]) => vec![circle(c, (to.0 - c.0).hypot(to.1 - c.1))],
            (Tool::Slot, &[a]) => vec![vec![a, to]],
            (Tool::Slot, &[a, b]) => {
                let half = distance_to_line(to, a, b);
                let length = (b.0 - a.0).hypot(b.1 - a.1);
                if length <= 0.0 || half <= 0.0 {
                    return vec![vec![a, b]];
                }
                let theta = (b.1 - a.1).atan2(b.0 - a.0);
                let end = |c: (f64, f64), from: f64| -> Vec<(f64, f64)> {
                    (0..=16)
                        .map(|i| {
                            let t = from + std::f64::consts::PI * f64::from(i) / 16.0;
                            (c.0 + half * t.cos(), c.1 + half * t.sin())
                        })
                        .collect()
                };
                let mut outline = end(b, theta - std::f64::consts::FRAC_PI_2);
                outline.extend(end(a, theta + std::f64::consts::FRAC_PI_2));
                if let Some(&first) = outline.first() {
                    outline.push(first);
                }
                vec![outline]
            }
            (Tool::Polygon, &[c]) => {
                let sides = self.sides.clamp(3, MAX_SIDES);
                let r = (to.0 - c.0).hypot(to.1 - c.1);
                let a0 = (to.1 - c.1).atan2(to.0 - c.0);
                let corners = (0..=sides)
                    .map(|i| {
                        let a = a0 + tau * i as f64 / sides as f64;
                        (c.0 + r * a.cos(), c.1 + r * a.sin())
                    })
                    .collect();
                vec![corners]
            }
            (Tool::Dimension | Tool::Constrain, &[from])
                if self.relation.takes().0 == Pick::Point || self.tool == Tool::Dimension =>
            {
                vec![vec![from, to]]
            }
            _ => Vec::new(),
        }
    }

    /// How many points a dimension has been given.
    pub fn pending_points(&self) -> usize {
        self.picked_points.len()
    }

    /// How many edges end at point `id`.
    fn degree(&self, id: PointId) -> usize {
        self.sketch
            .entities
            .iter()
            .filter_map(Entity::ends)
            .map(|(a, b)| [a, b].iter().filter(|p| **p == id).count())
            .sum()
    }

    /// The pointer went down at `(x, y)` with the Move tool: which point it takes, if any.
    pub fn begin_drag(&mut self, x: f64, y: f64, tolerance: f64) -> bool {
        self.dragging = if self.tool == Tool::Select {
            self.sketch.point_near(x, y, tolerance)
        } else {
            None
        };
        self.drag_origin = self.dragging.map(|_| self.sketch.clone());
        // Off a point, a drag picks: in the selection tools, and in a transform with nothing
        // picked yet.
        let picks = matches!(self.tool, Tool::Select | Tool::Lasso)
            || (self.tool.transforms() && self.selection.is_empty());
        self.marquee = (self.dragging.is_none() && picks).then(|| Marquee {
            path: vec![(x, y)],
            lasso: self.tool == Tool::Lasso,
        });
        self.dragging.is_some()
    }

    pub fn drag_to(&mut self, x: f64, y: f64) {
        if let Some(marquee) = &mut self.marquee {
            if !marquee.lasso {
                marquee.path.truncate(1);
            }
            marquee.path.push((x, y));
            return;
        }
        let Some(id) = self.dragging else {
            return;
        };
        let (x, y) = if self.grid > 0.0 {
            (
                (x / self.grid).round() * self.grid,
                (y / self.grid).round() * self.grid,
            )
        } else {
            (x, y)
        };
        let whole = self.shows_all();
        let result = self.sketch.move_point(id, x, y);
        self.keep_edit(result);
        if whole {
            self.grow();
        }
    }

    pub fn end_drag(&mut self) {
        if let Some(marquee) = self.marquee.take() {
            self.pick_marquee(&marquee);
        }
        self.dragging = None;
        if let Some(before) = self.drag_origin.take() {
            self.remember(before);
        }
    }

    /// Takes dimension `index` off the sketch.
    pub fn remove_dimension(&mut self, index: usize) -> Result<(), SketchError> {
        let mut next = self.sketch.clone();
        if index >= next.constraints.len() {
            let e = SketchError::Invalid(format!("dimension {index} is not in the sketch"));
            self.problem = Some(e.to_string());
            return Err(e);
        }
        next.constraints.remove(index);
        let done = next.validate().map(|()| next);
        self.keep(done)
    }

    /// Whether the region has what a case needs: somewhere the fluid comes in and somewhere it
    /// leaves.
    pub fn missing(&self) -> Option<&'static str> {
        if self.solid {
            return None;
        }
        let has = |role| self.names().iter().any(|(_, n)| Role::of(n) == role);
        if !has(Role::Inlet) {
            Some(tr("Name one edge inlet: the fluid comes in there."))
        } else if !has(Role::Outlet) {
            Some(tr("Name one edge outlet: the fluid leaves there."))
        } else {
            None
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), SketchError> {
        Self::save_sketch(&self.sketch, path)
    }

    /// Saves `sketch` at `path`, with a DXF of it beside: the piece travels to any other CAD.
    pub fn save_sketch(sketch: &Sketch, path: &Path) -> Result<(), SketchError> {
        sketch.save(path)?;
        vortia_foamfile::write::atomic(&path.with_extension("dxf"), sketch.to_dxf().as_bytes())
            .map_err(|e| SketchError::Invalid(e.to_string()))
    }

    /// Replaces the drawing with the sketch saved at `path` (one a case kept as
    /// `sketch.vortia-sketch`, or any sketch file). A file that cannot be read, or whose sketch
    /// cannot be solved, is refused and leaves the drawing as it was.
    pub fn open(&mut self, path: &Path) -> Result<(), SketchError> {
        let sketch = Sketch::open(path).and_then(|mut s| {
            s.solve()?;
            s.edges(5.0)?;
            Ok(s)
        });
        // Undo can still go back to what was drawn before the file was opened.
        self.keep(sketch)?;
        self.cancel();
        self.fit();
        Ok(())
    }
}

/// The middle of two places, when both are known.
fn midway(a: Option<(f64, f64)>, b: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let (a, b) = (a?, b?);
    Some(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0))
}

/// How far `p` is from the infinite line through `a` and `b`; from `a` when they are one place.
fn distance_to_line(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if length <= 0.0 {
        return (p.0 - a.0).hypot(p.1 - a.1);
    }
    ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / length
}

/// Where the drawing is on the screen: the view fitted into a rectangle, centred, the same scale
/// along both axes, `y` up in the drawing and down on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    left: f64,
    top: f64,
    centre: (f64, f64),
    middle: (f64, f64),
    scale: f64,
}

impl Canvas {
    /// `view` is `(x0, x1, y0, y1)` in millimetres; the rectangle is in screen points.
    pub fn new(left: f64, top: f64, width: f64, height: f64, view: (f64, f64, f64, f64)) -> Self {
        let (x0, x1, y0, y1) = view;
        let scale = (width / (x1 - x0).max(1.0e-9)).min(height / (y1 - y0).max(1.0e-9));
        Self {
            left,
            top,
            centre: ((x0 + x1) / 2.0, (y0 + y1) / 2.0),
            middle: (width / 2.0, height / 2.0),
            scale: if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
        }
    }

    /// Screen points for a place in the drawing.
    pub fn to_screen(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.left + self.middle.0 + (x - self.centre.0) * self.scale,
            self.top + self.middle.1 - (y - self.centre.1) * self.scale,
        )
    }

    /// The place in the drawing under a screen point.
    pub fn to_world(&self, px: f64, py: f64) -> (f64, f64) {
        (
            self.centre.0 + (px - self.left - self.middle.0) / self.scale,
            self.centre.1 - (py - self.top - self.middle.1) / self.scale,
        )
    }

    /// Millimetres in a distance of `points` on the screen.
    pub fn millimetres(&self, points: f64) -> f64 {
        points / self.scale
    }
}

/// The box that holds the drawing: `(x0, x1, y0, y1)`.
pub fn bounds(drawing: &[DrawnEdge]) -> Option<(f64, f64, f64, f64)> {
    let mut it = drawing.iter().flat_map(|e| e.points.iter().copied());
    let (x, y) = it.next()?;
    Some(it.fold((x, x, y, y), |(x0, x1, y0, y1), (x, y)| {
        (x0.min(x), x1.max(x), y0.min(y), y1.max(y))
    }))
}

/// The centre of the circle through three points, none when they are in a line.
fn circle_through(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> Option<(f64, f64)> {
    let (bx, by) = (b.0 - a.0, b.1 - a.1);
    let (cx, cy) = (c.0 - a.0, c.1 - a.1);
    let d = 2.0 * (bx * cy - by * cx);
    if d.abs() <= 1.0e-9 * bx.hypot(by) * cx.hypot(cy) || d == 0.0 {
        return None;
    }
    let (b2, c2) = (bx * bx + by * by, cx * cx + cy * cy);
    Some((a.0 + (cy * b2 - by * c2) / d, a.1 + (bx * c2 - cx * b2) / d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_start_is_solved_and_reads_as_a_region_with_an_inlet_and_an_outlet() {
        let editor = RegionEditor::default();
        assert!(editor.problem.is_none(), "{:?}", editor.problem);
        assert!(!editor.dimensions().is_empty());
        let drawing = editor.drawing();
        assert_eq!(
            drawing.len(),
            8,
            "four edges of the channel and four of the block"
        );
        assert_eq!(editor.open_because(), None);
        assert_eq!(editor.missing(), None);
        let (x0, x1, y0, y1) = bounds(&drawing).unwrap();
        assert!(x1 - x0 > 300.0 && y1 - y0 > 50.0);
    }

    #[test]
    fn a_dimension_changed_moves_the_block_and_a_bad_one_is_refused() {
        let mut editor = RegionEditor::default();
        let before = editor.sketch().clone();
        let block_x = editor
            .dimensions()
            .into_iter()
            .find(|d| (d.value - 120.0).abs() < 1e-9)
            .unwrap();
        editor.set_dimension(block_x.index, 200.0).unwrap();
        let moved = editor
            .sketch()
            .points
            .iter()
            .any(|p| (p.x - 200.0).abs() < 1e-6);
        assert!(moved);
        let kept = editor.sketch().clone();
        assert!(editor.set_dimension(block_x.index, f64::NAN).is_err());
        assert!(editor.problem.is_some());
        assert_eq!(editor.sketch(), &kept);
        assert_ne!(&kept, &before);
        assert!(editor.set_dimension(999, 1.0).is_err());
    }

    #[test]
    fn renaming_an_edge_changes_what_it_does_and_missing_says_what_is_left() {
        let mut editor = RegionEditor::default();
        let (inlet, _) = editor
            .names()
            .into_iter()
            .find(|(_, n)| n == "inlet")
            .unwrap();
        editor.rename(inlet, "wall").unwrap();
        assert!(editor.missing().unwrap().contains("inlet"));
        editor.rename(inlet, "  inlet ").unwrap();
        assert_eq!(editor.missing(), None);
        // A name OpenFOAM could not use is refused and the sketch stays.
        let kept = editor.sketch().clone();
        assert!(editor.rename(inlet, "a b/c").is_err());
        assert!(editor.problem.is_some());
        assert_eq!(editor.sketch(), &kept);
        assert!(editor.rename(999, "x").is_err());
    }

    #[test]
    fn the_drawing_is_saved_and_read_back() {
        let editor = RegionEditor::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("region.vortia-sketch");
        editor.save(&path).unwrap();
        assert_eq!(&Sketch::open(&path).unwrap(), editor.sketch());
    }

    #[test]
    fn a_saved_sketch_is_opened_and_a_bad_file_leaves_the_drawing_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("region.vortia-sketch");
        let mut saved = RegionEditor::default();
        saved.rename(0, "inlet").unwrap();
        saved.save(&path).unwrap();

        let mut e = RegionEditor::new(Outline::Blank);
        e.open(&path).unwrap();
        assert_eq!(e.sketch(), saved.sketch());
        assert!(e.problem.is_none());
        assert_eq!(e.names().first().map(|(_, n)| n.as_str()), Some("inlet"));

        let before = e.sketch().clone();
        assert!(e.open(&dir.path().join("missing")).is_err());
        let junk = dir.path().join("junk.vortia-sketch");
        std::fs::write(&junk, "not json").unwrap();
        assert!(e.open(&junk).is_err());
        assert!(e.problem.is_some());
        assert_eq!(e.sketch(), &before);
    }

    const TOL: f64 = 3.0;

    #[test]
    fn a_region_is_drawn_from_nothing_with_the_line_tool_and_closed_by_its_first_point() {
        let mut e = RegionEditor::new(Outline::Blank);
        assert!(e.open_because().is_some(), "nothing is not a region");
        e.set_tool(Tool::Line);
        for (x, y) in [
            (0.0, 0.0),
            (200.0, 0.0),
            (200.0, 100.0),
            (0.0, 100.0),
            (0.0, 0.0),
        ] {
            e.click(x, y, TOL);
            assert_eq!(e.problem, None);
        }
        assert!(
            e.picked().is_empty(),
            "closing the outline ends the drawing"
        );
        assert_eq!((e.points().len(), e.drawing().len()), (4, 4));
        assert_eq!(e.open_because(), None);
        // Name an inlet and an outlet and the case can be made.
        assert!(e.missing().unwrap().contains("inlet"));
        e.rename(3, "inlet").unwrap();
        e.rename(1, "outlet").unwrap();
        assert_eq!(e.missing(), None);
        // Clicks are put on the 5 mm grid.
        let mut g = RegionEditor::new(Outline::Blank);
        g.set_tool(Tool::Line);
        g.click(1.4, 0.9, 0.1);
        g.click(52.6, 3.0, 0.1);
        assert_eq!(g.points()[0].0, 0.0);
        assert_eq!((g.points()[1].0, g.points()[1].1), (55.0, 5.0));
    }

    #[test]
    fn the_arc_tool_takes_three_clicks_and_a_dimension_two() {
        let mut e = RegionEditor::new(Outline::Blank);
        e.set_tool(Tool::Arc);
        e.click(0.0, 0.0, TOL);
        e.click(50.0, 0.0, TOL);
        assert_eq!(e.drawing().len(), 0, "an arc is not drawn before its end");
        e.click(0.0, 80.0, TOL);
        assert_eq!(e.drawing().len(), 1);
        assert!(e.picked().is_empty());
        // Two clicks on points hold them at the measure they have.
        e.set_tool(Tool::Dimension);
        e.measure = Measure::Distance;
        e.click(0.0, 0.0, TOL);
        e.click(50.0, 0.0, TOL);
        assert_eq!(e.problem, None);
        let held: Vec<_> = e.dimensions().into_iter().map(|d| d.value).collect();
        assert_eq!(held.len(), 1);
        assert!((held[0] - 50.0).abs() < 1e-9);
        // Clicking where there is no point says so.
        e.click(300.0, 300.0, TOL);
        assert!(e.problem.is_some());
        // The dimension comes off again.
        e.remove_dimension(0).unwrap();
        assert!(e.dimensions().is_empty());
        assert!(e.remove_dimension(5).is_err());
    }

    #[test]
    fn the_delete_tool_takes_the_edge_under_the_pointer_and_the_move_tool_drags_a_point() {
        let mut e = RegionEditor::default();
        let before = e.drawing().len();
        e.set_tool(Tool::Delete);
        // The middle of the channel's floor, away from the block.
        e.click(350.0, 0.0, TOL);
        assert_eq!(e.problem, None);
        assert_eq!(e.drawing().len(), before - 1);
        assert!(e.open_because().is_some());
        e.click(300.0, 50.0, TOL);
        assert!(e.problem.is_some(), "nothing there");
        // Drag the block's corner: it is held by dimensions, so it ends up where they hold it.
        e.set_tool(Tool::Select);
        assert!(e.begin_drag(120.0, 35.0, TOL));
        e.drag_to(300.0, 80.0);
        e.end_drag();
        assert!(!e.begin_drag(10.0, 90.0, TOL) || e.begin_drag(0.0, 100.0, TOL));
        // The view has grown to hold everything that was drawn.
        let (x0, x1, y0, y1) = e.view;
        assert!(x0 <= 0.0 && x1 >= 400.0 && y0 <= 0.0 && y1 >= 100.0);
    }

    fn clicks(e: &mut RegionEditor, points: &[(f64, f64)]) {
        for &(x, y) in points {
            e.click(x, y, TOL);
        }
    }

    #[test]
    fn the_shape_tools_draw_whole_shapes_from_their_clicks() {
        let mut e = RegionEditor::new(Outline::Blank);
        e.set_tool(Tool::Rectangle);
        clicks(&mut e, &[(0.0, 0.0), (100.0, 50.0)]);
        assert_eq!((e.problem.clone(), e.drawing().len()), (None, 4));
        assert_eq!(e.open_because(), None, "a rectangle is a closed outline");
        assert!(e.picked().is_empty());

        e.set_tool(Tool::Circle);
        clicks(&mut e, &[(50.0, 25.0), (60.0, 25.0)]);
        assert_eq!((e.problem.clone(), e.drawing().len()), (None, 5));

        e.set_tool(Tool::Polygon);
        e.sides = 5;
        clicks(&mut e, &[(200.0, 25.0), (230.0, 25.0)]);
        assert_eq!((e.problem.clone(), e.drawing().len()), (None, 10));

        e.set_tool(Tool::Slot);
        clicks(&mut e, &[(300.0, 0.0), (400.0, 0.0), (400.0, 10.0)]);
        assert_eq!((e.problem.clone(), e.drawing().len()), (None, 14));
        // A slot with no width, and a polygon with two sides, are refused whole.
        let kept = e.sketch().clone();
        clicks(&mut e, &[(300.0, 50.0), (400.0, 50.0), (400.0, 50.0)]);
        assert!(e.problem.is_some());
        e.set_tool(Tool::Polygon);
        e.sides = 2;
        clicks(&mut e, &[(0.0, 100.0), (20.0, 100.0)]);
        assert!(e.problem.is_some());
        assert_eq!(e.sketch(), &kept);
    }

    #[test]
    fn undo_and_redo_walk_back_and_forward_over_every_kind_of_edit() {
        let mut e = RegionEditor::new(Outline::Blank);
        assert!(!e.can_undo() && !e.undo() && !e.redo());
        e.set_tool(Tool::Rectangle);
        clicks(&mut e, &[(0.0, 0.0), (100.0, 50.0)]);
        let drawn = e.sketch().clone();
        // A drag is one edit.
        e.set_tool(Tool::Select);
        assert!(e.begin_drag(100.0, 50.0, TOL));
        e.drag_to(150.0, 80.0);
        e.drag_to(160.0, 90.0);
        e.end_drag();
        let dragged = e.sketch().clone();
        assert_ne!(dragged, drawn);
        // A drag that moved nothing is not.
        assert!(e.begin_drag(0.0, 0.0, TOL));
        e.end_drag();
        assert!(e.undo());
        assert_eq!(e.sketch(), &drawn);
        assert!(e.can_redo() && e.redo());
        assert_eq!(e.sketch(), &dragged);
        assert!(e.undo() && e.undo());
        assert_eq!(e.drawing().len(), 0);
        assert!(!e.can_undo());
        // A new edit forgets what could have been redone.
        e.set_tool(Tool::Line);
        clicks(&mut e, &[(0.0, 0.0), (10.0, 0.0)]);
        assert!(!e.can_redo());
        // A refused edit is not an edit.
        let before = e.sketch().clone();
        e.set_tool(Tool::Delete);
        e.click(500.0, 500.0, TOL);
        assert!(e.problem.is_some());
        assert_eq!(e.sketch(), &before);
        assert!(e.undo());
        assert_eq!(e.drawing().len(), 0);
    }

    #[test]
    fn a_fillet_and_a_chamfer_cut_the_corner_they_are_clicked_on() {
        let mut e = RegionEditor::new(Outline::Blank);
        e.set_tool(Tool::Rectangle);
        clicks(&mut e, &[(0.0, 0.0), (100.0, 50.0)]);
        e.set_tool(Tool::Fillet);
        e.radius = 8.0;
        e.click(100.0, 50.0, TOL);
        assert_eq!(e.problem, None);
        assert_eq!(e.drawing().len(), 5, "four sides and the round corner");
        assert_eq!(e.open_because(), None);
        e.set_tool(Tool::Chamfer);
        e.distance = 6.0;
        e.click(0.0, 0.0, TOL);
        assert_eq!(e.problem, None);
        assert_eq!(e.drawing().len(), 6);
        // Where no corner is, or too far back, the click is refused.
        let kept = e.sketch().clone();
        e.click(50.0, 25.0, TOL);
        assert!(e.problem.is_some());
        e.set_tool(Tool::Fillet);
        e.radius = 1.0e6;
        e.click(100.0, 0.0, TOL);
        assert!(e.problem.is_some());
        assert_eq!(e.sketch(), &kept);
        assert!(e.undo() && e.undo());
        assert_eq!(e.drawing().len(), 4);
    }

    #[test]
    fn constraints_are_picked_from_the_right_kinds_and_marked_where_they_hold() {
        let mut e = RegionEditor::new(Outline::Blank);
        e.set_tool(Tool::Line);
        clicks(&mut e, &[(0.0, 0.0), (100.0, 20.0)]);
        e.cancel();
        clicks(&mut e, &[(0.0, 50.0), (100.0, 80.0)]);
        e.cancel();
        assert!(e.markers().is_empty());
        e.set_tool(Tool::Constrain);
        // Horizontal takes points; the line becomes level.
        e.relation = Relation::Horizontal;
        clicks(&mut e, &[(0.0, 0.0), (100.0, 20.0)]);
        assert_eq!(e.problem, None);
        let m = e.markers();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].relation, Relation::Horizontal);
        let level: Vec<f64> = e.points().iter().take(2).map(|p| p.1).collect();
        assert!((level[0] - level[1]).abs() < 1e-6, "{level:?}");
        // The same point twice is refused, as is a click on nothing.
        clicks(&mut e, &[(0.0, 0.0), (0.0, 0.0)]);
        assert!(e.problem.is_some());
        e.cancel();
        e.click(300.0, 300.0, TOL);
        assert!(e.problem.is_some());
        // Parallel takes two lines and marks both.
        e.relation = Relation::Parallel;
        clicks(&mut e, &[(50.0, 10.0), (50.0, 65.0)]);
        assert_eq!(e.problem, None, "{:?}", e.problem);
        assert_eq!(
            e.markers()
                .iter()
                .filter(|m| m.relation == Relation::Parallel)
                .count(),
            2
        );
        // Tangent needs a line and a round one: two lines are refused and nothing changes.
        let kept = e.sketch().clone();
        e.relation = Relation::Tangent;
        clicks(&mut e, &[(50.0, 10.0), (50.0, 65.0)]);
        assert!(e.problem.as_deref().is_some_and(|p| p.contains("arc")));
        assert_eq!(e.sketch(), &kept);
        // Fix toggles a point.
        e.relation = Relation::Fix;
        let (x, y, _) = e.points()[0];
        e.click(x, y, TOL);
        assert!(e.points().iter().any(|p| p.2));
        e.click(x, y, TOL);
        assert!(e.points().iter().all(|p| !p.2));
        // Every one of those can be taken back.
        while e.undo() {}
        assert_eq!(e.drawing().len(), 0);
    }

    #[test]
    fn the_degrees_of_freedom_fall_as_the_drawing_is_held() {
        let mut e = RegionEditor::new(Outline::Blank);
        e.set_tool(Tool::Rectangle);
        clicks(&mut e, &[(0.0, 0.0), (100.0, 50.0)]);
        // 8 coordinates less 4 level/plumb constraints.
        assert_eq!(e.freedom(), Some(4));
        e.set_tool(Tool::Constrain);
        e.relation = Relation::Fix;
        e.click(0.0, 0.0, TOL);
        assert_eq!(e.freedom(), Some(2));
        e.set_tool(Tool::Dimension);
        e.measure = Measure::Along;
        clicks(&mut e, &[(0.0, 0.0), (100.0, 0.0)]);
        e.measure = Measure::Height;
        clicks(&mut e, &[(0.0, 0.0), (0.0, 50.0)]);
        assert_eq!(e.freedom(), Some(0), "{:?}", e.problem);
    }

    #[test]
    fn the_preview_shows_what_the_next_click_would_make() {
        let mut e = RegionEditor::new(Outline::Blank);
        assert!(e.preview((5.0, 5.0)).is_empty());
        e.set_tool(Tool::Rectangle);
        e.click(0.0, 0.0, TOL);
        let p = e.preview((40.0, 20.0));
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].first(), p[0].last(), "a rectangle is closed");
        assert_eq!(p[0].len(), 5);
        e.set_tool(Tool::Polygon);
        e.sides = 6;
        e.click(0.0, 0.0, TOL);
        assert_eq!(e.preview((10.0, 0.0))[0].len(), 7);
        e.set_tool(Tool::Slot);
        clicks(&mut e, &[(0.0, 0.0), (50.0, 0.0)]);
        let slot = e.preview((50.0, 8.0));
        assert!(slot[0].iter().all(|(x, y)| x.is_finite() && y.is_finite()));
        // No width yet: only the axis.
        assert_eq!(e.preview((20.0, 0.0))[0].len(), 2);
        // Hostile numbers never come out as a panic.
        e.set_tool(Tool::Circle);
        e.click(0.0, 0.0, TOL);
        let _ = e.preview((f64::NAN, f64::INFINITY));
    }

    #[test]
    fn an_edge_is_named_and_marked_at_its_middle() {
        let edge = |points: &[(f64, f64)]| DrawnEdge {
            patch: "wall".into(),
            points: points.to_vec(),
        };
        assert_eq!(edge(&[(0.0, 0.0), (10.0, 4.0)]).middle(), Some((5.0, 2.0)));
        assert_eq!(
            edge(&[(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)]).middle(),
            Some((1.0, 1.0))
        );
        assert_eq!(edge(&[]).middle(), None);
    }

    #[test]
    fn the_canvas_maps_both_ways_with_the_same_scale_on_both_axes() {
        let c = Canvas::new(10.0, 20.0, 400.0, 200.0, (0.0, 400.0, 0.0, 100.0));
        // 400 mm across 400 points would be 1; 100 mm up 200 points would be 2: the smaller wins.
        assert!((c.millimetres(1.0) - 1.0).abs() < 1e-12);
        let (px, py) = c.to_screen(100.0, 25.0);
        let (x, y) = c.to_world(px, py);
        assert!((x - 100.0).abs() < 1e-9 && (y - 25.0).abs() < 1e-9);
        // Up in the drawing is up on the screen (smaller y), and the picture is centred.
        assert!(c.to_screen(0.0, 100.0).1 < c.to_screen(0.0, 0.0).1);
        assert!((c.to_screen(200.0, 50.0).0 - 210.0).abs() < 1e-9);
        assert!((c.to_screen(200.0, 50.0).1 - 120.0).abs() < 1e-9);
        // A view with no size does not divide by zero.
        let flat = Canvas::new(0.0, 0.0, 100.0, 100.0, (5.0, 5.0, 5.0, 5.0));
        assert!(flat.to_screen(5.0, 5.0).0.is_finite());
    }

    fn typed(e: &mut RegionEditor, lines: &[&str]) {
        for line in lines {
            e.command = (*line).to_owned();
            e.run_command();
            assert_eq!(e.problem, None, "{line}");
        }
    }

    #[test]
    fn a_closed_outline_can_be_typed() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["l", "0,0", "@123<0", "@0,61", "@-123,0", "0,0"]);
        assert_eq!(e.sketch().entities.len(), 4);
        assert_eq!(e.open_because(), None);
    }

    #[test]
    fn a_number_is_a_length_towards_the_pointer_and_a_circle_radius() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["l", "0,0"]);
        e.pointer = Some((0.0, 50.0));
        typed(&mut e, &["37", "", "c", "200,200", "12.5"]);
        let points = e.points();
        assert!(points.iter().any(|p| (p.0, p.1) == (0.0, 37.0)));
        assert!(points.iter().any(|p| (p.0, p.1) == (212.5, 200.0)));
    }

    #[test]
    fn object_snaps_catch_midpoints_and_crossings_and_trim_cuts_back_to_them() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["r", "0,0", "100,50", "l", "40,-10", "40,60", ""]);
        let hit = |x, y| e.snap_hit(x, y, 2.0).map(|h| (h.0, h.1, h.2));
        assert_eq!(hit(50.5, 0.5), Some((50.0, 0.0, SnapKind::Midpoint)));
        assert_eq!(hit(40.5, 49.5), Some((40.0, 50.0, SnapKind::Intersection)));
        e.set_tool(Tool::Trim);
        e.click(40.0, -5.0, 2.0);
        assert_eq!(e.problem, None);
        assert!(e.points().iter().all(|p| p.1 >= 0.0));
        e.set_tool(Tool::Line);
        e.cancel();
        e.command = "nonsense".to_owned();
        e.run_command();
        assert!(e.problem.is_some());
    }

    #[test]
    fn a_selected_outline_is_copied_mirrored_and_repeated() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["r", "0,0", "10,10", "copy"]);
        e.click(5.0, 0.0, 1.0);
        assert_eq!(e.selection.len(), 4);
        typed(&mut e, &["0,0", "30,0"]);
        assert_eq!(e.sketch().entities.len(), 8);
        typed(&mut e, &["mirror", "0,20", "10,20"]);
        assert_eq!(e.sketch().entities.len(), 12);
        e.set_tool(Tool::Array);
        e.array = (2, 2, 100.0, 100.0);
        typed(&mut e, &["0,0"]);
        assert_eq!(e.sketch().entities.len(), 24);
    }

    #[test]
    fn arcs_and_circles_go_through_three_points_and_an_offset_follows() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["circle3", "10,0", "0,10", "-10,0"]);
        assert!(
            e.points()
                .iter()
                .any(|p| p.0.abs() < 1e-9 && p.1.abs() < 1e-9)
        );
        e.set_tool(Tool::Offset);
        e.offset = 2.0;
        e.click(0.0, 20.0, 1.0);
        assert_eq!(e.problem, None);
        assert_eq!(e.sketch().entities.len(), 2);
    }

    #[test]
    fn a_window_takes_what_is_inside_and_a_crossing_what_it_touches() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["r", "0,0", "10,10"]);
        e.set_tool(Tool::Select);
        let drag = |e: &mut RegionEditor, from: (f64, f64), to: (f64, f64)| {
            e.selection.clear();
            e.begin_drag(from.0, from.1, 0.5);
            e.drag_to(to.0, to.1);
            e.end_drag();
            e.selection.len()
        };
        assert_eq!(drag(&mut e, (-5.0, -5.0), (15.0, 15.0)), 4);
        assert_eq!(drag(&mut e, (-5.0, -5.0), (5.0, 15.0)), 1);
        assert_eq!(drag(&mut e, (5.0, 15.0), (-5.0, -5.0)), 3);
    }

    #[test]
    fn rectangles_tangent_arcs_and_breaks_draw() {
        let mut e = RegionEditor::solid(Sketch::default());
        e.set_tool(Tool::Rectangle3);
        typed(&mut e, &["0,0", "10,10", "0,10"]);
        assert_eq!(e.sketch().entities.len(), 4);
        e.set_tool(Tool::Break);
        e.click(5.0, 5.0, 0.5);
        assert_eq!(e.problem, None);
        assert_eq!(e.sketch().entities.len(), 5);
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["l", "0,0", "10,0"]);
        e.set_tool(Tool::TangentArc);
        e.click(10.0, 0.0, 0.5);
        e.click(20.0, 10.0, 0.5);
        assert_eq!(e.sketch().entities.len(), 2);
        assert!(
            e.points()
                .iter()
                .any(|p| (p.0 - 10.0).abs() < 1e-9 && (p.1 - 10.0).abs() < 1e-9)
        );
    }

    #[test]
    fn a_saved_drawing_is_a_dxf_that_reads_back_with_its_edge_names() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["r", "0,0", "20,10"]);
        e.set_tool(Tool::Circle);
        typed(&mut e, &["10,5", "12,5"]);
        e.rename(0, "inlet").unwrap();
        let dir = tempfile::tempdir().unwrap();
        e.save(&dir.path().join("piece.vortia-sketch")).unwrap();
        let drawing = vortia_cad::dxf::read(&dir.path().join("piece.dxf")).unwrap();
        let ((x0, y0), (x1, y1)) = drawing.bounds().unwrap();
        assert!(x0.abs() < 1e-9 && y0.abs() < 1e-9);
        assert!((x1 - 20.0).abs() < 1e-9 && (y1 - 10.0).abs() < 1e-9);
        assert!(e.sketch().to_dxf().contains("\n8\ninlet\n"));
    }

    #[test]
    fn the_dimension_tool_takes_an_edge_or_two_points() {
        let mut e = RegionEditor::solid(Sketch::default());
        typed(&mut e, &["r", "0,0", "40,20"]);
        e.set_tool(Tool::Circle);
        typed(&mut e, &["20,10", "25,10"]);
        let before = e.dimensions().len();
        e.set_tool(Tool::Dimension);
        e.click(20.0, 0.0, 0.5);
        e.click(20.0, 15.0, 0.5);
        assert_eq!(e.problem, None);
        let added = e.dimensions().split_off(before);
        assert_eq!(added.len(), 2);
        let values: Vec<f64> = added.iter().map(|d| d.value).collect();
        assert!((values[0] - 40.0).abs() < 1e-9 && (values[1] - 5.0).abs() < 1e-9);
        e.set_dimension(added[0].index, 60.0).unwrap();
        let xs: Vec<f64> = e.sketch().points.iter().take(4).map(|p| p.x).collect();
        let width = xs.iter().copied().fold(f64::MIN, f64::max)
            - xs.iter().copied().fold(f64::MAX, f64::min);
        assert!((width - 60.0).abs() < 1e-6, "{width}");
    }
}
