// SPDX-License-Identifier: MIT OR Apache-2.0
//! Several layers of cells over a region, between a flat floor and a roof whose height may change
//! from place to place: the space between the two discs of an impeller, for one.

use vortia_core::Vec3;
use vortia_foamfile::{Dictionary, FaceList, RawPatch, RawPolyMesh};

use super::extrude::Extrusion;
use super::{Options, Region, invalid};
use crate::error::Result;

/// The layers over a region.
pub struct Stack<'a> {
    /// Where the layers start and end, as parts of the height: from 0 to 1.
    pub levels: &'a [f64],
    /// The height of the roof over a point of the region.
    pub height: &'a dyn Fn([f64; 2]) -> f64,
    /// The patches of the floor and the roof, with their kinds. One may have the name of a segment
    /// of the region: they are then one patch.
    pub patches: &'a [(&'a str, &'a str)],
    /// Which of them the floor and the roof of a cell belong to, from its middle.
    pub of: &'a dyn Fn([f64; 2]) -> usize,
}

/// Meshes the region and stacks the layers on it. The cells of the layer `k` of `n` cells each are
/// those from `k n` on, in the same order in every one.
pub fn stack(region: &Region, options: &Options, stack: &Stack) -> Result<RawPolyMesh> {
    let options = Options {
        extrusion: Extrusion::Planar { thickness: 1.0 },
        ..options.clone()
    };
    let rising = stack.levels.windows(2).all(|w| w.first() < w.get(1));
    let ends = [stack.levels.first(), stack.levels.last()] == [Some(&0.0), Some(&1.0)];
    if !(rising && ends) {
        return Err(invalid("the levels of the layers must rise from 0 to 1"));
    }
    let layers = stack.levels.len() - 1;
    let flat = super::mesh(region, &options)?;
    let cells = flat.owner.iter().max().map_or(0, |c| c + 1);
    if cells.saturating_mul(layers) > options.max_cells {
        return Err(invalid(format!(
            "the mesh would have {} cells, more than the {} allowed: make the size larger",
            cells.saturating_mul(layers),
            options.max_cells
        )));
    }

    // The flat mesh has the points in pairs, the floor's before the roof's.
    let plane: Vec<[f64; 2]> = flat.points.iter().step_by(2).map(|p| [p.x, p.y]).collect();
    let heights: Vec<f64> = plane.iter().map(|&p| (stack.height)(p)).collect();
    if !heights.iter().all(|h| h.is_finite() && *h > 0.0) {
        return Err(invalid("the height of the layers must be above zero"));
    }
    let mut points = Vec::with_capacity(plane.len() * stack.levels.len());
    for level in stack.levels {
        for (p, h) in plane.iter().zip(&heights) {
            points.push(Vec3::new(p[0], p[1], level * h));
        }
    }
    let raised = |f: usize, k: usize| -> Vec<usize> {
        let of = |&p: &usize| p / 2 + (k + p % 2) * plane.len();
        flat.faces.face(f).iter().map(of).collect()
    };
    // The outline of each cell, counter-clockwise from above: its face on the flat mesh's roof,
    // the first half of the last patch.
    let roof = flat.patches.last().map_or(0, |p| p.start_face);
    let outline = |c: usize, level: usize| -> Vec<usize> {
        let of = |&p: &usize| p / 2 + level * plane.len();
        flat.faces.face(roof + c).iter().map(of).collect()
    };

    let mut faces = FaceList {
        offsets: vec![0],
        points: Vec::new(),
    };
    let add = |faces: &mut FaceList, f: &[usize]| {
        faces.points.extend_from_slice(f);
        faces.offsets.push(faces.points.len());
    };
    let (mut owner, mut neighbour) = (Vec::new(), Vec::new());
    for k in 0..layers {
        // The faces to the side of a cell go to those after it in its layer, and the one above it
        // to the layer that follows.
        let mut sides = (flat.owner.iter().copied())
            .zip(flat.neighbour.iter().copied())
            .enumerate()
            .peekable();
        for c in 0..cells {
            while let Some((f, (_, n))) = sides.next_if(|(_, (o, _))| *o == c) {
                add(&mut faces, &raised(f, k));
                owner.push(c + k * cells);
                neighbour.push(n + k * cells);
            }
            if k + 1 < layers {
                add(&mut faces, &outline(c, k + 1));
                owner.push(c + k * cells);
                neighbour.push(c + (k + 1) * cells);
            }
        }
    }

    // The patches of the region, then those of the floor and the roof that are not one of them.
    let around = flat.patches.len().saturating_sub(1);
    let of_region = flat.patches.get(..around).unwrap_or_default();
    let mut names: Vec<(&str, &str)> = (of_region.iter())
        .map(|p| (p.name.as_str(), p.kind.as_str()))
        .collect();
    for &(name, kind) in stack.patches {
        if names.iter().all(|n| n.0 != name) {
            names.push((name, kind));
        }
    }
    let ends: Vec<Option<&str>> = (0..cells)
        .map(|c| {
            let face = outline(c, 0);
            let n = face.len().max(1) as f64;
            let middle = (face.iter())
                .filter_map(|&p| plane.get(p))
                .fold([0.0; 2], |m, p| [m[0] + p[0] / n, m[1] + p[1] / n]);
            stack.patches.get((stack.of)(middle)).map(|p| p.0)
        })
        .collect();
    if ends.contains(&None) {
        return Err(invalid("the floor of a cell has no patch"));
    }
    let mut patches = Vec::new();
    for (name, kind) in names {
        let start_face = owner.len();
        if let Some(p) = of_region.iter().find(|p| p.name == name) {
            for k in 0..layers {
                for f in p.start_face..p.start_face + p.n_faces {
                    add(&mut faces, &raised(f, k));
                    owner.push(flat.owner.get(f).copied().unwrap_or(0) + k * cells);
                }
            }
        }
        for (level, top) in [(0, false), (layers, true)] {
            for c in (0..cells).filter(|&c| ends.get(c) == Some(&Some(name))) {
                let mut face = outline(c, level);
                if !top {
                    face.reverse();
                }
                add(&mut faces, &face);
                owner.push(c + if top { (layers - 1) * cells } else { 0 });
            }
        }
        if owner.len() > start_face {
            patches.push(RawPatch {
                name: name.to_owned(),
                kind: kind.to_owned(),
                start_face,
                n_faces: owner.len() - start_face,
                groups: Vec::new(),
                dict: Dictionary::new(),
            });
        }
    }
    Ok(RawPolyMesh {
        points,
        faces,
        owner,
        neighbour,
        patches,
        ..RawPolyMesh::default()
    })
}
