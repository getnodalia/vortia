// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mean of a field around the axis of a rotor, along a line: what a probe that stands still
//! beside the blades reads once many of them have gone by, which is how the velocities of stirred
//! tanks are measured and published.
//!
//! Each point of the line is swept once about the axis and its circle sampled at equal angles,
//! with the value of the cell around each point. Of a case that solves one of the parts that
//! repeat around the axis, the points of the others fall outside the mesh, and the mean of that
//! part is that of them all.

use std::f64::consts::PI;
use std::fmt::Write as _;

use vortia_core::Vec3;

use crate::case::{Case, FieldValues, MAX_LINE_POINTS};
use crate::error::{PostError, Result};

/// Points on each circle: half a degree apart.
const ANGLES: usize = 720;

/// The mean over the circle one point of the line makes.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    /// Distance from the line's start.
    pub distance: f64,
    /// The point of the line.
    pub point: Vec3,
    /// How far it is from the axis.
    pub radius: f64,
    /// How far it is along the axis, from the point the rotor turns about.
    pub height: f64,
    /// A scalar, or how fast it goes away from the axis, around it in the sense the rotor turns,
    /// and along it. Empty where the circle meets no fluid.
    pub value: Vec<f64>,
}

/// The means along a line.
#[derive(Debug, Clone, PartialEq)]
pub struct Around {
    /// Whether what is averaged is a vector.
    pub vector: bool,
    pub rings: Vec<Ring>,
}

impl Around {
    /// One row per point of the line.
    pub fn csv(&self, field: &str) -> String {
        let mut out = String::from("distance,radius,height");
        if self.vector {
            for part in ["radial", "around", "axial"] {
                let _ = write!(out, ",{field}_{part}");
            }
        } else {
            let _ = write!(out, ",{field}");
        }
        out.push('\n');
        for r in &self.rings {
            let _ = write!(out, "{:e},{:e},{:e}", r.distance, r.radius, r.height);
            for k in 0..if self.vector { 3 } else { 1 } {
                out.push(',');
                if let Some(v) = r.value.get(k) {
                    let _ = write!(out, "{v:e}");
                }
            }
            out.push('\n');
        }
        out
    }
}

/// A cell, where its centre is from the axis and along it, and the sphere that holds it.
struct Held {
    cell: usize,
    centre: Vec3,
    away: f64,
    along: f64,
    reach: f64,
}

impl Case {
    /// The means of a field around the axis of the case's rotor at `points` points of the line
    /// from `start` to `end`, the ends included.
    pub fn around_axis(
        &self,
        time: &str,
        name: &str,
        start: Vec3,
        end: Vec3,
        points: usize,
    ) -> Result<Around> {
        if points == 0 || points > MAX_LINE_POINTS {
            return Err(PostError::Invalid(format!(
                "a line takes between 1 and {MAX_LINE_POINTS} points, not {points}"
            )));
        }
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if !(finite(start) && finite(end)) {
            return Err(PostError::Invalid("the line's ends are not finite".into()));
        }
        let turn = self.turn_of_rotor(time)?.ok_or_else(|| {
            PostError::Invalid("nothing in this case turns, so it has no axis to go around".into())
        })?;
        let axis = turn.omega * (1.0 / turn.omega.norm());
        let helper = if axis.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let across = axis.cross(helper);
        let across = across * (1.0 / across.norm());
        let beside = axis.cross(across);

        let values = self.field(time, name)?;
        let held = self.held(turn.origin, axis);
        let last = points.saturating_sub(1).max(1) as f64;
        let rings = (0..points)
            .map(|i| {
                let part = i as f64 / last;
                let point = start + (end - start) * part;
                let arm = point - turn.origin;
                let height = arm.dot(axis);
                let level = turn.origin + axis * height;
                let radius = (point - level).norm();
                let near: Vec<&Held> = held
                    .iter()
                    .filter(|c| {
                        (c.away - radius).abs() <= c.reach && (c.along - height).abs() <= c.reach
                    })
                    .collect();
                let (mut sum, mut met) = ([0.0; 3], 0_usize);
                for k in 0..ANGLES {
                    // Half a step off, so that fewer points fall on the faces between sectors.
                    let angle = 2.0 * PI * (k as f64 + 0.5) / ANGLES as f64;
                    let out = across * angle.cos() + beside * angle.sin();
                    let at = level + out * radius;
                    let cell = (near.iter())
                        .find(|c| (c.centre - at).norm() <= c.reach && self.contains(c.cell, at))
                        .map(|c| c.cell);
                    let value = cell.and_then(|cell| match &values {
                        FieldValues::Scalar(v) => v.get(cell).map(|&s| [s, 0.0, 0.0]),
                        FieldValues::Vector(v) => v
                            .get(cell)
                            .map(|u| [u.dot(out), u.dot(axis.cross(out)), u.dot(axis)]),
                    });
                    if let Some(value) = value {
                        for (s, v) in sum.iter_mut().zip(value) {
                            *s += v;
                        }
                        met += 1;
                    }
                }
                let parts = if met == 0 { 0 } else { values.components() };
                Ring {
                    distance: (end - start).norm() * part,
                    point,
                    radius,
                    height,
                    value: sum.iter().take(parts).map(|s| s / met as f64).collect(),
                }
            })
            .collect();
        Ok(Around {
            vector: values.components() == 3,
            rings,
        })
    }

    /// Every cell, as seen from the axis.
    fn held(&self, origin: Vec3, axis: Vec3) -> Vec<Held> {
        let points = self.mesh.points();
        let centres = self.geometry.cell_centres.iter();
        (self.cell_faces.iter().zip(centres).enumerate())
            .map(|(cell, (faces, &centre))| {
                let along = (centre - origin).dot(axis);
                let reach = (faces.iter())
                    .flat_map(|&f| self.mesh.face(f))
                    .filter_map(|&i| points.get(i))
                    .map(|&p| (p - centre).norm())
                    .fold(0.0_f64, f64::max);
                Held {
                    cell,
                    centre,
                    away: (centre - origin - axis * along).norm(),
                    along,
                    reach: reach * (1.0 + 1.0e-9),
                }
            })
            .collect()
    }
}
