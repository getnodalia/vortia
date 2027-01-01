// SPDX-License-Identifier: MIT OR Apache-2.0
//! Meshes made of rings about an axis, all cut at the same angles and levels, with some of the
//! blocks left out for what stands in the fluid.

use std::f64::consts::PI;

use crate::error::{CaseError, Result};
use crate::files::header;

/// A `blockMeshDict` as it is drawn.
#[derive(Default)]
pub(crate) struct Drawing {
    points: String,
    n_points: usize,
    blocks: String,
    arcs: String,
    /// The faces of each patch, as the patches are met.
    patches: Vec<(&'static str, Vec<String>)>,
}

impl Drawing {
    fn point(&mut self, [x, y, z]: [f64; 3]) -> usize {
        self.points.push_str(&format!("    ({x} {y} {z})\n"));
        self.n_points += 1;
        self.n_points - 1
    }

    fn arc(&mut self, [from, to]: [usize; 2], [x, y, z]: [f64; 3]) {
        self.arcs
            .push_str(&format!("    arc {from} {to} ({x} {y} {z})\n"));
    }

    fn face(&mut self, patch: &'static str, corners: &str) {
        let face = format!("({corners})");
        match self.patches.iter_mut().find(|p| p.0 == patch) {
            Some((_, faces)) => faces.push(face),
            None => self.patches.push((patch, vec![face])),
        }
    }

    /// The file. `kinds` are the patches there may be, in their order.
    pub(crate) fn dict(&self, kinds: &[(&'static str, &'static str)]) -> String {
        let mut dict = format!(
            "{}vertices\n(\n{});\n\nblocks\n(\n{});\n\nedges\n(\n{});\n\nboundary\n(\n",
            header("dictionary", "", "blockMeshDict"),
            self.points,
            self.blocks,
            self.arcs
        );
        for (name, kind) in kinds {
            if let Some((_, faces)) = self.patches.iter().find(|p| p.0 == *name) {
                dict.push_str(&format!(
                    "    {name}\n    {{\n        type {kind};\n        faces ({});\n    }}\n",
                    faces.join(" ")
                ));
            }
        }
        dict.push_str(");\n");
        dict
    }
}

/// The cells along one side of a block: the parts it is made of, each with the length it takes of
/// the whole, its cells and how many times longer the last is than the first.
#[derive(Clone)]
pub(crate) struct Spread {
    parts: Vec<(f64, usize, f64)>,
}

impl Spread {
    /// Cells of one size.
    pub(crate) fn even(cells: usize) -> Self {
        Self {
            parts: vec![(1.0, cells, 1.0)],
        }
    }

    pub(crate) fn cells(&self) -> usize {
        self.parts.iter().map(|p| p.1).sum()
    }

    /// The same with more cells, those between the walls first.
    pub(crate) fn with(mut self, cells: usize) -> Self {
        let more = cells.saturating_sub(self.cells());
        let free = self.parts.iter().position(|p| p.2 == 1.0);
        let n = self.parts.len().max(1);
        for (i, part) in self.parts.iter_mut().enumerate() {
            part.1 += match free {
                Some(free) if free == i => more,
                Some(_) => 0,
                None => more / n + usize::from(i < more % n),
            };
        }
        self
    }

    fn grading(&self) -> String {
        if let [(_, _, ratio)] = self.parts[..] {
            return ratio.to_string();
        }
        let cells = self.cells() as f64;
        let parts: Vec<String> = (self.parts.iter())
            .map(|(l, n, ratio)| format!("({l} {} {ratio})", *n as f64 / cells))
            .collect();
        format!("({})", parts.join(" "))
    }
}

/// The rings, the angles and the levels the blocks of a mesh are cut at, and what stands in them.
pub(crate) struct Blocks<'a> {
    pub(crate) radii: &'a [f64],
    pub(crate) levels: &'a [f64],
    pub(crate) rings: &'a [Spread],
    pub(crate) sectors: &'a [Spread],
    pub(crate) layers: &'a [Spread],
    /// Which of the radii has its cells all as wide, whatever they are at the others.
    pub(crate) even: Option<usize>,
    /// The wall a block is part of, by sector, ring and layer. `None` is fluid.
    pub(crate) solid: &'a dyn Fn(usize, usize, usize) -> Option<&'static str>,
    /// The zone a block is of, by ring and layer.
    pub(crate) zone: &'a dyn Fn(usize, usize) -> &'static str,
    /// The angle of a cut at a radius and a height.
    pub(crate) angle: &'a dyn Fn(usize, f64, f64) -> f64,
    /// What is inside the first ring, when it does not start at the axis.
    pub(crate) inside: Option<&'static str>,
    /// What is past the last one.
    pub(crate) outside: &'static str,
    /// What is under the first layer and over the last.
    pub(crate) below: &'static str,
    pub(crate) above: &'static str,
    /// What the sectors add up to, in radians, when that is not a whole turn, and its two sides.
    pub(crate) part: Option<(f64, [&'static str; 2])>,
}

impl Blocks<'_> {
    /// Adds the blocks of fluid to a drawing.
    pub(crate) fn draw(&self, drawing: &mut Drawing) {
        let (n_cuts, n_rings, n_layers) = (self.sectors.len(), self.rings.len(), self.layers.len());
        let what = |k: usize, i: usize, j: usize| (self.solid)(k % n_cuts, i, j);
        // The vertices some block has, numbered as they are met.
        let mut numbers = std::collections::HashMap::new();
        // After the last sector comes the first, a turn away or what they add up to.
        let angle = |k: usize, r: f64, z: f64| {
            let past = if k < n_cuts {
                0.0
            } else {
                self.part.map_or(2.0 * PI, |p| p.0)
            };
            (self.angle)(k % n_cuts, r, z) + past
        };
        let mut at = |drawing: &mut Drawing, k: usize, i: usize, j: usize| {
            let r = self.radii.get(i).copied().unwrap_or(0.0);
            // The cuts all meet at the axis, and the last with the first after a whole turn.
            let k = match self.part {
                _ if r <= 0.0 => 0,
                None => k % n_cuts,
                Some(_) => k,
            };
            *numbers.entry((k, i, j)).or_insert_with(|| {
                let z = self.levels.get(j).copied().unwrap_or(0.0);
                let a = angle(k, r, z);
                drawing.point([r * a.cos(), r * a.sin(), z])
            })
        };
        for (k, sector) in self.sectors.iter().enumerate() {
            for (i, ring) in self.rings.iter().enumerate() {
                for (j, layer) in self.layers.iter().enumerate() {
                    if what(k, i, j).is_some() {
                        continue;
                    }
                    let mut corners = [(0, 0), (1, 0), (1, 1), (0, 1)]
                        .map(|(a, b)| [0, 1].map(|c| at(drawing, k + b, i + a, j + c)));
                    let text = |v: [usize; 4]| v.map(|v| v.to_string()).join(" ");
                    let (bottom, top) = (text(corners.map(|c| c[0])), text(corners.map(|c| c[1])));
                    let zone = (self.zone)(i, j);
                    let around = |i: usize| {
                        if self.even == Some(i) {
                            "1".to_owned()
                        } else {
                            sector.grading()
                        }
                    };
                    let (inner, outer) = (around(i), around(i + 1));
                    let (along, up) = (ring.grading(), layer.grading());
                    let grading = if inner == outer {
                        format!("simpleGrading ({along} {inner} {up})")
                    } else {
                        format!(
                            "edgeGrading ({along} {along} {along} {along} {inner} {outer} {outer} {inner} {up} {up} {up} {up})"
                        )
                    };
                    drawing.blocks.push_str(&format!(
                        "    hex ({bottom} {top}) {zone} ({} {} {}) {grading}\n",
                        ring.cells(),
                        sector.cells(),
                        layer.cells(),
                    ));
                    let [before, after] =
                        [0, 1].map(|n| self.part.and_then(|p| p.1.get(n).copied()));
                    // The four sides, from the one towards the axis on, each with what is past it.
                    let past = [
                        if i > 0 {
                            what(k, i - 1, j)
                        } else {
                            self.inside
                        },
                        what(k + n_cuts - 1, i, j).or(before.filter(|_| k == 0)),
                        if i + 1 < n_rings {
                            what(k, i + 1, j)
                        } else {
                            Some(self.outside)
                        },
                        what(k + 1, i, j).or(after.filter(|_| k + 1 == n_cuts)),
                    ];
                    corners.rotate_right(1);
                    let mut walls = Vec::new();
                    for (n, wall) in past.into_iter().enumerate() {
                        if let (Some(wall), Some(a), Some(b)) =
                            (wall, corners.get(n), corners.get((n + 1) % 4))
                        {
                            walls.push((wall, text([a[0], b[0], b[1], a[1]])));
                        }
                    }
                    let under = if j > 0 {
                        what(k, i, j - 1)
                    } else {
                        Some(self.below)
                    };
                    let over = if j + 1 < n_layers {
                        what(k, i, j + 1)
                    } else {
                        Some(self.above)
                    };
                    walls.extend(under.map(|w| (w, bottom)));
                    walls.extend(over.map(|w| (w, top)));
                    for (wall, face) in walls {
                        drawing.face(wall, &face);
                    }
                }
            }
        }
        // The sides that follow a ring, where there is fluid around them.
        for k in 0..n_cuts {
            for (i, &r) in self.radii.iter().enumerate().filter(|(_, r)| **r > 0.0) {
                for (j, &z) in self.levels.iter().enumerate() {
                    let middle = 0.5 * (angle(k, r, z) + angle(k + 1, r, z));
                    let fluid = [(i.checked_sub(1), j), (Some(i), j)]
                        .into_iter()
                        .flat_map(|(ring, j)| [(ring, j.checked_sub(1)), (ring, Some(j))])
                        .any(|b| match b {
                            (Some(i), Some(j)) if i < n_rings && j < n_layers => {
                                what(k, i, j).is_none()
                            }
                            _ => false,
                        });
                    if fluid {
                        let ends = [at(drawing, k, i, j), at(drawing, k + 1, i, j)];
                        drawing.arc(ends, [r * middle.cos(), r * middle.sin(), z]);
                    }
                }
            }
        }
        // And those that go up it, where the cuts lean.
        let last = if self.part.is_some() {
            n_cuts + 1
        } else {
            n_cuts
        };
        for k in 0..last {
            let beside: Vec<usize> = match self.part {
                None => vec![(k + n_cuts - 1) % n_cuts, k],
                Some(_) => (k.checked_sub(1).into_iter())
                    .chain((k < n_cuts).then_some(k))
                    .collect(),
            };
            for (i, &r) in self.radii.iter().enumerate().filter(|(_, r)| **r > 0.0) {
                for (j, z) in self.levels.windows(2).enumerate() {
                    let &[low, high] = z else { continue };
                    if (angle(k, r, high) - angle(k, r, low)).abs() < 1.0e-9 {
                        continue;
                    }
                    let rings = [i.checked_sub(1), (i < n_rings).then_some(i)];
                    let fluid = (beside.iter())
                        .any(|&k| rings.iter().flatten().any(|&i| what(k, i, j).is_none()));
                    if fluid {
                        let middle = 0.5 * (low + high);
                        let a = angle(k, r, middle);
                        let ends = [at(drawing, k, i, j), at(drawing, k, i, j + 1)];
                        drawing.arc(ends, [r * a.cos(), r * a.sin(), middle]);
                    }
                }
            }
        }
    }
}

/// Spreads cells over `length`: of the size given at the ends that are walls, each cell
/// `growth` times the one before up to `largest`.
pub(crate) fn spread(
    length: f64,
    ends: [Option<f64>; 2],
    largest: f64,
    growth: f64,
) -> Result<Spread> {
    // What there is for each end to grow in: half the way when both are walls.
    let room = if ends.iter().all(Option::is_some) {
        0.5 * length
    } else {
        length
    };
    // The cells from a wall until they are as large as they may be: how many, over what length and
    // how many times larger the last is.
    let from_wall = |first: f64| {
        let (mut n, mut size, mut total) = (0_usize, first.min(largest), 0.0);
        let start = size;
        while total < room && n < 1000 {
            total += size;
            n += 1;
            if size * growth > largest {
                break;
            }
            size *= growth;
        }
        let last = start * growth.powi(i32::try_from(n).unwrap_or(1).saturating_sub(1));
        (n, total.min(room), last / start)
    };
    let [near, far] = ends.map(|e| e.map(from_wall));
    let taken: f64 = [near, far].iter().flatten().map(|w| w.1).sum();
    let left = length - taken;
    let mut sections = Vec::new();
    if let Some((n, l, ratio)) = near {
        sections.push((l, n, ratio));
    }
    if left > 0.25 * largest || sections.is_empty() && far.is_none() {
        sections.push((left, (left / largest).ceil().max(1.0) as usize, 1.0));
    } else if let Some(s) = sections.first_mut() {
        s.0 += left.max(0.0);
    }
    if let Some((n, l, ratio)) = far {
        sections.push((l, n, 1.0 / ratio));
    }
    let cells: usize = sections.iter().map(|s| s.1).sum();
    if cells < 2 {
        return Ok(Spread::even(2));
    }
    if cells > 100_000 {
        return Err(CaseError::Invalid(
            "the cells at the walls are too thin for this tank: raise y-plus".into(),
        ));
    }
    let parts = sections
        .into_iter()
        .map(|(l, n, ratio)| (l / length, n, ratio));
    Ok(Spread {
        parts: parts.collect(),
    })
}
