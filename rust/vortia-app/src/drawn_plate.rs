// SPDX-License-Identifier: GPL-3.0-or-later
//! A plate the person draws, for the Heat and Stress pages: the sketch of the outline (millimetres)
//! read as a region of the plane (metres), the lines its edge names make, and which of them run
//! along an axis. Nothing here needs a window.

use crate::region_editor::RegionEditor;
use vortia_mesh::tri2d::{Region, Segment};
use vortia_sketch::{Loops, Sketch, templates};

/// A millimetre in metres.
const MM: f64 = 1e-3;
/// The most boundary lines a drawn plate may have: each one is a row the person edits.
pub const MAX_LINES: usize = 24;

/// What the person can start a drawing from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Rectangle,
    RectangleWithHole,
    LShape,
    Blank,
}

impl Start {
    pub const ALL: [Start; 4] = [
        Start::Rectangle,
        Start::RectangleWithHole,
        Start::LShape,
        Start::Blank,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Start::Rectangle => "Rectangle",
            Start::RectangleWithHole => "Rectangle with a hole",
            Start::LShape => "L shape",
            Start::Blank => "Blank",
        }
    }

    /// The sketch to start from, in millimetres.
    pub fn sketch(self) -> Sketch {
        match self {
            Start::Rectangle => templates::plate(400.0, 300.0),
            Start::RectangleWithHole => {
                templates::plate_with_hole(400.0, 300.0, 60.0, 200.0, 150.0)
            }
            Start::LShape => templates::l_plate(400.0, 300.0, 160.0, 120.0),
            Start::Blank => Sketch::default(),
        }
    }
}

/// The outline being drawn on a plate page: the sketch editor, and whether it is on show instead
/// of the results.
#[derive(Clone, Debug)]
pub struct Draft {
    pub editor: RegionEditor,
    pub editing: bool,
}

impl Draft {
    /// The draft of a saved drawing, shut so the results show.
    pub fn of(sketch: &Sketch) -> Self {
        Self {
            editor: RegionEditor::solid(sketch.clone()),
            editing: false,
        }
    }

    /// A draft started from `start`, open for editing.
    pub fn new(start: Start) -> Self {
        Self {
            editor: RegionEditor::solid(start.sketch()),
            editing: true,
        }
    }

    /// Hands the sketch to the setup whenever it reads as a closed outline: an outline that is
    /// open or refused leaves the last good one in place, so the results stay on screen.
    pub fn sync(&self, drawn: &mut Option<Sketch>) {
        let sketch = self.editor.sketch();
        if drawn.as_ref() != Some(sketch) && loops(sketch).is_ok() {
            *drawn = Some(sketch.clone());
        }
    }
}

/// How a line lies, for the conditions that need a direction (a roller slides along its side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lie {
    /// Every edge of the line runs along x.
    Horizontal,
    /// Every edge of the line runs along y.
    Vertical,
    /// Anything else: curved, inclined or both.
    Free,
}

/// The sketch as loops, the first the outer boundary and the others holes, in millimetres.
pub fn loops(sketch: &Sketch) -> Result<Loops, String> {
    sketch.loops(5.0).map_err(|e| e.to_string())
}

/// The names of the boundary lines, in the order they first appear along the loops.
pub fn names(loops: &Loops) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for edge in loops.iter().flatten() {
        if !out.contains(&edge.patch) {
            out.push(edge.patch.clone());
        }
    }
    out
}

/// The region the mesher cuts, in metres.
pub fn region(loops: &Loops) -> Region {
    Region {
        loops: loops
            .iter()
            .map(|l| {
                l.iter()
                    .map(|e| Segment {
                        points: e.points.iter().map(|p| [p.0 * MM, p.1 * MM]).collect(),
                        patch: e.patch.clone(),
                        kind: "patch".to_owned(),
                        size: None,
                    })
                    .collect()
            })
            .collect(),
    }
}

/// The box of the outline in metres, `[x0, y0, x1, y1]`.
pub fn bounds(loops: &Loops) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    for p in loops.iter().flatten().flat_map(|e| e.points.iter()) {
        let (x, y) = (p.0 * MM, p.1 * MM);
        b = Some(match b {
            None => [x, y, x, y],
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        });
    }
    b
}

/// How the line `name` lies: along an axis only when every edge of it does.
pub fn lie(loops: &Loops, name: &str) -> Lie {
    let mut found: Option<Lie> = None;
    for edge in loops.iter().flatten().filter(|e| e.patch == name) {
        let here = match edge.points.as_slice() {
            [a, b] if (a.1 - b.1).abs() <= 1e-9 * a.1.abs().max(1.0) => Lie::Horizontal,
            [a, b] if (a.0 - b.0).abs() <= 1e-9 * a.0.abs().max(1.0) => Lie::Vertical,
            _ => Lie::Free,
        };
        found = match (found, here) {
            (None, h) => Some(h),
            (Some(f), h) if f == h => Some(f),
            _ => Some(Lie::Free),
        };
    }
    found.unwrap_or(Lie::Free)
}

/// The size of the triangles along the boundary, in metres, for a plate of this box.
pub fn mesh_size(bounds: [f64; 4], cells: f64) -> f64 {
    let [x0, y0, x1, y1] = bounds;
    ((x1 - x0).max(y1 - y0) / cells.max(1.0)).max(1e-6)
}

/// Keeps the conditions of the lines that are still there, gives the new ones `default`, and
/// drops the ones whose line is gone, in the order of `names`.
pub fn reconcile<T: Copy + PartialEq>(
    conditions: &mut Vec<(String, T)>,
    names: &[String],
    default: T,
) {
    let next: Vec<(String, T)> = names
        .iter()
        .map(|n| {
            let kept = conditions.iter().find(|(c, _)| c == n).map(|(_, v)| *v);
            (n.clone(), kept.unwrap_or(default))
        })
        .collect();
    if *conditions != next {
        *conditions = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rectangle_has_four_lines_and_a_box_in_metres() {
        let mut s = Start::Rectangle.sketch();
        s.solve().unwrap();
        let l = loops(&s).unwrap();
        assert_eq!(names(&l), ["bottom", "right", "top", "left"]);
        let b = bounds(&l).unwrap();
        assert!(
            (b[2] - 0.4).abs() < 1e-9 && (b[3] - 0.3).abs() < 1e-9,
            "{b:?}"
        );
        assert_eq!(lie(&l, "bottom"), Lie::Horizontal);
        assert_eq!(lie(&l, "left"), Lie::Vertical);
    }

    #[test]
    fn a_hole_is_a_line_that_lies_free() {
        let mut s = Start::RectangleWithHole.sketch();
        s.solve().unwrap();
        let l = loops(&s).unwrap();
        assert_eq!(names(&l).last().map(String::as_str), Some("hole"));
        assert_eq!(lie(&l, "hole"), Lie::Free);
        assert_eq!(region(&l).loops.len(), 2);
    }

    #[test]
    fn two_edges_with_one_name_make_one_line() {
        let mut s = Start::LShape.sketch();
        s.solve().unwrap();
        // Name the two sides of the notch alike: they are one line, which lies free.
        let notch: Vec<usize> = s
            .names
            .iter()
            .filter(|(_, n)| n.starts_with("notch"))
            .map(|(i, _)| *i)
            .collect();
        for i in notch {
            s.name(i, "step");
        }
        let l = loops(&s).unwrap();
        assert_eq!(names(&l).iter().filter(|n| *n == "step").count(), 1);
        assert_eq!(lie(&l, "step"), Lie::Free);
    }

    #[test]
    fn the_conditions_follow_the_names() {
        let mut c = vec![("a".to_owned(), 1), ("b".to_owned(), 2)];
        reconcile(&mut c, &["b".to_owned(), "c".to_owned()], 0);
        assert_eq!(c, vec![("b".to_owned(), 2), ("c".to_owned(), 0)]);
    }

    #[test]
    fn an_open_outline_says_why() {
        let mut s = Sketch::default();
        let a = s.point(0.0, 0.0);
        let b = s.point(1.0, 0.0);
        s.line(a, b);
        assert!(loops(&s).is_err());
    }
}
