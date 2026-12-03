// SPDX-License-Identifier: GPL-3.0-or-later
//! The structural model: what the engineer draws, in SI units.

use crate::{Result, invalid};

/// The largest number of nodes a model may have.
pub const MAX_NODES: usize = 400;
/// The largest number of members a model may have.
pub const MAX_MEMBERS: usize = 1000;

/// A material: Young's modulus and an optional yield strength to check stresses against.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    /// Its name.
    pub name: String,
    /// Young's modulus (Pa).
    pub e: f64,
    /// Yield strength (Pa); `0` when unknown.
    pub fy: f64,
    /// Mass density (kg/m³); `0` when unknown, which is a model without mass for dynamics.
    pub density: f64,
    /// Poisson's ratio, for the shear modulus of space frames.
    pub nu: f64,
}

/// A cross section: area, second moment of area about the bending axis and the depth.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// Its name.
    pub name: String,
    /// Area (m²).
    pub a: f64,
    /// Second moment of area (m⁴).
    pub i: f64,
    /// Depth (m): the extreme fibres are `depth / 2` from the centroid.
    pub depth: f64,
    /// Area that carries shear (m²), for the average shear stress.
    pub shear_area: f64,
    /// Second moment of area about the other bending axis (m⁴), for space frames; `0` when
    /// unknown.
    pub iy: f64,
    /// Torsion constant (m⁴), for space frames; `0` when unknown.
    pub j: f64,
    /// Width (m): the extreme fibres across the web are `width / 2` from the centroid; `0` when
    /// unknown.
    pub width: f64,
}

/// A node, with a name for messages and its position (m).
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Its name.
    pub name: String,
    /// Horizontal position (m).
    pub x: f64,
    /// Vertical position (m).
    pub y: f64,
}

/// What a member carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Axial force, shear and bending.
    Frame,
    /// Axial force only (pinned at both ends, no loads between them).
    Truss,
}

/// A member between two nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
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
    /// Moment released (a hinge) at the start.
    pub release_start: bool,
    /// Moment released (a hinge) at the end.
    pub release_end: bool,
}

/// A support: which displacements of a node are held, springs and settlements.
#[derive(Debug, Clone, PartialEq)]
pub struct Support {
    /// Index of the node.
    pub node: usize,
    /// Held displacements: horizontal, vertical, rotation.
    pub fixed: [bool; 3],
    /// Spring stiffness for the three displacements (N/m, N/m, N·m/rad); `0` for none.
    pub spring: [f64; 3],
    /// Prescribed displacement of a held direction (m, m, rad), for settlements.
    pub prescribed: [f64; 3],
}

/// A load on a node: forces (N) along the global axes and a moment (N·m, counter-clockwise).
#[derive(Debug, Clone, PartialEq)]
pub struct NodeLoad {
    /// Index of the node.
    pub node: usize,
    /// Fx, Fy, Mz.
    pub f: [f64; 3],
}

/// A lumped mass on a node (a floor slab, a machine) that only dynamic analyses use.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeMass {
    /// Index of the node.
    pub node: usize,
    /// The mass (kg), which moves in both translations.
    pub mass: f64,
}

/// A load on a member, in its local axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LoadKind {
    /// A transverse load per metre (N/m, positive along local y) that varies linearly from `w1`
    /// at `from` to `w2` at `to` (positions from the start, m).
    Distributed {
        /// Intensity at `from`.
        w1: f64,
        /// Intensity at `to`.
        w2: f64,
        /// Where it begins.
        from: f64,
        /// Where it ends.
        to: f64,
    },
    /// A transverse point force (N, along local y) at `a` from the start.
    Point {
        /// The force.
        p: f64,
        /// Its position.
        a: f64,
    },
    /// A point moment (N·m, counter-clockwise) at `a` from the start.
    Moment {
        /// The moment.
        m: f64,
        /// Its position.
        a: f64,
    },
    /// An axial load per metre (N/m, along local x) over the whole member.
    AxialUniform {
        /// The intensity.
        q: f64,
    },
    /// An axial point force (N, along local x) at `a` from the start.
    AxialPoint {
        /// The force.
        p: f64,
        /// Its position.
        a: f64,
    },
}

/// A load on a member.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemberLoad {
    /// Index of the member.
    pub member: usize,
    /// What the load is.
    pub kind: LoadKind,
}

/// A structure: everything the solver needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    /// A title for reports.
    pub title: String,
    /// The materials.
    pub materials: Vec<Material>,
    /// The sections.
    pub sections: Vec<Section>,
    /// The nodes.
    pub nodes: Vec<Node>,
    /// The members.
    pub members: Vec<Member>,
    /// The supports.
    pub supports: Vec<Support>,
    /// The loads on nodes.
    pub node_loads: Vec<NodeLoad>,
    /// The loads on members.
    pub member_loads: Vec<MemberLoad>,
    /// The lumped masses on nodes.
    pub node_masses: Vec<NodeMass>,
}

fn pos(what: &str, v: f64) -> Result<()> {
    if v.is_finite() && v > 0.0 {
        Ok(())
    } else {
        invalid(format!("{what} must be a positive number, got {v}"))
    }
}

fn fin(what: &str, v: f64) -> Result<()> {
    if v.is_finite() {
        Ok(())
    } else {
        invalid(format!("{what} must be a finite number, got {v}"))
    }
}

impl Model {
    /// The length of a member, if it exists.
    pub fn member_length(&self, index: usize) -> Option<f64> {
        let m = self.members.get(index)?;
        let a = self.nodes.get(m.start)?;
        let b = self.nodes.get(m.end)?;
        Some((b.x - a.x).hypot(b.y - a.y))
    }

    /// Checks everything the solver relies on, so that it can index without surprises.
    pub fn validate(&self) -> Result<()> {
        if self.nodes.is_empty() {
            return invalid("The model has no nodes");
        }
        if self.members.is_empty() {
            return invalid("The model has no members");
        }
        if self.nodes.len() > MAX_NODES || self.members.len() > MAX_MEMBERS {
            return invalid(format!(
                "The model is too large (at most {MAX_NODES} nodes and {MAX_MEMBERS} members)"
            ));
        }
        for n in &self.nodes {
            fin(&format!("The x of node {}", n.name), n.x)?;
            fin(&format!("The y of node {}", n.name), n.y)?;
            if n.x.abs() > 1e6 || n.y.abs() > 1e6 {
                return invalid(format!(
                    "Node {} is more than 1000 km from the origin",
                    n.name
                ));
            }
        }
        for m in &self.materials {
            pos(&format!("E of material {}", m.name), m.e)?;
            if !(m.density.is_finite() && (0.0..=1e5).contains(&m.density)) {
                return invalid(format!(
                    "The density of {} must be between 0 and 100000 kg/m³",
                    m.name
                ));
            }
            if !(m.fy.is_finite() && m.fy >= 0.0) {
                return invalid(format!(
                    "The yield strength of {} must not be negative",
                    m.name
                ));
            }
        }
        for s in &self.sections {
            pos(&format!("The area of section {}", s.name), s.a)?;
            pos(&format!("The second moment of section {}", s.name), s.i)?;
            pos(&format!("The depth of section {}", s.name), s.depth)?;
            pos(
                &format!("The shear area of section {}", s.name),
                s.shear_area,
            )?;
        }
        for (k, m) in self.members.iter().enumerate() {
            if self.nodes.get(m.start).is_none() || self.nodes.get(m.end).is_none() {
                return invalid(format!(
                    "Member {} refers to a node that does not exist",
                    m.name
                ));
            }
            if m.start == m.end {
                return invalid(format!(
                    "Member {} starts and ends at the same node",
                    m.name
                ));
            }
            if self.materials.get(m.material).is_none() {
                return invalid(format!("Member {} has no material", m.name));
            }
            if self.sections.get(m.section).is_none() {
                return invalid(format!("Member {} has no section", m.name));
            }
            match self.member_length(k) {
                Some(l) if l > 1e-6 => {}
                _ => return invalid(format!("Member {} is shorter than a micrometre", m.name)),
            }
        }
        for s in &self.supports {
            if self.nodes.get(s.node).is_none() {
                return invalid("A support refers to a node that does not exist");
            }
            for d in 0..3 {
                let k = s.spring.get(d).copied().unwrap_or(0.0);
                let p = s.prescribed.get(d).copied().unwrap_or(0.0);
                if !(k.is_finite() && k >= 0.0) {
                    return invalid("A spring stiffness must not be negative");
                }
                fin("A prescribed displacement", p)?;
            }
        }
        for m in &self.node_masses {
            if self.nodes.get(m.node).is_none() {
                return invalid("A mass refers to a node that does not exist");
            }
            if !(m.mass.is_finite() && m.mass >= 0.0) {
                return invalid("A lumped mass must not be negative");
            }
        }
        for l in &self.node_loads {
            if self.nodes.get(l.node).is_none() {
                return invalid("A load refers to a node that does not exist");
            }
            for v in l.f {
                fin("A load", v)?;
            }
        }
        for l in &self.member_loads {
            let Some(len) = self.member_length(l.member) else {
                return invalid("A load refers to a member that does not exist");
            };
            let Some(member) = self.members.get(l.member) else {
                return invalid("A load refers to a member that does not exist");
            };
            let within = |what: &str, a: f64| -> Result<()> {
                // A micrometre of slack: a text writes positions to nine decimals, so a load at the very
                // end of a member can read back a hair beyond it.
                if a.is_finite() && (-1e-6..=len + 1e-6).contains(&a) {
                    Ok(())
                } else {
                    invalid(format!(
                        "{what} at {a} m is outside member {} (length {len} m)",
                        member.name
                    ))
                }
            };
            match l.kind {
                LoadKind::Distributed { w1, w2, from, to } => {
                    fin("A load", w1)?;
                    fin("A load", w2)?;
                    within("A load", from)?;
                    within("A load", to)?;
                    if to <= from {
                        return invalid(format!(
                            "A distributed load on member {} ends before it begins",
                            member.name
                        ));
                    }
                }
                LoadKind::Point { p, a } | LoadKind::AxialPoint { p, a } => {
                    fin("A load", p)?;
                    within("A point load", a)?;
                }
                LoadKind::Moment { m, a } => {
                    fin("A moment", m)?;
                    within("A point moment", a)?;
                }
                LoadKind::AxialUniform { q } => fin("A load", q)?,
            }
            let transverse = !matches!(
                l.kind,
                LoadKind::AxialUniform { .. } | LoadKind::AxialPoint { .. }
            );
            if member.kind == Kind::Truss && transverse {
                return invalid(format!(
                    "Member {} is a truss bar and cannot take a load between its ends; \
                     make it a frame member or put the load on a node",
                    member.name
                ));
            }
        }
        Ok(())
    }
}
