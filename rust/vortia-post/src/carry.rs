// SPDX-License-Identifier: MIT OR Apache-2.0
//! Starts a case from the solution of another, on another mesh of the same place: what OpenFOAM
//! does with `mapFields` and Fluent with its interpolation files.

use std::cmp::Ordering;
use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::{Data, Field, FieldValue};

use crate::case::Case;
use crate::error::{PostError, Result};

/// How many cells a walk towards a point may go through.
const WALK: usize = 50;

/// What [`carry`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    /// The time the values are of.
    pub from: String,
    /// The one they start.
    pub into: String,
    pub fields: Vec<String>,
    pub cells: usize,
    /// How many of the cells are outside the other mesh, and have what its nearest one has.
    pub outside: usize,
}

/// Gives each cell of `to`, which is not solved yet, what the cell of `from` at its centre holds
/// at `time`, or the last one. The fields are those both have, and the conditions on the patches
/// stay as they were.
pub fn carry(from: &Path, time: Option<&str>, to: &Path) -> Result<Carried> {
    let time = match time {
        Some(time) => time.to_owned(),
        None => latest(from)?,
    };
    let into = latest(to)?;
    let source = Case::open_at(from, &time)?;
    let target = Case::open_at(to, &into)?;
    let started = target.times()?.len() > 1;
    if started || target.path().join(&into).join("phi").exists() {
        return Err(PostError::Invalid(format!(
            "{} is already solved up to {into}: only a case that has not started can take the fields of another",
            to.display()
        )));
    }
    let known = source.field_names(&time)?;
    let fields: Vec<String> = (target.field_names(&into)?.into_iter())
        .filter(|name| known.contains(name))
        .collect();
    if fields.is_empty() {
        return Err(PostError::Invalid(
            "the two cases have no field in common".into(),
        ));
    }
    let (places, outside) = places(&source, &target);
    // All of them before any is written, so that one that cannot be taken changes nothing.
    let mut ready: Vec<Box<dyn Fn() -> Result<()>>> = Vec::new();
    for name in &fields {
        let pair = |case: &Case, time: &str| case.field_file(time, name);
        let ((old, class), (new, same)) = (pair(&source, &time)?, pair(&target, &into)?);
        if class != same {
            return Err(PostError::Invalid(format!(
                "{name} is a {class} in one case and a {same} in the other"
            )));
        }
        ready.push(if class == "volVectorField" {
            taken::<Vec3>((&source, &old), (&target, &new), &places, &into)?
        } else {
            taken::<f64>((&source, &old), (&target, &new), &places, &into)?
        });
    }
    for write in ready {
        write()?;
    }
    Ok(Carried {
        from: time,
        into,
        fields,
        cells: places.len(),
        outside,
    })
}

fn latest(case: &Path) -> Result<String> {
    let last = vortia_fields::latest(case)?;
    last.map(|t| t.name)
        .ok_or_else(|| PostError::Invalid(format!("{} has no time directories", case.display())))
}

fn taken<T: FieldValue + 'static>(
    (source, old): (&Case, &Path),
    (target, new): (&Case, &Path),
    places: &[usize],
    into: &str,
) -> Result<Box<dyn Fn() -> Result<()>>> {
    let (old, values) = source.read_field::<T>(old)?;
    let mut field = Field::<T>::read(new)?;
    if old.dimensions != field.dimensions {
        return Err(PostError::Invalid(format!(
            "{} has other dimensions in each case: one may be of a gas and the other of a liquid",
            field.name
        )));
    }
    field.internal = Data::NonUniform(
        (places.iter())
            .map(|&c| values.get(c).copied().unwrap_or_default())
            .collect(),
    );
    let (case, into) = (target.path().to_owned(), into.to_owned());
    Ok(Box::new(move || Ok(field.write(&case, &into)?)))
}

/// The cell of `source` each one of `target` is in, or the nearest, and how many are in none.
fn places(source: &Case, target: &Case) -> (Vec<usize>, usize) {
    let centres = &source.geometry().cell_centres;
    let tree = Tree::new(centres);
    let mut outside = 0;
    let places = (target.geometry().cell_centres.iter())
        .map(|&at| {
            let nearest = tree.nearest(centres, at);
            source.walk(nearest, at).unwrap_or_else(|| {
                outside += 1;
                nearest
            })
        })
        .collect();
    (places, outside)
}

/// Points halved again and again, each time along the longest side of those that are left.
struct Tree {
    /// The point that halves each range is in the middle of it.
    order: Vec<usize>,
    /// The side that range was halved along, by its middle.
    along: Vec<u8>,
}

fn side(v: Vec3, along: u8) -> f64 {
    match along {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

impl Tree {
    fn new(points: &[Vec3]) -> Self {
        let mut order: Vec<usize> = (0..points.len()).collect();
        let mut along = vec![0; points.len()];
        let at = |i: usize| points.get(i).copied().unwrap_or_default();
        let mut ranges = vec![(0, points.len())];
        while let Some((from, to)) = ranges.pop() {
            let Some(part) = order.get_mut(from..to).filter(|p| p.len() > 1) else {
                continue;
            };
            let long = |a: u8| {
                let (mut low, mut high) = (f64::MAX, f64::MIN);
                for v in part.iter().map(|&i| side(at(i), a)) {
                    low = low.min(v);
                    high = high.max(v);
                }
                high - low
            };
            let longest = (0..3u8).max_by(|&a, &b| long(a).total_cmp(&long(b)));
            let longest = longest.unwrap_or(0);
            let middle = part.len() / 2;
            part.select_nth_unstable_by(middle, |&a, &b| {
                side(at(a), longest).total_cmp(&side(at(b), longest))
            });
            let middle = from + middle;
            if let Some(a) = along.get_mut(middle) {
                *a = longest;
            }
            ranges.extend([(from, middle), (middle + 1, to)]);
        }
        Self { order, along }
    }

    fn nearest(&self, points: &[Vec3], at: Vec3) -> usize {
        let (mut best, mut least) = (0, f64::MAX);
        // Each range with how far, squared, its side of the cut is at least.
        let mut ranges = vec![(0, self.order.len(), 0.0)];
        while let Some((from, to, away)) = ranges.pop() {
            if from >= to || away >= least {
                continue;
            }
            let middle = from + (to - from) / 2;
            let (Some(&i), Some(&along)) = (self.order.get(middle), self.along.get(middle)) else {
                continue;
            };
            let point = points.get(i).copied().unwrap_or_default();
            let gap = point - at;
            let distance = gap.dot(gap);
            if distance.total_cmp(&least) == Ordering::Less {
                (best, least) = (i, distance);
            }
            let past = side(at, along) - side(point, along);
            let (near, far) = if past < 0.0 {
                ((from, middle), (middle + 1, to))
            } else {
                ((middle + 1, to), (from, middle))
            };
            ranges.push((far.0, far.1, past * past));
            ranges.push((near.0, near.1, away));
        }
        best
    }
}

impl Case {
    /// The cell `point` is in, going towards it from `start` through the face it is farthest
    /// beyond.
    fn walk(&self, start: usize, point: Vec3) -> Option<usize> {
        let mut cell = start;
        for _ in 0..WALK {
            if self.contains(cell, point) {
                return Some(cell);
            }
            let beyond = |&f: &usize| {
                let owner = *self.mesh().owner().get(f)?;
                let other = *self.mesh().neighbour().get(f)?;
                let area = *self.geometry().face_areas.get(f)?;
                let out = (point - *self.geometry().face_centres.get(f)?).dot(area) / area.norm();
                let (out, next) = if owner == cell {
                    (out, other)
                } else {
                    (-out, owner)
                };
                (out > 0.0).then_some((out, next))
            };
            let faces = self.cell_faces.get(cell)?;
            cell = (faces.iter().filter_map(beyond))
                .max_by(|a, b| a.0.total_cmp(&b.0))?
                .1;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_finds_the_nearest_point() {
        // Scattered, with some in a plane and some twice.
        let mut seed = 7_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 40) as f64 / (1u64 << 24) as f64
        };
        let mut points: Vec<Vec3> = (0..300)
            .map(|i| Vec3::new(next(), 3.0 * next(), if i % 2 == 0 { 0.5 } else { next() }))
            .collect();
        points.extend_from_within(..20);
        let tree = Tree::new(&points);
        for _ in 0..200 {
            let at = Vec3::new(2.0 * next() - 0.5, 3.0 * next(), next());
            let away = |i: usize| (points[i] - at).norm();
            let least = (0..points.len()).map(away).fold(f64::MAX, f64::min);
            assert_eq!(away(tree.nearest(&points, at)), least);
        }
    }
}
