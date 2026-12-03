// SPDX-License-Identifier: GPL-3.0-or-later
//! Loops of named segments for the common shapes, in the form the mesher takes.

use vortia_mesh::tri2d::Segment;

fn segment(points: Vec<[f64; 2]>, patch: &str) -> Segment {
    Segment {
        points,
        patch: patch.to_owned(),
        kind: "patch".to_owned(),
        size: None,
    }
}

/// A rectangle, counter-clockwise from its lower left, as four segments named from the
/// bottom, right, top and left sides.
pub fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64, names: [&str; 4]) -> Vec<Segment> {
    let [bottom, right, top, left] = names;
    vec![
        segment(vec![[x0, y0], [x1, y0]], bottom),
        segment(vec![[x1, y0], [x1, y1]], right),
        segment(vec![[x1, y1], [x0, y1]], top),
        segment(vec![[x0, y1], [x0, y0]], left),
    ]
}

/// A circle of `n` chords (at least 8), one segment, counter-clockwise for an outer boundary
/// and clockwise for a hole.
pub fn circle(cx: f64, cy: f64, radius: f64, name: &str, n: usize, hole: bool) -> Vec<Segment> {
    let n = n.max(8);
    let mut points: Vec<[f64; 2]> = (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            [cx + radius * a.cos(), cy + radius * a.sin()]
        })
        .collect();
    if hole {
        points.reverse();
    }
    points.push(points.first().copied().unwrap_or([cx, cy]));
    vec![segment(points, name)]
}

/// A closed polygon as one segment per side, all with the same name.
pub fn polygon(points: &[[f64; 2]], name: &str) -> Vec<Segment> {
    let n = points.len();
    (0..n)
        .filter_map(|i| {
            let a = points.get(i).copied()?;
            let b = points.get((i + 1) % n).copied()?;
            Some(segment(vec![a, b], name))
        })
        .collect()
}
