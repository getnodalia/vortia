// SPDX-License-Identifier: GPL-3.0-or-later
//! The geometry of the 3D structures view: an orbiting orthographic camera, the points of the
//! diagrams of a space frame and what the pointer reads on it. Everything here is plain numbers
//! so it can be tested without a window; the egui drawing is in `app/structures_3d.rs`.

// Fixed-size vectors of three components indexed by 0..3: no input decides the index.
#![allow(clippy::indexing_slicing)]

use vortia_struct::{SpaceModel, SpaceSolution};

/// A point or a direction in the model's axes (x east, y up, z south).
pub type V3 = [f64; 3];

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: V3) -> V3 {
    let l = dot(v, v).sqrt();
    if l > 1e-12 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Which diagram is drawn over a space frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpaceView {
    /// The structure and its loads only.
    Loads,
    /// Axial force.
    Axial,
    /// Shear force along the member's local y.
    ShearY,
    /// Shear force along the member's local z.
    ShearZ,
    /// Torque.
    Torsion,
    /// Bending moment about local y (the member bends in its xz plane).
    MomentY,
    /// Bending moment about local z (the member bends in its xy plane).
    #[default]
    MomentZ,
    /// The deformed shape.
    Deflection,
    /// The natural modes: frequencies and shapes of free vibration.
    Modes,
    /// The peak response to a ground motion, by the response-spectrum method.
    Seismic,
}

impl SpaceView {
    /// The views in the order of the tabs.
    pub const ALL: [SpaceView; 10] = [
        SpaceView::Loads,
        SpaceView::Axial,
        SpaceView::ShearY,
        SpaceView::ShearZ,
        SpaceView::Torsion,
        SpaceView::MomentY,
        SpaceView::MomentZ,
        SpaceView::Deflection,
        SpaceView::Modes,
        SpaceView::Seismic,
    ];

    /// The tab's name.
    pub fn title(self) -> &'static str {
        match self {
            SpaceView::Loads => "Loads",
            SpaceView::Axial => "Axial force",
            SpaceView::ShearY => "Shear Vy",
            SpaceView::ShearZ => "Shear Vz",
            SpaceView::Torsion => "Torque",
            SpaceView::MomentY => "Moment My",
            SpaceView::MomentZ => "Moment Mz",
            SpaceView::Deflection => "Deflection",
            SpaceView::Modes => "Modes",
            SpaceView::Seismic => "Seismic",
        }
    }

    /// The unit the diagram is read in.
    pub fn unit(self) -> &'static str {
        match self {
            SpaceView::Loads | SpaceView::Modes | SpaceView::Seismic => "",
            SpaceView::Axial | SpaceView::ShearY | SpaceView::ShearZ => "kN",
            SpaceView::Torsion | SpaceView::MomentY | SpaceView::MomentZ => "kN·m",
            SpaceView::Deflection => "mm",
        }
    }
}

// --- the camera ------------------------------------------------------------------------------

/// An orthographic camera that orbits a point, y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Turn about the vertical axis (rad); `0` looks along −z with +x to the right.
    pub yaw: f64,
    /// Elevation above the horizon (rad), kept short of straight up and down.
    pub pitch: f64,
    /// Magnification over the fitted view; `1` shows the whole structure.
    pub zoom: f64,
    /// How far the view is slid across the screen, in screen-fractions of the fitted size.
    pub pan: [f64; 2],
}

/// The steepest the camera looks up or down (rad).
const MAX_PITCH: f64 = 1.5;
/// The smallest and largest zoom.
const ZOOM_RANGE: (f64, f64) = (0.2, 40.0);

impl Default for Camera {
    fn default() -> Self {
        Self::iso()
    }
}

impl Camera {
    /// The three-quarter view from above, which shows all three axes.
    pub fn iso() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.5,
            zoom: 1.0,
            pan: [0.0; 2],
        }
    }

    /// Looking along −z (the xy plane), as an elevation drawing.
    pub fn front() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            ..Self::iso()
        }
    }

    /// Looking along −x (the zy plane).
    pub fn side() -> Self {
        Self {
            yaw: std::f64::consts::FRAC_PI_2,
            pitch: 0.0,
            ..Self::iso()
        }
    }

    /// Looking straight down (the plan).
    pub fn top() -> Self {
        Self {
            yaw: 0.0,
            pitch: MAX_PITCH,
            ..Self::iso()
        }
    }

    /// Turns the camera by a drag of `dx`, `dy` pixels.
    pub fn orbit(&mut self, dx: f64, dy: f64) {
        self.yaw = (self.yaw - dx * 0.01).rem_euclid(std::f64::consts::TAU);
        self.pitch = (self.pitch + dy * 0.01).clamp(-MAX_PITCH, MAX_PITCH);
    }

    /// Slides the view by a drag of `dx`, `dy` pixels over a view `size` pixels across.
    pub fn slide(&mut self, dx: f64, dy: f64, size: f64) {
        let size = size.max(1.0);
        self.pan[0] += dx / size / self.zoom;
        self.pan[1] += dy / size / self.zoom;
    }

    /// Magnifies by `factor`, within limits.
    pub fn magnify(&mut self, factor: f64) {
        if factor.is_finite() && factor > 0.0 {
            self.zoom = (self.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        }
    }

    /// The direction from the target to the eye.
    fn eye(&self) -> V3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [cp * sy, sp, cp * cy]
    }

    /// The projection onto a view whose middle is at `middle` (pixels) and whose structure fits in
    /// `fit` pixels, the structure being the sphere of radius `radius` about `target`.
    pub fn projection(&self, target: V3, radius: f64, middle: [f64; 2], fit: f64) -> Projection {
        let eye = self.eye();
        let right = unit(cross([0.0, 1.0, 0.0], eye));
        let up = cross(eye, right);
        let px = fit / (2.0 * radius.max(1e-9)) * self.zoom;
        Projection {
            target,
            right,
            up,
            eye,
            px,
            middle: [
                middle[0] + self.pan[0] * fit * self.zoom,
                middle[1] + self.pan[1] * fit * self.zoom,
            ],
        }
    }
}

/// A camera fixed to a view: turns model points into pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projection {
    target: V3,
    right: V3,
    up: V3,
    eye: V3,
    px: f64,
    middle: [f64; 2],
}

impl Projection {
    /// The pixel of a point, and how near the eye it is (bigger is nearer).
    pub fn point(&self, p: V3) -> ([f64; 2], f64) {
        let d = [
            p[0] - self.target[0],
            p[1] - self.target[1],
            p[2] - self.target[2],
        ];
        (
            [
                self.middle[0] + dot(d, self.right) * self.px,
                self.middle[1] - dot(d, self.up) * self.px,
            ],
            dot(d, self.eye),
        )
    }

    /// The model point on the plane through `origin` with normal `normal` that the pixel `at`
    /// looks at. None when the plane is seen edge-on, where the pixel says nothing about it.
    pub fn on_plane(&self, at: [f64; 2], origin: V3, normal: V3) -> Option<V3> {
        let a = (at[0] - self.middle[0]) / self.px;
        let b = -(at[1] - self.middle[1]) / self.px;
        let toward = dot(self.eye, normal);
        if toward.is_nan() || toward.abs() <= 0.05 {
            return None;
        }
        let o = [
            origin[0] - self.target[0],
            origin[1] - self.target[1],
            origin[2] - self.target[2],
        ];
        let c = (dot(o, normal) - a * dot(self.right, normal) - b * dot(self.up, normal)) / toward;
        Some(std::array::from_fn(|k| {
            self.target[k] + a * self.right[k] + b * self.up[k] + c * self.eye[k]
        }))
    }

    /// How far (m) a point rises along the vertical axis when it moves `pixels` up the screen.
    /// None when the view looks straight down, where the vertical axis is a point.
    pub fn rise(&self, pixels: f64) -> Option<f64> {
        let up_y = self.up[1];
        (up_y.abs() > 0.1).then_some(pixels / self.px / up_y)
    }

    /// Whether the camera looks at the model from far enough above (or below) for the ground
    /// plane to be a surface the pointer can land on.
    pub fn sees_ground(&self) -> bool {
        self.eye[1].abs() > 0.25
    }

    /// The direction of the line of sight, from the target to the eye.
    pub fn line_of_sight(&self) -> V3 {
        self.eye
    }

    /// Pixels per metre.
    pub fn pixels_per_metre(&self) -> f64 {
        self.px
    }

    /// The direction a model vector points on the screen (unit, y down), or none when it points
    /// at the eye.
    pub fn direction(&self, v: V3) -> Option<[f64; 2]> {
        let d = [dot(v, self.right), -dot(v, self.up)];
        let l = d[0].hypot(d[1]);
        (l > 1e-6).then(|| [d[0] / l, d[1] / l])
    }
}

/// The middle of a structure and the radius of the sphere around it, never zero.
pub fn bounds(points: impl Iterator<Item = V3>) -> (V3, f64) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    let mut any = false;
    for q in points {
        any = true;
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    if !any {
        return ([0.0; 3], 1.0);
    }
    let middle = [
        (lo[0] + hi[0]) / 2.0,
        (lo[1] + hi[1]) / 2.0,
        (lo[2] + hi[2]) / 2.0,
    ];
    let r =
        ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() / 2.0;
    (middle, if r.is_finite() && r > 1e-9 { r } else { 1.0 })
}

// --- the diagrams ----------------------------------------------------------------------------

/// The drawn size of the largest diagram, as a share of the structure's reach.
const DIAGRAM_SHARE: f64 = 0.16;
/// The same for the deformed shape's largest movement.
const DEFORMED_SHARE: f64 = 0.10;

/// The reach of a structure: the longest side of its box, never zero.
pub fn extent(model: &SpaceModel) -> f64 {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for n in &model.nodes {
        let p = n.position();
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let w = (0..3).map(|k| hi[k] - lo[k]).fold(0.0_f64, f64::max);
    if w.is_finite() && w > 0.0 { w } else { 1.0 }
}

/// The spacing of the floor grid (m): a round number that gives about eight lines across a
/// structure `extent` metres wide. The editing tools snap to it.
pub fn floor_step(extent: f64) -> f64 {
    let raw = (extent / 8.0).max(1e-6);
    let mag = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw)
        .unwrap_or(mag * 10.0)
}

/// A station's value of a view in a member's result (N, N·m or m).
pub fn value_at(view: SpaceView, r: &vortia_struct::SpaceMemberResult, i: usize) -> f64 {
    let at = |v: &[f64]| v.get(i).copied().unwrap_or(0.0);
    match view {
        SpaceView::Axial => at(&r.n),
        SpaceView::ShearY => at(&r.vy),
        SpaceView::ShearZ => at(&r.vz),
        SpaceView::Torsion => at(&r.t),
        SpaceView::MomentY => at(&r.my),
        SpaceView::MomentZ => at(&r.mz),
        SpaceView::Deflection => at(&r.dx).abs().max(at(&r.dy).abs()).max(at(&r.dz).abs()),
        SpaceView::Loads | SpaceView::Modes | SpaceView::Seismic => 0.0,
    }
}

/// The largest absolute value of a view over every member, in the engine's units.
pub fn largest(view: SpaceView, solution: &SpaceSolution) -> f64 {
    let mut best = 0.0_f64;
    for r in &solution.members {
        for i in 0..r.x.len() {
            best = best.max(value_at(view, r, i).abs());
        }
    }
    best
}

/// Metres drawn per unit of the view's value, so the largest diagram is a fixed share of the
/// structure. Zero when the diagram is flat.
pub fn scale(view: SpaceView, model: &SpaceModel, solution: &SpaceSolution) -> f64 {
    let big = largest(view, solution);
    if !(big.is_finite() && big > 1e-30) {
        return 0.0;
    }
    let share = if view == SpaceView::Deflection {
        DEFORMED_SHARE
    } else {
        DIAGRAM_SHARE
    };
    extent(model) * share / big
}

/// The local axis (0 x, 1 y, 2 z) a view's diagram stands out along, and its sign. Moments stand
/// out on the tension side, the others along the positive axis.
fn standing(view: SpaceView) -> (usize, f64) {
    match view {
        SpaceView::ShearZ => (2, 1.0),
        SpaceView::MomentY => (2, 1.0),
        SpaceView::MomentZ => (1, -1.0),
        _ => (1, 1.0),
    }
}

/// The points of a member's diagram in the model's axes: the member line pushed sideways by the
/// value. A deflection is the member's own shape, moved by its displacement.
pub fn diagram_points(
    model: &SpaceModel,
    solution: &SpaceSolution,
    member: usize,
    view: SpaceView,
    k: f64,
) -> Vec<V3> {
    let (Some(m), Some(r)) = (model.members.get(member), solution.members.get(member)) else {
        return Vec::new();
    };
    let Some(a) = model.nodes.get(m.start) else {
        return Vec::new();
    };
    let a = a.position();
    let [ex, ey, ez] = r.axes;
    let (axis, sign) = standing(view);
    let side_axis = [ex, ey, ez][axis];
    (0..r.x.len())
        .map(|i| {
            let s = r.x.get(i).copied().unwrap_or(0.0);
            if view == SpaceView::Deflection {
                let (dx, dy, dz) = (
                    r.dx.get(i).copied().unwrap_or(0.0),
                    r.dy.get(i).copied().unwrap_or(0.0),
                    r.dz.get(i).copied().unwrap_or(0.0),
                );
                let along = s + dx * k;
                return std::array::from_fn(|c| {
                    a[c] + ex[c] * along + ey[c] * dy * k + ez[c] * dz * k
                });
            }
            let off = sign * value_at(view, r, i) * k;
            std::array::from_fn(|c| a[c] + ex[c] * s + side_axis[c] * off)
        })
        .collect()
}

// --- shapes that move --------------------------------------------------------------------------

/// How much of the structure's size the largest movement of a shape is drawn as.
const SHAKE_SHARE: f64 = 0.12;

/// Metres drawn per unit of a shape, so its largest translation is a fixed share of the
/// structure's size. Zero for a shape that does not move.
pub fn shake_scale(model: &SpaceModel, shape: &[[f64; 6]]) -> f64 {
    let biggest = shape
        .iter()
        .map(|d| (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
        .fold(0.0_f64, f64::max);
    if biggest.is_finite() && biggest > 1e-30 {
        extent(model) * SHAKE_SHARE / biggest
    } else {
        0.0
    }
}

/// Where node `i` is when the shape is drawn `k` metres per unit: its position moved by its
/// translation.
pub fn shaken_node(model: &SpaceModel, shape: &[[f64; 6]], i: usize, k: f64) -> Option<V3> {
    let p = model.nodes.get(i)?.position();
    let d = shape.get(i)?;
    Some(std::array::from_fn(|c| p[c] + d[c] * k))
}

/// The points of member `i` when the shape is drawn `k` metres per unit. A beam bends through its
/// two end displacements and end rotations (the node's own, a hinge is not drawn as a kink) with
/// the cubic of a beam, and stretches evenly along its length; a truss bar stays straight.
pub fn shaken_member(
    model: &SpaceModel,
    shape: &[[f64; 6]],
    i: usize,
    k: f64,
    steps: usize,
) -> Vec<V3> {
    let Some(m) = model.members.get(i) else {
        return Vec::new();
    };
    let (Some(a), Some(b), Some(da), Some(db)) = (
        model.nodes.get(m.start),
        model.nodes.get(m.end),
        shape.get(m.start),
        shape.get(m.end),
    ) else {
        return Vec::new();
    };
    let (a, b) = (a.position(), b.position());
    let along = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let length = dot(along, along).sqrt();
    if !(length.is_finite() && length > 1e-12) {
        return Vec::new();
    }
    let e = [along[0] / length, along[1] / length, along[2] / length];
    let steps = if m.kind == vortia_struct::Kind::Truss {
        1
    } else {
        steps.max(1)
    };
    let part = |d: &[f64; 6]| -> (V3, V3, f64) {
        let t = [d[0] * k, d[1] * k, d[2] * k];
        let axial = dot(t, e);
        let sideways = [
            t[0] - axial * e[0],
            t[1] - axial * e[1],
            t[2] - axial * e[2],
        ];
        // A small rotation turns the member's axis by `θ × e`: the slope of its sideways shape.
        let turn = cross([d[3] * k, d[4] * k, d[5] * k], e);
        (sideways, turn, axial)
    };
    let (ta, sa, aa) = part(da);
    let (tb, sb, ab) = part(db);
    (0..=steps)
        .map(|j| {
            let x = j as f64 / steps as f64;
            let (x2, x3) = (x * x, x * x * x);
            let (h1, h2, h3, h4) = (
                1.0 - 3.0 * x2 + 2.0 * x3,
                x - 2.0 * x2 + x3,
                3.0 * x2 - 2.0 * x3,
                x3 - x2,
            );
            let stretch = (1.0 - x) * aa + x * ab;
            std::array::from_fn(|c| {
                let bend = if steps == 1 {
                    (1.0 - x) * ta[c] + x * tb[c]
                } else {
                    h1 * ta[c] + h2 * length * sa[c] + h3 * tb[c] + h4 * length * sb[c]
                };
                a[c] + e[c] * (length * x + stretch) + bend
            })
        })
        .collect()
}

// --- the pointer -----------------------------------------------------------------------------

/// The node nearest to the pixel `at` within `reach` pixels; the nearer to the eye wins a tie.
pub fn pick_node(
    model: &SpaceModel,
    projection: &Projection,
    at: [f64; 2],
    reach: f64,
) -> Option<usize> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, n) in model.nodes.iter().enumerate() {
        let (q, depth) = projection.point(n.position());
        let d = (q[0] - at[0]).hypot(q[1] - at[1]);
        let better = best.is_none_or(|(_, bd, bz)| d < bd - 1.0 || (d <= bd + 1.0 && depth > bz));
        if d <= reach && better {
            best = Some((i, d, depth));
        }
    }
    best.map(|(i, _, _)| i)
}

/// The member nearest to the pixel `at` within `reach` pixels.
pub fn pick_member(
    model: &SpaceModel,
    projection: &Projection,
    at: [f64; 2],
    reach: f64,
) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, m) in model.members.iter().enumerate() {
        let (Some(a), Some(b)) = (model.nodes.get(m.start), model.nodes.get(m.end)) else {
            continue;
        };
        let (pa, _) = projection.point(a.position());
        let (pb, _) = projection.point(b.position());
        let d = [pb[0] - pa[0], pb[1] - pa[1]];
        let len2 = d[0] * d[0] + d[1] * d[1];
        let t = if len2 > 1e-12 {
            (((at[0] - pa[0]) * d[0] + (at[1] - pa[1]) * d[1]) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let off = (at[0] - pa[0] - d[0] * t).hypot(at[1] - pa[1] - d[1] * t);
        if off <= reach && best.is_none_or(|(_, o)| off < o) {
            best = Some((i, off));
        }
    }
    best.map(|(i, _)| i)
}

/// What the diagrams say at the point of a member under the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    /// Index of the member.
    pub member: usize,
    /// Distance from its start (m).
    pub at: f64,
    /// Axial force (N).
    pub n: f64,
    /// Shear along local y and z (N).
    pub v: [f64; 2],
    /// Torque (N·m).
    pub t: f64,
    /// Bending moments about local y and z (N·m).
    pub m: [f64; 2],
    /// The displacement along the member's local axes (m).
    pub d: [f64; 3],
}

/// The member nearest to the pixel `at` within `reach` pixels, read where the pixel projects on
/// it.
pub fn probe(
    model: &SpaceModel,
    solution: &SpaceSolution,
    projection: &Projection,
    at: [f64; 2],
    reach: f64,
) -> Option<Probe> {
    let mut best: Option<(f64, usize, f64)> = None;
    for (i, (m, r)) in model.members.iter().zip(&solution.members).enumerate() {
        let (a, b) = (model.nodes.get(m.start)?, model.nodes.get(m.end)?);
        let (pa, _) = projection.point(a.position());
        let (pb, _) = projection.point(b.position());
        let d = [pb[0] - pa[0], pb[1] - pa[1]];
        let len2 = d[0] * d[0] + d[1] * d[1];
        let t = if len2 > 1e-12 {
            (((at[0] - pa[0]) * d[0] + (at[1] - pa[1]) * d[1]) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let off = (at[0] - pa[0] - d[0] * t).hypot(at[1] - pa[1] - d[1] * t);
        if off <= reach && best.is_none_or(|(o, _, _)| off < o) {
            best = Some((off, i, t * r.length));
        }
    }
    let (_, member, along) = best?;
    let r = solution.members.get(member)?;
    let j =
        r.x.partition_point(|x| *x < along)
            .min(r.x.len().saturating_sub(1));
    let i = j.saturating_sub(1);
    let (x0, x1) = (r.x.get(i).copied()?, r.x.get(j).copied()?);
    let t = if x1 > x0 {
        ((along - x0) / (x1 - x0)).clamp(0.0, 1.0)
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
        at: along,
        n: lerp(&r.n),
        v: [lerp(&r.vy), lerp(&r.vz)],
        t: lerp(&r.t),
        m: [lerp(&r.my), lerp(&r.mz)],
        d: [lerp(&r.dx), lerp(&r.dy), lerp(&r.dz)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vortia_struct::{examples, parse_space, solve_space};

    fn solved(id: &str) -> (SpaceModel, SpaceSolution) {
        let e = examples::find_space(id).expect("example");
        let model = parse_space(e.text).expect("parses");
        let solution = solve_space(&model).expect("solves");
        (model, solution)
    }

    const SPAN_Y: &str = "space\nmaterial S275\nsection IPE300\nnode A 0 0 0\nnode B 6 0 0\nmember m A B\nsupport A pin rx\nsupport B uy uz\nload member m udl wy=-10 global\n";

    const SPAN_Z: &str = "space\nmaterial S275\nsection IPE300\nnode A 0 0 0\nnode B 6 0 0\nmember m A B\nsupport A pin rx\nsupport B uy uz\nload member m udl wz=-10 global\n";

    fn beam(text: &str) -> (SpaceModel, SpaceSolution) {
        let model = parse_space(text).expect("parses");
        let solution = solve_space(&model).expect("solves");
        (model, solution)
    }

    /// The point of a diagram that stands furthest from the member, as a signed offset along an axis.
    fn peak(points: &[V3], axis: usize) -> f64 {
        points
            .iter()
            .map(|p| p[axis])
            .fold(0.0_f64, |m, v| if v.abs() > m.abs() { v } else { m })
    }

    #[test]
    fn a_cantilever_shape_bends_through_the_cubic_of_a_beam() {
        let (model, _) = beam(SPAN_Y);
        // Fixed at A; B moves 1 up and turns about z as the cantilever's cubic does, 3/(2L).
        let l = 6.0;
        let shape = vec![[0.0; 6], [0.0, 1.0, 0.0, 0.0, 0.0, 1.5 / l]];
        let curve = shaken_member(&model, &shape, 0, 1.0, 10);
        assert_eq!(curve.len(), 11);
        let mid = curve[5];
        assert!((mid[0] - 3.0).abs() < 1e-12, "no stretch: {}", mid[0]);
        assert!((mid[1] - 0.3125).abs() < 1e-12, "mid {}", mid[1]);
        assert!((curve[10][1] - 1.0).abs() < 1e-12);
        // The rotation about +z tips the member's end up: a positive slope.
        let fine = shaken_member(&model, &shape, 0, 1.0, 1000);
        let slope = (fine[1000][1] - fine[999][1]) / (fine[1000][0] - fine[999][0]);
        assert!((slope - 1.5 / l).abs() < 2e-3, "slope {slope}");
    }

    #[test]
    fn a_plain_translation_moves_a_member_without_bending_it() {
        let (model, _) = beam(SPAN_Z);
        let shape = vec![[0.5, 0.2, -0.4, 0.0, 0.0, 0.0]; 2];
        let curve = shaken_member(&model, &shape, 0, 2.0, 8);
        for (j, q) in curve.iter().enumerate() {
            let x = 6.0 * j as f64 / 8.0;
            assert!((q[0] - (x + 1.0)).abs() < 1e-12);
            assert!((q[1] - 0.4).abs() < 1e-12 && (q[2] + 0.8).abs() < 1e-12);
        }
    }

    #[test]
    fn the_largest_translation_is_drawn_as_a_share_of_the_structure() {
        let (model, _) = beam(SPAN_Y);
        let shape = vec![[0.0; 6], [0.0, 2.0, 0.0, 0.0, 0.0, 0.0]];
        let k = shake_scale(&model, &shape);
        assert!((2.0 * k - extent(&model) * 0.12).abs() < 1e-12);
        assert_eq!(shake_scale(&model, &[[0.0; 6]; 2]), 0.0);
        assert_eq!(shake_scale(&model, &[[f64::NAN; 6]; 2]), 0.0);
        // Hostile shapes draw nothing rather than panic.
        assert!(shaken_member(&model, &[], 0, 1.0, 4).is_empty());
        assert!(shaken_member(&model, &shape, 9, 1.0, 4).is_empty());
        assert!(shaken_node(&model, &shape, 7, 1.0).is_none());
    }

    #[test]
    fn the_projection_puts_the_target_in_the_middle_and_x_to_the_right() {
        let cam = Camera::front();
        let proj = cam.projection([1.0, 2.0, 3.0], 5.0, [100.0, 80.0], 200.0);
        let (mid, _) = proj.point([1.0, 2.0, 3.0]);
        assert!((mid[0] - 100.0).abs() < 1e-9 && (mid[1] - 80.0).abs() < 1e-9);
        let (east, _) = proj.point([2.0, 2.0, 3.0]);
        assert!(east[0] > mid[0], "x runs to the right");
        let (up, _) = proj.point([1.0, 3.0, 3.0]);
        assert!(up[1] < mid[1], "y runs up the screen");
        // Nearer the eye is deeper in z for the front view.
        let (_, near) = proj.point([1.0, 2.0, 4.0]);
        let (_, far) = proj.point([1.0, 2.0, 2.0]);
        assert!(near > far);
    }

    #[test]
    fn orbiting_turns_and_never_flips_over_the_poles() {
        let mut cam = Camera::iso();
        cam.orbit(100.0, 1e6);
        assert!(cam.pitch <= MAX_PITCH + 1e-12);
        cam.orbit(0.0, -1e6);
        assert!(cam.pitch >= -MAX_PITCH - 1e-12);
        assert!((0.0..std::f64::consts::TAU).contains(&cam.yaw));
        // The top view still has a usable screen basis.
        let top = Camera::top().projection([0.0; 3], 1.0, [0.0; 2], 100.0);
        assert!(top.direction([1.0, 0.0, 0.0]).is_some());
        assert!(top.direction([0.0, 0.0, 1.0]).is_some());
        assert!(top.direction([0.0, 1.0, 0.0]).is_none() || top.pixels_per_metre() > 0.0);
    }

    #[test]
    fn zoom_stays_within_its_limits_and_ignores_nonsense() {
        let mut cam = Camera::iso();
        cam.magnify(1e9);
        assert_eq!(cam.zoom, ZOOM_RANGE.1);
        cam.magnify(1e-12);
        assert_eq!(cam.zoom, ZOOM_RANGE.0);
        let before = cam.zoom;
        cam.magnify(f64::NAN);
        cam.magnify(-2.0);
        assert_eq!(cam.zoom, before);
    }

    #[test]
    fn bounds_fit_the_structure_and_an_empty_one_is_a_unit() {
        let (c, r) = bounds([[0.0, 0.0, 0.0], [2.0, 4.0, 0.0]].into_iter());
        assert_eq!(c, [1.0, 2.0, 0.0]);
        assert!(r > 2.0 && r < 2.5);
        let (c, r) = bounds(std::iter::empty());
        assert_eq!((c, r), ([0.0; 3], 1.0));
        let (_, r) = bounds([[1.0; 3]].into_iter());
        assert_eq!(r, 1.0);
    }

    #[test]
    fn a_moment_diagram_stands_on_the_side_the_member_sags_to() {
        // Tension is on the side the beam bends towards, in both planes.
        for (text, axis, sag_axis) in [(SPAN_Y, 1, 1), (SPAN_Z, 2, 2)] {
            let (model, sol) = beam(text);
            let view = if axis == 1 {
                SpaceView::MomentZ
            } else {
                SpaceView::MomentY
            };
            let k = scale(view, &model, &sol);
            assert!(k > 0.0);
            let diagram = diagram_points(&model, &sol, 0, view, k);
            let shape = diagram_points(
                &model,
                &sol,
                0,
                SpaceView::Deflection,
                scale(SpaceView::Deflection, &model, &sol),
            );
            let d = peak(&diagram, sag_axis);
            let s = peak(&shape, sag_axis);
            assert!(d < 0.0 && s < 0.0, "the load is downward: {d} {s}");
            assert_eq!(d.signum(), s.signum());
        }
    }

    #[test]
    fn a_flat_diagram_has_no_scale() {
        let (model, sol) = beam(SPAN_Y);
        // The load is vertical, so there is no torque and no shear along z.
        assert_eq!(scale(SpaceView::Torsion, &model, &sol), 0.0);
        assert_eq!(scale(SpaceView::ShearZ, &model, &sol), 0.0);
        assert_eq!(scale(SpaceView::Loads, &model, &sol), 0.0);
    }

    #[test]
    fn the_largest_diagram_is_a_fixed_share_of_the_structure() {
        let (model, sol) = solved("frame3d");
        for view in [SpaceView::Axial, SpaceView::MomentZ, SpaceView::Deflection] {
            let k = scale(view, &model, &sol);
            if k == 0.0 {
                continue;
            }
            let drawn = largest(view, &sol) * k;
            let share = if view == SpaceView::Deflection {
                DEFORMED_SHARE
            } else {
                DIAGRAM_SHARE
            };
            assert!((drawn / extent(&model) - share).abs() < 1e-9, "{view:?}");
        }
    }

    #[test]
    fn a_diagram_has_a_point_per_station_and_hostile_members_are_empty() {
        let (model, sol) = solved("tripod");
        for i in 0..model.members.len() {
            let pts = diagram_points(&model, &sol, i, SpaceView::Axial, 1.0);
            assert_eq!(pts.len(), sol.members[i].x.len());
            assert!(pts.iter().flatten().all(|v| v.is_finite()));
        }
        assert!(diagram_points(&model, &sol, 999, SpaceView::Axial, 1.0).is_empty());
    }

    #[test]
    fn every_space_example_has_finite_diagrams_in_every_view() {
        for e in examples::SPACE {
            let (model, sol) = solved(e.id);
            for view in SpaceView::ALL {
                let k = scale(view, &model, &sol);
                assert!(k.is_finite(), "{} {view:?}", e.id);
                for i in 0..model.members.len() {
                    for p in diagram_points(&model, &sol, i, view, k) {
                        assert!(p.iter().all(|v| v.is_finite()), "{} {view:?}", e.id);
                    }
                }
            }
        }
    }

    #[test]
    fn the_probe_reads_the_member_under_the_pointer() {
        let (model, sol) = beam(SPAN_Y);
        let (c, r) = bounds(model.nodes.iter().map(|n| n.position()));
        let proj = Camera::front().projection(c, r, [200.0, 100.0], 300.0);
        // Half way along the span: the middle of the beam is the target.
        let hit = probe(&model, &sol, &proj, [200.0, 100.0], 10.0).expect("under the pointer");
        assert_eq!(hit.member, 0);
        assert!((hit.at - 3.0).abs() < 0.2, "{}", hit.at);
        // The moment at midspan of a 6 m beam under 10 kN/m is wL²/8 = 45 kN·m.
        assert!((hit.m[1].abs() - 45e3).abs() < 1.5e3, "{}", hit.m[1]);
        // The shear at midspan vanishes.
        assert!(hit.v[0].abs() < 3e3);
        // Far from the beam there is nothing to read.
        assert!(probe(&model, &sol, &proj, [200.0, 400.0], 10.0).is_none());
    }

    #[test]
    fn a_member_seen_end_on_still_reads_at_its_foot() {
        let (model, sol) = solved("tower");
        let (c, r) = bounds(model.nodes.iter().map(|n| n.position()));
        let proj = Camera::top().projection(c, r, [0.0; 2], 200.0);
        for i in 0..model.nodes.len() {
            let (p, _) = proj.point(model.nodes[i].position());
            if let Some(hit) = probe(&model, &sol, &proj, p, 6.0) {
                assert!(hit.at.is_finite() && hit.at >= 0.0);
            }
        }
    }

    #[test]
    fn views_are_named_and_have_units() {
        for v in SpaceView::ALL {
            assert!(!v.title().is_empty());
        }
        assert_eq!(SpaceView::Loads.unit(), "");
        assert_eq!(SpaceView::Deflection.unit(), "mm");
    }

    #[test]
    fn a_pixel_on_a_plane_projects_back_to_itself() {
        let (model, _) = solved(examples::SPACE.first().map_or("", |e| e.id));
        let (target, radius) = bounds(model.nodes.iter().map(|n| n.position()));
        for camera in [
            Camera::iso(),
            Camera::front(),
            Camera::side(),
            Camera::top(),
        ] {
            let proj = camera.projection(target, radius, [400.0, 300.0], 500.0);
            for n in &model.nodes {
                let at = n.position();
                let (pixel, _) = proj.point(at);
                // The plane facing the eye always works, and is the one through the node.
                let back = proj
                    .on_plane(pixel, at, proj.line_of_sight())
                    .expect("the view plane is never edge-on");
                for k in 0..3 {
                    assert!((back[k] - at[k]).abs() < 1e-6, "{camera:?} {at:?} {back:?}");
                }
                // The horizontal plane, where the camera can see it.
                if proj.sees_ground() {
                    let on = proj.on_plane(pixel, at, [0.0, 1.0, 0.0]).expect("ground");
                    for k in 0..3 {
                        assert!((on[k] - at[k]).abs() < 1e-6);
                    }
                } else {
                    // Edge-on, at the front: the horizontal plane says nothing.
                    assert!(proj.on_plane(pixel, at, [0.0, 1.0, 0.0]).is_none());
                }
            }
        }
    }

    #[test]
    fn a_vertical_drag_raises_a_point_by_what_the_screen_shows() {
        let (model, _) = solved(examples::SPACE.first().map_or("", |e| e.id));
        let (target, radius) = bounds(model.nodes.iter().map(|n| n.position()));
        let proj = Camera::front().projection(target, radius, [400.0, 300.0], 500.0);
        let up = proj.rise(100.0).expect("front view sees height");
        let (a, _) = proj.point([0.0, 0.0, 0.0]);
        let (b, _) = proj.point([0.0, up, 0.0]);
        assert!((a[1] - b[1] - 100.0).abs() < 1e-6, "{a:?} {b:?}");
        assert!(
            Camera::top()
                .projection(target, radius, [0.0; 2], 500.0)
                .rise(10.0)
                .is_none()
        );
    }

    #[test]
    fn nodes_and_members_are_picked_where_they_are_drawn() {
        let (model, _) = solved(examples::SPACE.first().map_or("", |e| e.id));
        let (target, radius) = bounds(model.nodes.iter().map(|n| n.position()));
        let proj = Camera::iso().projection(target, radius, [400.0, 300.0], 500.0);
        for (i, n) in model.nodes.iter().enumerate() {
            let (q, _) = proj.point(n.position());
            let hit = pick_node(&model, &proj, [q[0] + 3.0, q[1] - 2.0], 14.0).expect("node");
            // Nodes that project onto each other are one target; the picked one is at the spot.
            let (r, _) = proj.point(model.nodes[hit].position());
            assert!((r[0] - q[0]).hypot(r[1] - q[1]) < 1.0, "node {i}");
        }
        assert!(pick_node(&model, &proj, [-500.0, -500.0], 14.0).is_none());
        let m = &model.members[0];
        let (pa, _) = proj.point(model.nodes[m.start].position());
        let (pb, _) = proj.point(model.nodes[m.end].position());
        let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
        assert!(pick_member(&model, &proj, mid, 6.0).is_some());
        assert!(pick_member(&model, &proj, [-500.0, -500.0], 6.0).is_none());
    }
}
