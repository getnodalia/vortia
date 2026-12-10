// SPDX-License-Identifier: GPL-3.0-or-later
//! Space frames: beams, columns, braces and trusses in three dimensions.
//!
//! Every node has six degrees of freedom (three translations and three rotations) and every
//! member is a 12-degree-of-freedom Euler–Bernoulli beam with axial, torsional and two-plane
//! bending stiffness. Members may release their bending moments at either end (hinges), and a
//! truss member carries only axial force.
//!
//! Axes: the global Y axis points up. A member runs from its start node to its end node along
//! its local x. For a member that is not vertical, local z is horizontal (`x × Y`) and local y
//! is the way up in the vertical plane that holds the member, so a section drawn with its web
//! upright bends about local z (`iz`, the strong axis of a rolled section) under vertical load.
//! For a vertical member local z is global Z and local y points to −X. A roll angle turns the
//! section about the member axis. A frame that lies in the x–y plane, with its members drawn
//! upwards or from left to right, therefore gives exactly the results of the plane solver.
//!
//! Sign conventions: forces are positive along the axes, moments positive counter-clockwise
//! seen from the tip of the axis. The internal forces of a member are in its local axes: axial
//! force `n` positive in tension; shears `vy` and `vz` positive when they are the sum of the
//! forces on the left of the cut (a support reaction pushing up on a simply supported beam
//! gives positive shear at its start); torque `t` and the bending moments `my` and `mz` as the
//! moment the right part exerts on the left one. A positive `mz` sags the member in its local y
//! direction, as in the plane solver. Deflections `dy` and `dz` are along the local axes.

#![allow(clippy::indexing_slicing, clippy::needless_range_loop)]

mod buckling;
mod modal;
mod seismic;

pub use buckling::{SpaceBuckling, SpaceBucklingMember, SpaceBucklingMode, space_buckling};
pub use modal::{MAX_SPACE_FREE_DOFS, SpaceModal, SpaceMode, space_modal};
pub use seismic::{SpaceDirection, SpaceEnvelope, SpaceModeResponse, SpaceSeismic, space_seismic};

use crate::element::shape;
use crate::model::{Kind, Material, NodeMass, Section};
use crate::{Error, Result, invalid};

/// The largest number of nodes a space model may have.
pub const MAX_SPACE_NODES: usize = 250;
/// The largest number of members a space model may have.
pub const MAX_SPACE_MEMBERS: usize = 800;
/// How many stations a member diagram has.
pub const STATIONS: usize = 41;

/// The displacement directions of a node.
pub const DOF_NAMES: [&str; 6] = ["ux", "uy", "uz", "rx", "ry", "rz"];

type Vec3 = [f64; 3];
type Vec12 = [f64; 12];
type Mat12 = [[f64; 12]; 12];

/// A node, with a name and its position (m).
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceNode {
    /// Its name.
    pub name: String,
    /// Position along X (m).
    pub x: f64,
    /// Position along Y, up (m).
    pub y: f64,
    /// Position along Z (m).
    pub z: f64,
}

impl SpaceNode {
    /// The position as an array.
    pub fn position(&self) -> Vec3 {
        [self.x, self.y, self.z]
    }
}

/// A member between two nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceMember {
    /// Its name.
    pub name: String,
    /// Index of its start node.
    pub start: usize,
    /// Index of its end node.
    pub end: usize,
    /// Index of its material.
    pub material: usize,
    /// Index of its section.
    pub section: usize,
    /// Frame or truss.
    pub kind: Kind,
    /// Bending moments released (a hinge) at the start.
    pub release_start: bool,
    /// Bending moments released (a hinge) at the end.
    pub release_end: bool,
    /// Rotation of the section about the member axis (rad).
    pub roll: f64,
}

/// A support: which of the six displacements of a node are held, springs and settlements.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceSupport {
    /// Index of the node.
    pub node: usize,
    /// Held displacements: ux, uy, uz, rx, ry, rz.
    pub fixed: [bool; 6],
    /// Spring stiffness (N/m for translations, N·m/rad for rotations); `0` for none.
    pub spring: [f64; 6],
    /// Prescribed displacement of a held direction (m, rad), for settlements.
    pub prescribed: [f64; 6],
}

/// A load on a node: three forces (N) and three moments (N·m) along the global axes.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceNodeLoad {
    /// Index of the node.
    pub node: usize,
    /// Fx, Fy, Fz, Mx, My, Mz.
    pub f: [f64; 6],
}

/// What a member load is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpaceLoadKind {
    /// A load per metre (N/m) that varies linearly from `w1` at `from` to `w2` at `to`.
    Distributed {
        /// Intensity at `from`, as x, y, z components.
        w1: [f64; 3],
        /// Intensity at `to`.
        w2: [f64; 3],
        /// Where it begins, from the start of the member (m).
        from: f64,
        /// Where it ends (m).
        to: f64,
        /// Whether the components follow the global axes instead of the member's own.
        global: bool,
    },
    /// A force (N) at `a` from the start of the member.
    Point {
        /// The force, as x, y, z components.
        p: [f64; 3],
        /// Its position (m).
        a: f64,
        /// Whether the components follow the global axes instead of the member's own.
        global: bool,
    },
}

/// A load on a member.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpaceMemberLoad {
    /// Index of the member.
    pub member: usize,
    /// What the load is.
    pub kind: SpaceLoadKind,
}

/// A space frame: everything the solver needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpaceModel {
    /// A title for reports.
    pub title: String,
    /// The materials.
    pub materials: Vec<Material>,
    /// The sections.
    pub sections: Vec<Section>,
    /// The nodes.
    pub nodes: Vec<SpaceNode>,
    /// The members.
    pub members: Vec<SpaceMember>,
    /// The supports.
    pub supports: Vec<SpaceSupport>,
    /// The loads on nodes.
    pub node_loads: Vec<SpaceNodeLoad>,
    /// The loads on members.
    pub member_loads: Vec<SpaceMemberLoad>,
    /// The lumped masses on nodes, for dynamic analyses.
    pub node_masses: Vec<NodeMass>,
}

/// The section properties a member actually uses.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Props {
    pub ea: f64,
    pub eiz: f64,
    pub eiy: f64,
    pub gj: f64,
}

/// A reaction: what a support exerts on its node.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceReaction {
    /// Index of the node.
    pub node: usize,
    /// Fx, Fy, Fz, Mx, My, Mz (N, N·m), along the global axes.
    pub f: [f64; 6],
}

/// The results for one member.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceMemberResult {
    /// Its length (m).
    pub length: f64,
    /// Its local axes x, y, z as unit vectors of the global axes.
    pub axes: [[f64; 3]; 3],
    /// The forces the nodes exert on the member, in local axes: start (fx, fy, fz, mx, my, mz)
    /// then end.
    pub end_forces: [f64; 12],
    /// The stations along the member (m from its start).
    pub x: Vec<f64>,
    /// Axial force (N).
    pub n: Vec<f64>,
    /// Shear along local y (N).
    pub vy: Vec<f64>,
    /// Shear along local z (N).
    pub vz: Vec<f64>,
    /// Torque (N·m).
    pub t: Vec<f64>,
    /// Bending moment about local y (N·m).
    pub my: Vec<f64>,
    /// Bending moment about local z (N·m).
    pub mz: Vec<f64>,
    /// Axial displacement along local x (m).
    pub dx: Vec<f64>,
    /// Deflection along local y (m).
    pub dy: Vec<f64>,
    /// Deflection along local z (m).
    pub dz: Vec<f64>,
    /// The greatest normal stress at the extreme fibres (Pa).
    pub max_stress: f64,
    /// The greatest stress over the yield strength; `0` when the material has none.
    pub utilisation: f64,
}

/// The results of a space-frame analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct SpaceSolution {
    /// The displacements of every node: ux, uy, uz (m) and rx, ry, rz (rad).
    pub displacements: Vec<[f64; 6]>,
    /// The reactions of the supports.
    pub reactions: Vec<SpaceReaction>,
    /// The results of every member.
    pub members: Vec<SpaceMemberResult>,
    /// The out-of-balance of all loads and reactions: three forces and three moments about the
    /// origin (N, N·m). It should vanish.
    pub residual: [f64; 6],
    /// The size of the loads, to judge the residual against.
    pub scale: f64,
    /// Things the solver assumed.
    pub notes: Vec<String>,
}

impl SpaceSolution {
    /// The node that moves most and by how much (m).
    pub fn max_displacement(&self) -> (usize, f64) {
        let mut best = (0, 0.0);
        for (i, d) in self.displacements.iter().enumerate() {
            let m = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if m > best.1 {
                best = (i, m);
            }
        }
        best
    }
}

// ---------------------------------------------------------------------------------------------
// Geometry

/// The length of a member and its local axes (x, y, z as unit vectors of the global axes).
pub fn member_axes(a: Vec3, b: Vec3, roll: f64) -> Result<(f64, [Vec3; 3])> {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if !(l.is_finite() && l > 1e-9) {
        return invalid("A member needs two nodes that are not in the same place");
    }
    let x = [d[0] / l, d[1] / l, d[2] / l];
    let up = [0.0, 1.0, 0.0];
    let reference = if x[0].hypot(x[2]) < 1e-6 {
        [-x[1].signum(), 0.0, 0.0]
    } else {
        up
    };
    let z = unit(cross(x, reference));
    let y = cross(z, x);
    let (s, c) = roll.sin_cos();
    let y2 = [
        c * y[0] + s * z[0],
        c * y[1] + s * z[1],
        c * y[2] + s * z[2],
    ];
    let z2 = [
        -s * y[0] + c * z[0],
        -s * y[1] + c * z[1],
        -s * y[2] + c * z[2],
    ];
    Ok((l, [x, y2, z2]))
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: Vec3) -> Vec3 {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if n > 0.0 {
        [v[0] / n, v[1] / n, v[2] / n]
    } else {
        v
    }
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A global vector in a member's local axes.
fn to_local(axes: &[Vec3; 3], v: Vec3) -> Vec3 {
    [dot(axes[0], v), dot(axes[1], v), dot(axes[2], v)]
}

/// A local vector in global axes.
pub fn to_global_vec(axes: &[Vec3; 3], v: Vec3) -> Vec3 {
    [
        axes[0][0] * v[0] + axes[1][0] * v[1] + axes[2][0] * v[2],
        axes[0][1] * v[0] + axes[1][1] * v[1] + axes[2][1] * v[2],
        axes[0][2] * v[0] + axes[1][2] * v[1] + axes[2][2] * v[2],
    ]
}

fn local_of(axes: &[Vec3; 3], g: &[f64]) -> Vec12 {
    let mut out = [0.0; 12];
    for block in 0..4 {
        let v = to_local(axes, [g[3 * block], g[3 * block + 1], g[3 * block + 2]]);
        out[3 * block..3 * block + 3].copy_from_slice(&v);
    }
    out
}

fn global_of(axes: &[Vec3; 3], l: &Vec12) -> Vec12 {
    let mut out = [0.0; 12];
    for block in 0..4 {
        let v = to_global_vec(axes, [l[3 * block], l[3 * block + 1], l[3 * block + 2]]);
        out[3 * block..3 * block + 3].copy_from_slice(&v);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Validation

fn finite(what: &str, v: f64) -> Result<()> {
    if v.is_finite() {
        Ok(())
    } else {
        invalid(format!("{what} must be a finite number, got {v}"))
    }
}

/// What a member's section gives the solver, with the assumptions it needed.
pub(crate) fn props(model: &SpaceModel, index: usize, notes: &mut Vec<String>) -> Result<Props> {
    let m = &model.members[index];
    let mat = &model.materials[m.material];
    let sec = &model.sections[m.section];
    let iy = if sec.iy > 0.0 {
        sec.iy
    } else {
        note(
            notes,
            format!(
                "section {} has no weak-axis moment of area; it is taken equal to the strong one",
                sec.name
            ),
        );
        sec.i
    };
    let j = if sec.j > 0.0 {
        sec.j
    } else {
        note(
            notes,
            format!(
                "section {} has no torsion constant; the polar moment of area is used",
                sec.name
            ),
        );
        sec.i + iy
    };
    let g = mat.e / (2.0 * (1.0 + mat.nu));
    Ok(Props {
        ea: mat.e * sec.a,
        eiz: mat.e * sec.i,
        eiy: mat.e * iy,
        gj: g * j,
    })
}

/// The mass per metre of a member and its rotary inertia about its axis per metre.
fn local_mass_inputs(model: &SpaceModel, index: usize) -> (f64, f64) {
    let m = &model.members[index];
    let mat = &model.materials[m.material];
    let sec = &model.sections[m.section];
    let iy = if sec.iy > 0.0 { sec.iy } else { sec.i };
    (mat.density * sec.a, mat.density * (sec.i + iy))
}

fn unit_vector(j: usize) -> Vec12 {
    let mut u = [0.0; 12];
    u[j] = 1.0;
    u
}

fn note(notes: &mut Vec<String>, text: String) {
    if !notes.contains(&text) {
        notes.push(text);
    }
}

impl SpaceModel {
    /// Checks everything the solver relies on.
    pub fn validate(&self) -> Result<()> {
        if self.nodes.is_empty() || self.members.is_empty() {
            return invalid("The structure needs at least two nodes and one member");
        }
        if self.nodes.len() > MAX_SPACE_NODES {
            return invalid(format!(
                "A space frame may have at most {MAX_SPACE_NODES} nodes, got {}",
                self.nodes.len()
            ));
        }
        if self.members.len() > MAX_SPACE_MEMBERS {
            return invalid(format!(
                "A space frame may have at most {MAX_SPACE_MEMBERS} members, got {}",
                self.members.len()
            ));
        }
        for n in &self.nodes {
            finite("A node coordinate", n.x)?;
            finite("A node coordinate", n.y)?;
            finite("A node coordinate", n.z)?;
        }
        for m in &self.materials {
            if !(m.e.is_finite() && m.e > 0.0) {
                return invalid(format!("The modulus of {} must be positive", m.name));
            }
            if !(m.nu.is_finite() && (0.0..0.5).contains(&m.nu)) {
                return invalid(format!(
                    "Poisson's ratio of {} must be between 0 and 0.5, got {}",
                    m.name, m.nu
                ));
            }
        }
        for s in &self.sections {
            let positive = s.a.is_finite() && s.a > 0.0 && s.i.is_finite() && s.i > 0.0;
            if !positive {
                return invalid(format!(
                    "The area and the second moment of area of {} must be positive",
                    s.name
                ));
            }
            for v in [s.iy, s.j, s.width] {
                if !(v.is_finite() && v >= 0.0) {
                    return invalid(format!("A property of section {} is not valid", s.name));
                }
            }
        }
        for m in &self.members {
            if m.start >= self.nodes.len() || m.end >= self.nodes.len() {
                return invalid(format!(
                    "Member {} refers to a node that does not exist",
                    m.name
                ));
            }
            if m.material >= self.materials.len() || m.section >= self.sections.len() {
                return invalid(format!(
                    "Member {} refers to a material or section that does not exist",
                    m.name
                ));
            }
            finite("A roll angle", m.roll)?;
            member_axes(
                self.nodes[m.start].position(),
                self.nodes[m.end].position(),
                m.roll,
            )
            .map_err(|_| Error::Invalid(format!("Member {} has zero length", m.name)))?;
        }
        for s in &self.supports {
            if s.node >= self.nodes.len() {
                return invalid("A support refers to a node that does not exist");
            }
            for v in s.spring.iter().chain(&s.prescribed) {
                finite("A support value", *v)?;
            }
            if s.spring.iter().any(|k| *k < 0.0) {
                return invalid("A spring stiffness cannot be negative");
            }
        }
        for l in &self.node_loads {
            if l.node >= self.nodes.len() {
                return invalid("A load refers to a node that does not exist");
            }
            for v in &l.f {
                finite("A load", *v)?;
            }
        }
        for l in &self.member_loads {
            let Some(m) = self.members.get(l.member) else {
                return invalid("A load refers to a member that does not exist");
            };
            let (length, _) = member_axes(
                self.nodes[m.start].position(),
                self.nodes[m.end].position(),
                m.roll,
            )?;
            match l.kind {
                SpaceLoadKind::Distributed {
                    w1, w2, from, to, ..
                } => {
                    for v in w1.iter().chain(&w2) {
                        finite("A distributed load", *v)?;
                    }
                    let inside = from >= -1e-9 && to <= length * (1.0 + 1e-9) && from < to;
                    if !inside {
                        return invalid(format!(
                            "A load on member {} must lie within its {length:.3} m, got {from} to {to}",
                            m.name
                        ));
                    }
                }
                SpaceLoadKind::Point { p, a, .. } => {
                    for v in &p {
                        finite("A point load", *v)?;
                    }
                    if !(a.is_finite() && a >= 0.0 && a <= length * (1.0 + 1e-9)) {
                        return invalid(format!(
                            "A point load on member {} must lie within its {length:.3} m, got {a}",
                            m.name
                        ));
                    }
                }
            }
        }
        for mass in &self.node_masses {
            if mass.node >= self.nodes.len() || !(mass.mass.is_finite() && mass.mass >= 0.0) {
                return invalid("A lumped mass is not valid");
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// The member

/// The local stiffness of a member with free ends.
pub(crate) fn local_stiffness(p: &Props, l: f64, kind: Kind) -> Mat12 {
    let mut k = [[0.0; 12]; 12];
    let a = p.ea / l;
    k[0][0] = a;
    k[0][6] = -a;
    k[6][0] = -a;
    k[6][6] = a;
    if kind == Kind::Truss {
        return k;
    }
    let t = p.gj / l;
    k[3][3] = t;
    k[3][9] = -t;
    k[9][3] = -t;
    k[9][9] = t;
    // Bending in the x–y plane (uy, rz).
    let c = p.eiz / (l * l * l);
    let plane = [
        [12.0, 6.0 * l, -12.0, 6.0 * l],
        [6.0 * l, 4.0 * l * l, -6.0 * l, 2.0 * l * l],
        [-12.0, -6.0 * l, 12.0, -6.0 * l],
        [6.0 * l, 2.0 * l * l, -6.0 * l, 4.0 * l * l],
    ];
    let at = [1, 5, 7, 11];
    for i in 0..4 {
        for j in 0..4 {
            k[at[i]][at[j]] += c * plane[i][j];
        }
    }
    // Bending in the x–z plane (uz, ry): rotations about y run against the slope.
    let c = p.eiy / (l * l * l);
    let plane = [
        [12.0, -6.0 * l, -12.0, -6.0 * l],
        [-6.0 * l, 4.0 * l * l, 6.0 * l, 2.0 * l * l],
        [-12.0, 6.0 * l, 12.0, 6.0 * l],
        [-6.0 * l, 2.0 * l * l, 6.0 * l, 4.0 * l * l],
    ];
    let at = [2, 4, 8, 10];
    for i in 0..4 {
        for j in 0..4 {
            k[at[i]][at[j]] += c * plane[i][j];
        }
    }
    k
}

/// Four-point Gauss–Legendre nodes and weights on `[-1, 1]`.
const GAUSS: [(f64, f64); 4] = [
    (-0.861_136_311_594_052_6, 0.347_854_845_137_453_86),
    (-0.339_981_043_584_856_3, 0.652_145_154_862_546_1),
    (0.339_981_043_584_856_3, 0.652_145_154_862_546_1),
    (0.861_136_311_594_052_6, 0.347_854_845_137_453_86),
];

/// Adds the work-equivalent nodal loads of a force vector `q` (local components) acting at `x`,
/// scaled by `weight`.
fn add_force(fe: &mut Vec12, l: f64, x: f64, q: Vec3, weight: f64) {
    let s = (x / l).clamp(0.0, 1.0);
    let n = shape(l, x.clamp(0.0, l));
    fe[0] += weight * q[0] * (1.0 - s);
    fe[6] += weight * q[0] * s;
    fe[1] += weight * q[1] * n[0];
    fe[5] += weight * q[1] * n[1];
    fe[7] += weight * q[1] * n[2];
    fe[11] += weight * q[1] * n[3];
    fe[2] += weight * q[2] * n[0];
    fe[4] -= weight * q[2] * n[1];
    fe[8] += weight * q[2] * n[2];
    fe[10] -= weight * q[2] * n[3];
}

/// A load in local components, over a span.
#[derive(Clone, Copy)]
enum LocalLoad {
    Distributed {
        w1: Vec3,
        w2: Vec3,
        from: f64,
        to: f64,
    },
    Point {
        p: Vec3,
        a: f64,
    },
}

fn local_loads(model: &SpaceModel, member: usize, axes: &[Vec3; 3]) -> Vec<LocalLoad> {
    let mut out = Vec::new();
    for l in model.member_loads.iter().filter(|l| l.member == member) {
        out.push(match l.kind {
            SpaceLoadKind::Distributed {
                w1,
                w2,
                from,
                to,
                global,
            } => LocalLoad::Distributed {
                w1: if global { to_local(axes, w1) } else { w1 },
                w2: if global { to_local(axes, w2) } else { w2 },
                from,
                to,
            },
            SpaceLoadKind::Point { p, a, global } => LocalLoad::Point {
                p: if global { to_local(axes, p) } else { p },
                a,
            },
        });
    }
    out
}

fn intensity(w1: Vec3, w2: Vec3, from: f64, to: f64, x: f64) -> Vec3 {
    let t = if to > from {
        (x - from) / (to - from)
    } else {
        0.0
    };
    [
        w1[0] + (w2[0] - w1[0]) * t,
        w1[1] + (w2[1] - w1[1]) * t,
        w1[2] + (w2[2] - w1[2]) * t,
    ]
}

/// The equivalent nodal loads of the loads on a member, in local axes.
fn equivalent(l: f64, loads: &[LocalLoad]) -> Vec12 {
    let mut fe = [0.0; 12];
    for load in loads {
        match *load {
            LocalLoad::Point { p, a } => add_force(&mut fe, l, a, p, 1.0),
            LocalLoad::Distributed { w1, w2, from, to } => {
                let half = (to - from) / 2.0;
                let mid = (to + from) / 2.0;
                for (g, w) in GAUSS {
                    let x = mid + half * g;
                    let q = intensity(w1, w2, from, to, x);
                    add_force(&mut fe, l, x, q, w * half);
                }
            }
        }
    }
    fe
}

/// The result of condensing out the released degrees of freedom of a member.
struct Condensed {
    /// The stiffness with the releases condensed.
    k: Mat12,
    /// The equivalent loads with the releases condensed.
    fe: Vec12,
    /// The released degrees of freedom.
    released: Vec<usize>,
}

fn condense(k: &Mat12, fe: &Vec12, released: Vec<usize>) -> Result<Condensed> {
    if released.is_empty() {
        return Ok(Condensed {
            k: *k,
            fe: *fe,
            released,
        });
    }
    let kept: Vec<usize> = (0..12).filter(|i| !released.contains(i)).collect();
    let n = released.len();
    // Solve k_cc X = [k_cr | fe_c] by Gauss elimination with partial pivoting.
    let cols = kept.len() + 1;
    let mut a: Vec<Vec<f64>> = released
        .iter()
        .map(|&i| {
            let mut row: Vec<f64> = released.iter().map(|&j| k[i][j]).collect();
            row.extend(kept.iter().map(|&j| k[i][j]));
            row.push(fe[i]);
            row
        })
        .collect();
    for col in 0..n {
        let mut best = col;
        for r in col + 1..n {
            if a[r][col].abs() > a[best][col].abs() {
                best = r;
            }
        }
        if a[best][col].abs() < 1e-12 * k[released[col]][released[col]].abs().max(1.0) {
            return invalid("A hinge leaves a member with no stiffness for its own rotation");
        }
        a.swap(col, best);
        let pivot = a[col][col];
        for c in col..n + cols {
            a[col][c] /= pivot;
        }
        for r in 0..n {
            if r != col {
                let f = a[r][col];
                if f != 0.0 {
                    for c in col..n + cols {
                        let v = a[col][c];
                        a[r][c] -= f * v;
                    }
                }
            }
        }
    }
    let mut out_k = *k;
    let mut out_f = *fe;
    for (ri, &i) in kept.iter().enumerate() {
        for (rj, &j) in kept.iter().enumerate() {
            let mut sum = 0.0;
            for (c, &cdof) in released.iter().enumerate() {
                sum += k[i][cdof] * a[c][n + rj];
            }
            out_k[i][j] = k[i][j] - sum;
        }
        let mut sum = 0.0;
        for (c, &cdof) in released.iter().enumerate() {
            sum += k[i][cdof] * a[c][n + kept.len()];
        }
        out_f[i] = fe[i] - sum;
        let _ = ri;
    }
    for &c in &released {
        for j in 0..12 {
            out_k[c][j] = 0.0;
            out_k[j][c] = 0.0;
        }
        out_f[c] = 0.0;
    }
    Ok(Condensed {
        k: out_k,
        fe: out_f,
        released,
    })
}

impl Condensed {
    /// The displacements of the released degrees of freedom, given the others.
    fn complete(&self, k: &Mat12, fe: &Vec12, mut u: Vec12) -> Result<Vec12> {
        if self.released.is_empty() {
            return Ok(u);
        }
        let n = self.released.len();
        let mut a: Vec<Vec<f64>> = self
            .released
            .iter()
            .map(|&i| {
                let mut row: Vec<f64> = self.released.iter().map(|&j| k[i][j]).collect();
                let rhs: f64 = fe[i]
                    - (0..12)
                        .filter(|j| !self.released.contains(j))
                        .map(|j| k[i][j] * u[j])
                        .sum::<f64>();
                row.push(rhs);
                row
            })
            .collect();
        for col in 0..n {
            let mut best = col;
            for r in col + 1..n {
                if a[r][col].abs() > a[best][col].abs() {
                    best = r;
                }
            }
            a.swap(col, best);
            let pivot = a[col][col];
            if pivot.abs() < 1e-300 {
                return invalid("A hinge leaves a member with no stiffness for its own rotation");
            }
            for c in col..=n {
                a[col][c] /= pivot;
            }
            for r in 0..n {
                if r != col {
                    let f = a[r][col];
                    for c in col..=n {
                        let v = a[col][c];
                        a[r][c] -= f * v;
                    }
                }
            }
        }
        for (c, &dof) in self.released.iter().enumerate() {
            u[dof] = a[c][n];
        }
        Ok(u)
    }
}

fn released_dofs(m: &SpaceMember) -> Vec<usize> {
    let mut out = Vec::new();
    if m.kind == Kind::Truss {
        // A truss member carries only axial force; its bending and torsion do not exist.
        return out;
    }
    if m.release_start {
        out.extend([4, 5]);
    }
    if m.release_end {
        out.extend([10, 11]);
    }
    out
}

/// Everything about a member that does not depend on the displacements.
struct Prepared {
    length: f64,
    axes: [Vec3; 3],
    k: Mat12,
    fe: Vec12,
    condensed: Condensed,
    loads: Vec<LocalLoad>,
    props: Props,
}

fn prepare(model: &SpaceModel, i: usize, notes: &mut Vec<String>) -> Result<Prepared> {
    let m = &model.members[i];
    let (length, axes) = member_axes(
        model.nodes[m.start].position(),
        model.nodes[m.end].position(),
        m.roll,
    )?;
    let p = props(model, i, notes)?;
    let k = local_stiffness(&p, length, m.kind);
    let loads = local_loads(model, i, &axes);
    let mut fe = equivalent(length, &loads);
    if m.kind == Kind::Truss {
        if loads
            .iter()
            .any(|l| matches!(l, LocalLoad::Distributed { w1, w2, .. } if w1[1..].iter().chain(&w2[1..]).any(|v| *v != 0.0)) || matches!(l, LocalLoad::Point { p, .. } if p[1] != 0.0 || p[2] != 0.0))
        {
            return invalid(format!(
                "Member {} is a truss member: it can carry only axial loads",
                m.name
            ));
        }
        for (dof, v) in fe.iter_mut().enumerate() {
            if dof != 0 && dof != 6 {
                *v = 0.0;
            }
        }
    }
    let condensed = condense(&k, &fe, released_dofs(m))?;
    Ok(Prepared {
        length,
        axes,
        k,
        fe,
        condensed,
        loads,
        props: p,
    })
}

// ---------------------------------------------------------------------------------------------
// Solving

/// Solves `a x = b` for a symmetric positive-definite matrix stored by rows, in place. On a
/// failed pivot it returns the index of the degree of freedom that has no stiffness.
fn cholesky_solve(
    a: &mut [f64],
    n: usize,
    diag: &[f64],
    b: &mut [f64],
) -> std::result::Result<(), usize> {
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        if !d.is_finite() || d <= 1e-10 * diag[j].max(f64::MIN_POSITIVE) {
            return Err(j);
        }
        let d = d.sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s -= a[i * n + k] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    for i in (0..n).rev() {
        let mut s = b[i];
        for k in i + 1..n {
            s -= a[k * n + i] * b[k];
        }
        b[i] = s / a[i * n + i];
    }
    Ok(())
}

/// The global system of a model: stiffness, loads, and which degrees of freedom are held.
pub(crate) struct System {
    pub n: usize,
    pub k: Vec<f64>,
    pub f: Vec<f64>,
    pub held: Vec<bool>,
    pub prescribed: Vec<f64>,
    pub notes: Vec<String>,
}

fn assemble(model: &SpaceModel) -> Result<(System, Vec<Prepared>)> {
    model.validate()?;
    let n = model.nodes.len() * 6;
    let mut k = vec![0.0; n * n];
    let mut f = vec![0.0; n];
    let mut notes = Vec::new();
    let mut prepared = Vec::with_capacity(model.members.len());
    for (i, m) in model.members.iter().enumerate() {
        let p = prepare(model, i, &mut notes)?;
        let dofs: Vec<usize> = (0..12)
            .map(|d| {
                let node = if d < 6 { m.start } else { m.end };
                node * 6 + d % 6
            })
            .collect();
        // Global stiffness: Tᵀ k T, applied block by block through the rotation.
        let kg = to_global_matrix(&p.axes, &p.condensed.k);
        for (a, &ga) in dofs.iter().enumerate() {
            for (b, &gb) in dofs.iter().enumerate() {
                k[ga * n + gb] += kg[a][b];
            }
        }
        let fg = global_of(&p.axes, &p.condensed.fe);
        for (a, &ga) in dofs.iter().enumerate() {
            f[ga] += fg[a];
        }
        prepared.push(p);
    }
    let mut held = vec![false; n];
    let mut prescribed = vec![0.0; n];
    for s in &model.supports {
        for d in 0..6 {
            let dof = s.node * 6 + d;
            if s.fixed[d] {
                held[dof] = true;
                prescribed[dof] += s.prescribed[d];
            } else if s.spring[d] > 0.0 {
                k[dof * n + dof] += s.spring[d];
            }
        }
    }
    for l in &model.node_loads {
        for d in 0..6 {
            f[l.node * 6 + d] += l.f[d];
        }
    }
    // A degree of freedom no member gives stiffness to is held where nothing pushes on it.
    let top = (0..n).map(|i| k[i * n + i]).fold(0.0_f64, f64::max);
    let mut loose = Vec::new();
    for dof in 0..n {
        if !held[dof] && k[dof * n + dof] <= 1e-12 * top {
            if f[dof].abs() > 0.0 {
                let node = &model.nodes[dof / 6];
                return Err(Error::Mechanism(format!(
                    "Node {} is loaded in {} but nothing gives it stiffness in that direction",
                    node.name,
                    DOF_NAMES[dof % 6]
                )));
            }
            held[dof] = true;
            loose.push(format!(
                "{} {}",
                model.nodes[dof / 6].name,
                DOF_NAMES[dof % 6]
            ));
        }
    }
    if !loose.is_empty() {
        let mut shown = loose.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        if loose.len() > 6 {
            shown.push_str(", …");
        }
        notes.push(format!(
            "{} directions had no stiffness and were held: {shown}",
            loose.len()
        ));
    }
    Ok((
        System {
            n,
            k,
            f,
            held,
            prescribed,
            notes,
        },
        prepared,
    ))
}

fn to_global_matrix(axes: &[Vec3; 3], k: &Mat12) -> Mat12 {
    // kg = Tᵀ k T with T the block-diagonal rotation into local axes.
    let mut t = [[0.0; 12]; 12];
    for block in 0..4 {
        for r in 0..3 {
            for c in 0..3 {
                t[3 * block + r][3 * block + c] = axes[r][c];
            }
        }
    }
    let mut kt = [[0.0; 12]; 12];
    for i in 0..12 {
        for j in 0..12 {
            let mut s = 0.0;
            for m in 0..12 {
                s += k[i][m] * t[m][j];
            }
            kt[i][j] = s;
        }
    }
    let mut out = [[0.0; 12]; 12];
    for i in 0..12 {
        for j in 0..12 {
            let mut s = 0.0;
            for m in 0..12 {
                s += t[m][i] * kt[m][j];
            }
            out[i][j] = s;
        }
    }
    out
}

/// Solves the global system, returning every displacement.
pub(crate) fn solve_system(model: &SpaceModel, sys: &System) -> Result<Vec<f64>> {
    let n = sys.n;
    let free: Vec<usize> = (0..n).filter(|&i| !sys.held[i]).collect();
    let mut u = sys.prescribed.clone();
    if free.is_empty() {
        return Ok(u);
    }
    let nf = free.len();
    let mut a = vec![0.0; nf * nf];
    let mut rhs = vec![0.0; nf];
    let mut diag = vec![0.0; nf];
    for (r, &i) in free.iter().enumerate() {
        let mut b = sys.f[i];
        for (c, &j) in free.iter().enumerate() {
            a[r * nf + c] = sys.k[i * n + j];
        }
        for j in 0..n {
            if sys.held[j] && sys.prescribed[j] != 0.0 {
                b -= sys.k[i * n + j] * sys.prescribed[j];
            }
        }
        rhs[r] = b;
        diag[r] = sys.k[i * n + i];
    }
    if let Err(pivot) = cholesky_solve(&mut a, nf, &diag, &mut rhs) {
        let dof = free.get(pivot).copied().unwrap_or(0);
        let node = &model.nodes[dof / 6];
        return Err(Error::Mechanism(format!(
            "The structure is a mechanism or is not held in place: node {} can move in {} with no resistance. Add supports or members",
            node.name,
            DOF_NAMES[dof % 6]
        )));
    }
    for (r, &i) in free.iter().enumerate() {
        u[i] = rhs[r];
    }
    if u.iter().any(|v| !v.is_finite()) {
        return Err(Error::Mechanism(
            "The solution is not finite: the structure is badly conditioned".into(),
        ));
    }
    Ok(u)
}

/// The internal forces of a member at `x`, from the force it receives at its start.
fn internal_at(q_start: &Vec12, loads: &[LocalLoad], x: f64) -> [f64; 6] {
    let mut fx = 0.0;
    let mut fy = 0.0;
    let mut fz = 0.0;
    // ∫(s − x) q ds, for the moments.
    let mut my_load = 0.0;
    let mut mz_load = 0.0;
    for load in loads {
        match *load {
            LocalLoad::Point { p, a } => {
                if a <= x {
                    fx += p[0];
                    fy += p[1];
                    fz += p[2];
                    mz_load += (a - x) * p[1];
                    my_load += (a - x) * p[2];
                }
            }
            LocalLoad::Distributed { w1, w2, from, to } => {
                let end = to.min(x);
                if end > from {
                    let half = (end - from) / 2.0;
                    let mid = (end + from) / 2.0;
                    for (g, w) in GAUSS {
                        let s = mid + half * g;
                        let q = intensity(w1, w2, from, to, s);
                        let weight = w * half;
                        fx += weight * q[0];
                        fy += weight * q[1];
                        fz += weight * q[2];
                        mz_load += weight * (s - x) * q[1];
                        my_load += weight * (s - x) * q[2];
                    }
                }
            }
        }
    }
    let n = -(q_start[0] + fx);
    let vy = q_start[1] + fy;
    let vz = q_start[2] + fz;
    let t = -q_start[3];
    let mz = -(q_start[5] - x * q_start[1] + mz_load);
    let my = -(q_start[4] + x * q_start[2] - my_load);
    [n, vy, vz, t, my, mz]
}

/// The diagrams of a member from its end forces and displacements.
fn member_result(
    model: &SpaceModel,
    i: usize,
    prep: &Prepared,
    u_local: &Vec12,
    q: Vec12,
) -> SpaceMemberResult {
    let m = &model.members[i];
    let l = prep.length;
    let steps = STATIONS - 1;
    let mut x = Vec::with_capacity(STATIONS);
    let mut forces = Vec::with_capacity(STATIONS);
    let mut mids = Vec::with_capacity(steps);
    for s in 0..STATIONS {
        let xs = l * s as f64 / steps as f64;
        x.push(xs);
        forces.push(internal_at(&q, &prep.loads, xs));
        if s < steps {
            let xm = l * (s as f64 + 0.5) / steps as f64;
            mids.push(internal_at(&q, &prep.loads, xm));
        }
    }
    let col = |c: usize| -> Vec<f64> { forces.iter().map(|f| f[c]).collect() };
    let (eiy, eiz) = (prep.props.eiy, prep.props.eiz);
    // Deflections: integrate the curvature twice, then fix the two constants on the end values.
    let curve = |moment: usize, scale: f64, ei: f64, start: f64, end: f64| -> Vec<f64> {
        let h = l / steps as f64;
        let k = |f: &[f64; 6]| scale * f[moment] / ei;
        let mut theta = vec![0.0; STATIONS];
        let mut v = vec![0.0; STATIONS];
        for s in 0..steps {
            let (k0, km, k1) = (k(&forces[s]), k(&mids[s]), k(&forces[s + 1]));
            theta[s + 1] = theta[s] + h / 6.0 * (k0 + 4.0 * km + k1);
            v[s + 1] = v[s] + h * (theta[s] + theta[s + 1]) / 2.0 + h * h * (k0 - k1) / 12.0;
        }
        let slope = (end - start - v[steps]) / l;
        (0..STATIONS).map(|s| start + v[s] + slope * x[s]).collect()
    };
    let (dy, dz) = if m.kind == Kind::Truss {
        let line =
            |a: f64, b: f64| -> Vec<f64> { x.iter().map(|xs| a + (b - a) * xs / l).collect() };
        (line(u_local[1], u_local[7]), line(u_local[2], u_local[8]))
    } else {
        (
            curve(5, 1.0, eiz, u_local[1], u_local[7]),
            curve(4, -1.0, eiy, u_local[2], u_local[8]),
        )
    };
    let dx: Vec<f64> = x
        .iter()
        .map(|xs| u_local[0] + (u_local[6] - u_local[0]) * xs / l)
        .collect();
    let (n, my, mz) = (col(0), col(4), col(5));
    let sec = &model.sections[m.section];
    let mat = &model.materials[m.material];
    let iy = if sec.iy > 0.0 { sec.iy } else { sec.i };
    let mut max_stress = 0.0_f64;
    for s in 0..STATIONS {
        let bending_z = mz[s].abs() * sec.depth / 2.0 / sec.i;
        let bending_y = if sec.width > 0.0 {
            my[s].abs() * sec.width / 2.0 / iy
        } else {
            0.0
        };
        max_stress = max_stress.max(n[s].abs() / sec.a + bending_z + bending_y);
    }
    SpaceMemberResult {
        length: l,
        axes: prep.axes,
        end_forces: q,
        x,
        n,
        vy: col(1),
        vz: col(2),
        t: col(3),
        my,
        mz,
        dx,
        dy,
        dz,
        max_stress,
        utilisation: if mat.fy > 0.0 {
            max_stress / mat.fy
        } else {
            0.0
        },
    }
}

/// Solves a space frame by the direct stiffness method.
pub fn solve_space(model: &SpaceModel) -> Result<SpaceSolution> {
    let (mut sys, prepared) = assemble(model)?;
    let u = solve_system(model, &sys)?;
    let n = sys.n;

    // Reactions: what the supports must push with so that every held direction balances.
    let mut reaction = vec![0.0; n];
    for dof in 0..n {
        if sys.held[dof] {
            let mut r = -sys.f[dof];
            for j in 0..n {
                r += sys.k[dof * n + j] * u[j];
            }
            reaction[dof] = r;
        }
    }
    // Springs push back with k·u; the held ones are already counted.
    let mut reactions = Vec::new();
    for s in &model.supports {
        let mut f = [0.0; 6];
        let mut any = false;
        for (d, value) in f.iter_mut().enumerate() {
            let dof = s.node * 6 + d;
            if s.fixed[d] {
                *value = reaction[dof];
                any = true;
            } else if s.spring[d] > 0.0 {
                *value = -s.spring[d] * u[dof];
                any = true;
            }
        }
        if any {
            reactions.push(SpaceReaction { node: s.node, f });
        }
    }

    // Equilibrium of all the loads and reactions about the origin.
    let mut residual = [0.0; 6];
    let mut scale = 0.0_f64;
    let mut totals = vec![0.0; n];
    totals.copy_from_slice(&sys.f);
    for r in &reactions {
        for d in 0..6 {
            totals[r.node * 6 + d] += r.f[d];
        }
    }
    for (i, node) in model.nodes.iter().enumerate() {
        let force = [totals[i * 6], totals[i * 6 + 1], totals[i * 6 + 2]];
        let moment = [totals[i * 6 + 3], totals[i * 6 + 4], totals[i * 6 + 5]];
        let arm = cross(node.position(), force);
        for d in 0..3 {
            residual[d] += force[d];
            residual[3 + d] += moment[d] + arm[d];
        }
        scale = scale
            .max(sys.f[i * 6].abs())
            .max(sys.f[i * 6 + 1].abs())
            .max(sys.f[i * 6 + 2].abs());
    }
    let reach = model
        .nodes
        .iter()
        .map(|n| n.x.abs().max(n.y.abs()).max(n.z.abs()))
        .fold(1.0_f64, f64::max);
    let mut moment_scale = 0.0_f64;
    for i in 0..model.nodes.len() {
        for d in 3..6 {
            moment_scale = moment_scale.max(sys.f[i * 6 + d].abs());
        }
    }
    scale = scale.max(moment_scale / reach).max(0.0);

    let displacements: Vec<[f64; 6]> = (0..model.nodes.len())
        .map(|i| {
            let mut d = [0.0; 6];
            d.copy_from_slice(&u[i * 6..i * 6 + 6]);
            d
        })
        .collect();

    let mut members = Vec::with_capacity(model.members.len());
    for (i, prep) in prepared.iter().enumerate() {
        let m = &model.members[i];
        let mut ug = [0.0; 12];
        ug[..6].copy_from_slice(&displacements[m.start]);
        ug[6..].copy_from_slice(&displacements[m.end]);
        let ul = local_of(&prep.axes, &ug);
        let ul = prep.condensed.complete(&prep.k, &prep.fe, ul)?;
        let mut q = [0.0; 12];
        for r in 0..12 {
            let mut s = -prep.fe[r];
            for c in 0..12 {
                s += prep.k[r][c] * ul[c];
            }
            q[r] = s;
        }
        // A truss member's end forces are axial by construction.
        members.push(member_result(model, i, prep, &ul, q));
    }
    sys.notes.dedup();
    Ok(SpaceSolution {
        displacements,
        reactions,
        members,
        residual,
        scale,
        notes: sys.notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sections;

    fn steel() -> Material {
        Material {
            name: "Steel".into(),
            e: 210e9,
            fy: 275e6,
            density: 7850.0,
            nu: 0.3,
        }
    }

    fn model(nodes: &[[f64; 3]], members: &[(usize, usize)]) -> SpaceModel {
        let section = sections::rectangle("S", 0.05, 0.1).unwrap();
        SpaceModel {
            materials: vec![steel()],
            sections: vec![section],
            nodes: nodes
                .iter()
                .enumerate()
                .map(|(i, p)| SpaceNode {
                    name: format!("N{i}"),
                    x: p[0],
                    y: p[1],
                    z: p[2],
                })
                .collect(),
            members: members
                .iter()
                .enumerate()
                .map(|(i, &(a, b))| SpaceMember {
                    name: format!("M{i}"),
                    start: a,
                    end: b,
                    material: 0,
                    section: 0,
                    kind: Kind::Frame,
                    release_start: false,
                    release_end: false,
                    roll: 0.0,
                })
                .collect(),
            ..SpaceModel::default()
        }
    }

    fn fixed_support(node: usize) -> SpaceSupport {
        SpaceSupport {
            node,
            fixed: [true; 6],
            spring: [0.0; 6],
            prescribed: [0.0; 6],
        }
    }

    fn close(a: f64, b: f64, rel: f64, what: &str) {
        assert!(
            (a - b).abs() <= rel * b.abs().max(1e-12),
            "{what}: {a} against {b}"
        );
    }

    const EIZ: f64 = 210e9 * 0.05 * 0.1 * 0.1 * 0.1 / 12.0;
    const EIY: f64 = 210e9 * 0.1 * 0.05 * 0.05 * 0.05 / 12.0;

    #[test]
    fn local_axes_follow_the_documented_convention() {
        let (l, ax) = member_axes([0.0; 3], [2.0, 0.0, 0.0], 0.0).unwrap();
        assert_eq!(l, 2.0);
        assert_eq!(ax, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        // A column going up has local y towards −X and local z along Z.
        let (_, ax) = member_axes([0.0; 3], [0.0, 3.0, 0.0], 0.0).unwrap();
        assert_eq!(ax[1], [-1.0, 0.0, 0.0]);
        assert_eq!(ax[2], [0.0, 0.0, 1.0]);
        // A member along Z has a horizontal local z and its y still points up.
        let (_, ax) = member_axes([0.0; 3], [0.0, 0.0, 4.0], 0.0).unwrap();
        assert_eq!(ax[1], [0.0, 1.0, 0.0]);
        assert!(member_axes([1.0; 3], [1.0; 3], 0.0).is_err());
        // The axes are always orthonormal and right-handed, rolled or not.
        let (_, ax) = member_axes([0.0; 3], [1.0, 2.0, 3.0], 0.7).unwrap();
        for i in 0..3 {
            close(dot(ax[i], ax[i]), 1.0, 1e-12, "unit");
            for j in 0..i {
                assert!(dot(ax[i], ax[j]).abs() < 1e-12);
            }
        }
        let z = cross(ax[0], ax[1]);
        for d in 0..3 {
            close(z[d] + 1.0, ax[2][d] + 1.0, 1e-12, "right-handed");
        }
    }

    #[test]
    fn a_cantilever_deflects_by_pl3_over_3ei_in_both_planes() {
        let mut m = model(&[[0.0; 3], [3.0, 0.0, 0.0]], &[(0, 1)]);
        m.supports.push(fixed_support(0));
        m.node_loads.push(SpaceNodeLoad {
            node: 1,
            f: [0.0, -10e3, 4e3, 0.0, 0.0, 0.0],
        });
        let s = solve_space(&m).unwrap();
        let tip = s.displacements[1];
        close(tip[1], -10e3 * 27.0 / (3.0 * EIZ), 1e-9, "uy");
        close(tip[2], 4e3 * 27.0 / (3.0 * EIY), 1e-9, "uz");
        close(tip[5], -10e3 * 9.0 / (2.0 * EIZ), 1e-9, "rz");
        close(tip[4], -4e3 * 9.0 / (2.0 * EIY), 1e-9, "ry");
        // The reactions balance the load and the diagram along the member agrees.
        let r = &s.reactions[0].f;
        close(r[1], 10e3, 1e-9, "Ry");
        close(r[2], -4e3, 1e-9, "Rz");
        close(r[5], 30e3, 1e-9, "Mz");
        close(r[4], 12e3, 1e-9, "My");
        let res = &s.members[0];
        close(res.dy[STATIONS - 1], tip[1], 1e-6, "diagram uy");
        close(res.dz[STATIONS - 1], tip[2], 1e-6, "diagram uz");
        close(res.mz[0], -30e3, 1e-9, "Mz at the root");
        assert!(res.mz[STATIONS - 1].abs() < 1e-6);
        let worst = s.residual.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
        assert!(worst < 1e-6 * s.scale.max(1.0), "{:?}", s.residual);
    }

    #[test]
    fn a_torque_twists_a_bar_by_tl_over_gj() {
        let mut m = model(&[[0.0; 3], [2.0, 0.0, 0.0]], &[(0, 1)]);
        m.sections[0] = sections::circle("C", 0.08).unwrap();
        m.supports.push(fixed_support(0));
        m.node_loads.push(SpaceNodeLoad {
            node: 1,
            f: [0.0, 0.0, 0.0, 500.0, 0.0, 0.0],
        });
        let s = solve_space(&m).unwrap();
        let g = 210e9 / (2.0 * 1.3);
        let j = std::f64::consts::PI * 0.08_f64.powi(4) / 32.0;
        close(s.displacements[1][3], 500.0 * 2.0 / (g * j), 1e-9, "twist");
        close(s.members[0].t[10], 500.0, 1e-9, "torque");
    }

    #[test]
    fn an_axial_load_stretches_a_bar_by_pl_over_ea() {
        let mut m = model(&[[0.0; 3], [0.0, 2.0, 0.0]], &[(0, 1)]);
        m.supports.push(fixed_support(0));
        m.node_loads.push(SpaceNodeLoad {
            node: 1,
            f: [0.0, 50e3, 0.0, 0.0, 0.0, 0.0],
        });
        let s = solve_space(&m).unwrap();
        close(
            s.displacements[1][1],
            50e3 * 2.0 / (210e9 * 0.005),
            1e-9,
            "stretch",
        );
        close(s.members[0].n[3], 50e3, 1e-9, "axial force");
    }

    #[test]
    fn a_uniform_load_on_a_beam_gives_the_textbook_midspan_deflection() {
        let mut m = model(&[[0.0; 3], [6.0, 0.0, 0.0]], &[(0, 1)]);
        m.supports.push(SpaceSupport {
            node: 0,
            fixed: [true, true, true, true, false, false],
            spring: [0.0; 6],
            prescribed: [0.0; 6],
        });
        m.supports.push(SpaceSupport {
            node: 1,
            fixed: [false, true, true, false, false, false],
            spring: [0.0; 6],
            prescribed: [0.0; 6],
        });
        m.member_loads.push(SpaceMemberLoad {
            member: 0,
            kind: SpaceLoadKind::Distributed {
                w1: [0.0, -8e3, 0.0],
                w2: [0.0, -8e3, 0.0],
                from: 0.0,
                to: 6.0,
                global: true,
            },
        });
        let s = solve_space(&m).unwrap();
        let mid = &s.members[0];
        close(
            mid.dy[20],
            -5.0 * 8e3 * 6.0_f64.powi(4) / (384.0 * EIZ),
            1e-6,
            "midspan",
        );
        close(mid.mz[20], 8e3 * 36.0 / 8.0, 1e-9, "wl²/8");
        close(s.reactions[0].f[1], 24e3, 1e-9, "reaction");
        close(mid.vy[0], 24e3, 1e-9, "shear at the start");
    }

    #[test]
    fn a_plane_frame_gives_the_results_of_the_plane_solver() {
        use crate::{examples, solve, text};
        let plane = text::parse(examples::find("portal").unwrap().text).unwrap();
        let reference = solve(&plane).unwrap();
        let mut m = SpaceModel {
            title: plane.title.clone(),
            materials: plane.materials.clone(),
            sections: plane.sections.clone(),
            nodes: plane
                .nodes
                .iter()
                .map(|n| SpaceNode {
                    name: n.name.clone(),
                    x: n.x,
                    y: n.y,
                    z: 0.0,
                })
                .collect(),
            members: plane
                .members
                .iter()
                .map(|p| SpaceMember {
                    name: p.name.clone(),
                    start: p.start,
                    end: p.end,
                    material: p.material,
                    section: p.section,
                    kind: p.kind,
                    release_start: p.release_start,
                    release_end: p.release_end,
                    roll: 0.0,
                })
                .collect(),
            ..SpaceModel::default()
        };
        for s in &plane.supports {
            m.supports.push(SpaceSupport {
                node: s.node,
                fixed: [s.fixed[0], s.fixed[1], true, true, true, s.fixed[2]],
                spring: [0.0; 6],
                prescribed: [0.0; 6],
            });
        }
        for l in &plane.node_loads {
            m.node_loads.push(SpaceNodeLoad {
                node: l.node,
                f: [l.f[0], l.f[1], 0.0, 0.0, 0.0, l.f[2]],
            });
        }
        for l in &plane.member_loads {
            if let crate::LoadKind::Distributed { w1, w2, from, to } = l.kind {
                m.member_loads.push(SpaceMemberLoad {
                    member: l.member,
                    kind: SpaceLoadKind::Distributed {
                        w1: [0.0, w1, 0.0],
                        w2: [0.0, w2, 0.0],
                        from,
                        to,
                        global: false,
                    },
                });
            }
        }
        let s = solve_space(&m).unwrap();
        let scale = reference
            .displacements
            .iter()
            .flatten()
            .fold(0.0_f64, |a, v| a.max(v.abs()));
        for (i, d) in reference.displacements.iter().enumerate() {
            close(s.displacements[i][0] + scale, d[0] + scale, 1e-9, "ux");
            close(s.displacements[i][1] + scale, d[1] + scale, 1e-9, "uy");
            close(s.displacements[i][5] + scale, d[2] + scale, 1e-7, "rz");
        }
        let force_scale = reference
            .members
            .iter()
            .flat_map(|r| r.end_forces)
            .fold(0.0_f64, |a, v| a.max(v.abs()));
        for (a, b) in s.members.iter().zip(&reference.members) {
            let ours = [
                a.end_forces[0],
                a.end_forces[1],
                a.end_forces[5],
                a.end_forces[6],
                a.end_forces[7],
                a.end_forces[11],
            ];
            for (x, y) in ours.iter().zip(&b.end_forces) {
                close(x + force_scale, y + force_scale, 1e-9, "end force");
            }
        }
    }

    #[test]
    fn a_hinge_at_the_end_leaves_the_propped_cantilever() {
        let mut m = model(&[[0.0; 3], [4.0, 0.0, 0.0]], &[(0, 1)]);
        m.members[0].release_start = true;
        m.supports.push(SpaceSupport {
            node: 0,
            fixed: [true, true, true, true, false, false],
            spring: [0.0; 6],
            prescribed: [0.0; 6],
        });
        m.supports.push(fixed_support(1));
        m.member_loads.push(SpaceMemberLoad {
            member: 0,
            kind: SpaceLoadKind::Distributed {
                w1: [0.0, -6e3, 0.0],
                w2: [0.0, -6e3, 0.0],
                from: 0.0,
                to: 4.0,
                global: false,
            },
        });
        let s = solve_space(&m).unwrap();
        // A pin at one end and fixed at the other under a uniform load: R = 3wL/8, M = wL²/8.
        close(
            s.reactions[0].f[1],
            3.0 * 6e3 * 4.0 / 8.0,
            1e-9,
            "pin reaction",
        );
        close(s.reactions[1].f[5], -6e3 * 16.0 / 8.0, 1e-9, "fixed moment");
        assert!(s.members[0].mz[0].abs() < 1e-6, "no moment at the hinge");
    }

    #[test]
    fn a_horizontal_l_frame_twists_its_arm_under_a_load_at_the_tip() {
        // An arm along X, then a second arm along Z: a vertical load at the tip bends the first
        // and twists it, and the torque in it is the load times the lever of the second arm.
        let mut m = model(
            &[[0.0; 3], [3.0, 0.0, 0.0], [3.0, 0.0, 2.0]],
            &[(0, 1), (1, 2)],
        );
        m.supports.push(fixed_support(0));
        m.node_loads.push(SpaceNodeLoad {
            node: 2,
            f: [0.0, -5e3, 0.0, 0.0, 0.0, 0.0],
        });
        let s = solve_space(&m).unwrap();
        let a = &s.members[0];
        close(a.t[20], 5e3 * 2.0, 1e-6, "torque");
        close(a.mz[0].abs(), 5e3 * 3.0, 1e-6, "root bending");
        let worst = s.residual.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
        assert!(worst < 1e-6 * s.scale.max(1.0), "{:?}", s.residual);
    }

    #[test]
    fn a_space_truss_carries_its_load_by_axial_forces() {
        // A tripod: three bars from the ground to one apex, loaded straight down.
        let mut m = model(
            &[
                [0.0, 0.0, 0.0],
                [4.0, 0.0, 0.0],
                [2.0, 0.0, 3.0],
                [2.0, 3.0, 1.0],
            ],
            &[(0, 3), (1, 3), (2, 3)],
        );
        for member in &mut m.members {
            member.kind = Kind::Truss;
        }
        for n in 0..3 {
            m.supports.push(SpaceSupport {
                node: n,
                fixed: [true, true, true, false, false, false],
                spring: [0.0; 6],
                prescribed: [0.0; 6],
            });
        }
        m.node_loads.push(SpaceNodeLoad {
            node: 3,
            f: [0.0, -30e3, 0.0, 0.0, 0.0, 0.0],
        });
        let s = solve_space(&m).unwrap();
        // The vertical parts of the three bar forces carry the 30 kN.
        let mut vertical = 0.0;
        for (i, r) in s.members.iter().enumerate() {
            let a = m.nodes[m.members[i].start].position();
            let b = m.nodes[m.members[i].end].position();
            let l = r.length;
            let n = r.n[0];
            assert!(n < 0.0, "every bar is in compression");
            vertical += -n * (b[1] - a[1]) / l;
        }
        close(vertical, 30e3, 1e-9, "vertical balance");
        assert!(s.notes.iter().any(|n| n.contains("no stiffness")));
        let worst = s.residual.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
        assert!(worst < 1e-6 * s.scale.max(1.0), "{:?}", s.residual);
    }

    #[test]
    fn a_spring_support_and_a_settlement_move_the_structure() {
        let mut m = model(&[[0.0; 3], [2.0, 0.0, 0.0]], &[(0, 1)]);
        m.supports.push(fixed_support(0));
        m.supports.push(SpaceSupport {
            node: 1,
            fixed: [false; 6],
            spring: [0.0, 1e6, 0.0, 0.0, 0.0, 0.0],
            prescribed: [0.0; 6],
        });
        m.node_loads.push(SpaceNodeLoad {
            node: 1,
            f: [0.0, -10e3, 0.0, 0.0, 0.0, 0.0],
        });
        let s = solve_space(&m).unwrap();
        // The beam (3EI/L³) and the spring share the load as springs in parallel.
        let kb = 3.0 * EIZ / 8.0;
        close(
            s.displacements[1][1],
            -10e3 / (kb + 1e6),
            1e-9,
            "shared deflection",
        );
        // A settling fixed support drags a simply supported pair of nodes by its amount.
        let mut m = model(&[[0.0; 3], [2.0, 0.0, 0.0]], &[(0, 1)]);
        m.supports.push(fixed_support(0));
        let mut settle = fixed_support(1);
        settle.prescribed[1] = -0.01;
        m.supports.push(settle);
        let s = solve_space(&m).unwrap();
        close(s.displacements[1][1], -0.01, 1e-12, "settlement");
        close(
            s.reactions[0].f[1],
            12.0 * EIZ * 0.01 / 8.0,
            1e-9,
            "settlement shear",
        );
    }

    #[test]
    fn mechanisms_and_bad_input_are_refused_with_a_reason() {
        let m = model(&[[0.0; 3], [2.0, 0.0, 0.0]], &[(0, 1)]);
        let e = solve_space(&m).unwrap_err();
        assert!(matches!(e, Error::Mechanism(_)), "{e}");
        let mut pinned = model(&[[0.0; 3], [2.0, 0.0, 0.0]], &[(0, 1)]);
        pinned.supports.push(SpaceSupport {
            node: 0,
            fixed: [true, true, true, false, false, false],
            spring: [0.0; 6],
            prescribed: [0.0; 6],
        });
        assert!(matches!(solve_space(&pinned), Err(Error::Mechanism(_))));
        let mut bad = model(&[[0.0; 3], [0.0; 3]], &[(0, 1)]);
        bad.supports.push(fixed_support(0));
        assert!(matches!(solve_space(&bad), Err(Error::Invalid(_))));
        let mut nan = model(&[[0.0; 3], [f64::NAN, 0.0, 0.0]], &[(0, 1)]);
        nan.supports.push(fixed_support(0));
        assert!(solve_space(&nan).is_err());
        // A load beyond the member is refused, and so is a transverse load on a truss bar.
        let mut m = model(&[[0.0; 3], [2.0, 0.0, 0.0]], &[(0, 1)]);
        m.supports.push(fixed_support(0));
        m.member_loads.push(SpaceMemberLoad {
            member: 0,
            kind: SpaceLoadKind::Point {
                p: [0.0, 1.0, 0.0],
                a: 3.0,
                global: false,
            },
        });
        assert!(solve_space(&m).is_err());
        m.member_loads.clear();
        m.members[0].kind = Kind::Truss;
        m.member_loads.push(SpaceMemberLoad {
            member: 0,
            kind: SpaceLoadKind::Point {
                p: [0.0, 1.0, 0.0],
                a: 1.0,
                global: false,
            },
        });
        assert!(solve_space(&m).is_err());
    }
}
