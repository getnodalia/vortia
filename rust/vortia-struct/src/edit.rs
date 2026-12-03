// SPDX-License-Identifier: GPL-3.0-or-later
//! Editing a plane model the way a person draws it: move a node, add or remove nodes and
//! members, change a support, put a load on.
//!
//! Every edit keeps the model consistent (indices stay valid, nothing dangles) so that the page
//! can write it back with [`crate::text::to_text`] and solve it again at once. Positions that
//! arrive from the pointer are untrusted like any other number: non-finite or absurd values are
//! refused.

use crate::model::{
    Kind, LoadKind, MAX_MEMBERS, MAX_NODES, Member, MemberLoad, Model, Node, NodeLoad, Support,
};
use crate::{Result, invalid};

/// How far from the origin a drawn node may be (m); the same limit [`Model::validate`] applies.
const LIMIT: f64 = 1e6;

/// What a click on a support does next: nothing, a pin, a roller, a fixed end, nothing again.
pub const SUPPORT_CYCLE: [[bool; 3]; 4] = [
    [false, false, false],
    [true, true, false],
    [false, true, false],
    [true, true, true],
];

/// The supports a person can draw in the plane, named by what they do to the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SupportKind {
    /// Both translations held, the rotation free: a fixed pin.
    #[default]
    Pin,
    /// Only the vertical translation held: a roller that rolls along x.
    RollerH,
    /// Only the horizontal translation held: a roller that rolls along y.
    RollerV,
    /// Everything held: a clamp.
    Fixed,
    /// The vertical translation and the rotation held: a clamp that slides along x.
    SlideH,
    /// The horizontal translation and the rotation held: a clamp that slides along y.
    SlideV,
    /// Nothing held, springs instead.
    Spring,
}

impl SupportKind {
    /// Every kind, in the order a palette shows them.
    pub const ALL: [SupportKind; 7] = [
        SupportKind::Pin,
        SupportKind::RollerH,
        SupportKind::RollerV,
        SupportKind::Fixed,
        SupportKind::SlideH,
        SupportKind::SlideV,
        SupportKind::Spring,
    ];

    /// The directions it holds: horizontal, vertical, rotation.
    pub fn held(self) -> [bool; 3] {
        match self {
            SupportKind::Pin => [true, true, false],
            SupportKind::RollerH => [false, true, false],
            SupportKind::RollerV => [true, false, false],
            SupportKind::Fixed => [true, true, true],
            SupportKind::SlideH => [false, true, true],
            SupportKind::SlideV => [true, false, true],
            SupportKind::Spring => [false; 3],
        }
    }

    /// The English name for a button (translated where it is drawn).
    pub fn title(self) -> &'static str {
        match self {
            SupportKind::Pin => "Pin",
            SupportKind::RollerH => "Roller H",
            SupportKind::RollerV => "Roller V",
            SupportKind::Fixed => "Fixed",
            SupportKind::SlideH => "Slider H",
            SupportKind::SlideV => "Slider V",
            SupportKind::Spring => "Spring",
        }
    }

    /// The kind that holds exactly these directions with these springs, if there is one.
    pub fn of(support: &Support) -> Option<SupportKind> {
        let spring = support.spring.iter().any(|k| *k > 0.0);
        SupportKind::ALL.into_iter().find(|k| {
            if *k == SupportKind::Spring {
                spring && support.fixed == [false; 3]
            } else {
                !spring && k.held() == support.fixed
            }
        })
    }
}

impl Model {
    /// The node nearest to a point, if one is within `reach` metres.
    pub fn nearest_node(&self, x: f64, y: f64, reach: f64) -> Option<usize> {
        let mut best: Option<(usize, f64)> = None;
        for (i, n) in self.nodes.iter().enumerate() {
            let d = (n.x - x).hypot(n.y - y);
            if d <= reach && best.is_none_or(|(_, b)| d < b) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i)
    }

    /// How far along a member (0 at its start, 1 at its end) the point nearest to `(x, y)` lies.
    pub fn along(&self, member: usize, x: f64, y: f64) -> Option<f64> {
        let m = self.members.get(member)?;
        let (a, b) = (self.nodes.get(m.start)?, self.nodes.get(m.end)?);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        if !(len2 > 0.0 && len2.is_finite()) {
            return None;
        }
        Some((((x - a.x) * dx + (y - a.y) * dy) / len2).clamp(0.0, 1.0))
    }

    /// The member nearest to a point, if one passes within `reach` metres of it.
    pub fn nearest_member(&self, x: f64, y: f64, reach: f64) -> Option<usize> {
        let mut best: Option<(usize, f64)> = None;
        for (i, m) in self.members.iter().enumerate() {
            let (Some(a), Some(b)) = (self.nodes.get(m.start), self.nodes.get(m.end)) else {
                continue;
            };
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((x - a.x) * dx + (y - a.y) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = (a.x + t * dx - x).hypot(a.y + t * dy - y);
            if d <= reach && best.is_none_or(|(_, b)| d < b) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i)
    }

    /// Moves a node. A load placed along a member keeps its place as a share of the member's
    /// length, so stretching a member never leaves a load beyond its end.
    pub fn move_node(&mut self, node: usize, x: f64, y: f64) -> Result<()> {
        check_position(x, y)?;
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        let touching: Vec<(usize, f64)> = (0..self.members.len())
            .filter(|&i| {
                self.members
                    .get(i)
                    .is_some_and(|m| m.start == node || m.end == node)
            })
            .filter_map(|i| self.member_length(i).map(|l| (i, l)))
            .collect();
        if let Some(n) = self.nodes.get_mut(node) {
            n.x = x;
            n.y = y;
        }
        for (i, old) in touching {
            let Some(new) = self.member_length(i) else {
                continue;
            };
            if !(old > 0.0 && new > 0.0) {
                continue;
            }
            let k = new / old;
            for l in self.member_loads.iter_mut().filter(|l| l.member == i) {
                match &mut l.kind {
                    LoadKind::Distributed { from, to, .. } => {
                        *from = (*from * k).min(new);
                        *to = (*to * k).min(new);
                    }
                    LoadKind::Point { a, .. }
                    | LoadKind::Moment { a, .. }
                    | LoadKind::AxialPoint { a, .. } => *a = (*a * k).min(new),
                    LoadKind::AxialUniform { .. } => {}
                }
            }
        }
        Ok(())
    }

    /// Adds a node and returns its index. Its name is the first free letter, then `N` and a number.
    pub fn add_node(&mut self, x: f64, y: f64) -> Result<usize> {
        check_position(x, y)?;
        if self.nodes.len() >= MAX_NODES {
            return invalid(format!("A model has at most {MAX_NODES} nodes"));
        }
        let name = self.free_node_name();
        self.nodes.push(Node { name, x, y });
        Ok(self.nodes.len() - 1)
    }

    fn free_node_name(&self) -> String {
        let taken = |s: &str| self.nodes.iter().any(|n| n.name == s);
        for c in 'A'..='Z' {
            let s = c.to_string();
            if !taken(&s) {
                return s;
            }
        }
        (1..)
            .map(|k| format!("N{k}"))
            .find(|s| !taken(s))
            .unwrap_or_default()
    }

    fn free_member_name(&self) -> String {
        (1..)
            .map(|k| format!("M{k}"))
            .find(|s| self.members.iter().all(|m| &m.name != s))
            .unwrap_or_default()
    }

    /// Adds a member between two nodes with the material and section of the last member (or the
    /// first ones), and returns its index.
    pub fn add_member(&mut self, start: usize, end: usize) -> Result<usize> {
        if start == end {
            return invalid("A member needs two different nodes");
        }
        if self.nodes.get(start).is_none() || self.nodes.get(end).is_none() {
            return invalid("A member joins two nodes that exist");
        }
        if self
            .members
            .iter()
            .any(|m| (m.start, m.end) == (start, end) || (m.start, m.end) == (end, start))
        {
            return invalid("Those two nodes are already joined by a member");
        }
        if self.members.len() >= MAX_MEMBERS {
            return invalid(format!("A model has at most {MAX_MEMBERS} members"));
        }
        let (material, section, kind) = match self.members.last() {
            Some(m) => (m.material, m.section, m.kind),
            None => (0, 0, Kind::Frame),
        };
        if self.materials.get(material).is_none() || self.sections.get(section).is_none() {
            return invalid("The model has no material and section to give the member");
        }
        let name = self.free_member_name();
        self.members.push(Member {
            name,
            start,
            end,
            material,
            section,
            kind,
            release_start: false,
            release_end: false,
        });
        Ok(self.members.len() - 1)
    }

    /// Removes a node with the members, supports, loads and masses that touch it.
    pub fn remove_node(&mut self, node: usize) -> Result<()> {
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        let doomed: Vec<usize> = self
            .members
            .iter()
            .enumerate()
            .filter(|(_, m)| m.start == node || m.end == node)
            .map(|(i, _)| i)
            .collect();
        for i in doomed.into_iter().rev() {
            self.remove_member(i)?;
        }
        self.nodes.remove(node);
        let shift = |i: usize| if i > node { i - 1 } else { i };
        for m in &mut self.members {
            m.start = shift(m.start);
            m.end = shift(m.end);
        }
        self.supports.retain(|s| s.node != node);
        self.node_loads.retain(|l| l.node != node);
        self.node_masses.retain(|l| l.node != node);
        for s in &mut self.supports {
            s.node = shift(s.node);
        }
        for l in &mut self.node_loads {
            l.node = shift(l.node);
        }
        for l in &mut self.node_masses {
            l.node = shift(l.node);
        }
        Ok(())
    }

    /// Removes a member with the loads on it.
    pub fn remove_member(&mut self, member: usize) -> Result<()> {
        if self.members.get(member).is_none() {
            return invalid(format!("There is no member {member}"));
        }
        self.members.remove(member);
        self.member_loads.retain(|l| l.member != member);
        for l in &mut self.member_loads {
            if l.member > member {
                l.member -= 1;
            }
        }
        Ok(())
    }

    /// Changes a node's support to the next in [`SUPPORT_CYCLE`] and returns the held directions
    /// it now has.
    pub fn cycle_support(&mut self, node: usize) -> Result<[bool; 3]> {
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        let current = self
            .supports
            .iter()
            .find(|s| s.node == node)
            .map_or([false; 3], |s| s.fixed);
        let at = SUPPORT_CYCLE.iter().position(|c| *c == current);
        // A support the cycle does not know (springs, a custom mix) starts it again.
        let next = SUPPORT_CYCLE
            .get(at.map_or(1, |i| (i + 1) % SUPPORT_CYCLE.len()))
            .copied()
            .unwrap_or([false; 3]);
        self.supports.retain(|s| s.node != node);
        if next != [false; 3] {
            self.supports.push(Support {
                node,
                fixed: next,
                spring: [0.0; 3],
                prescribed: [0.0; 3],
            });
        }
        Ok(next)
    }

    /// Adds a load to a node (N, N, N·m) and returns its index. A second load on the node adds
    /// to the first so that the model keeps one line per node.
    pub fn add_node_load(&mut self, node: usize, f: [f64; 3]) -> Result<usize> {
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        if f.iter().any(|v| !v.is_finite()) {
            return invalid("A load must be a finite number");
        }
        if let Some(i) = self.node_loads.iter().position(|l| l.node == node) {
            if let Some(l) = self.node_loads.get_mut(i) {
                for (a, b) in l.f.iter_mut().zip(f) {
                    *a += b;
                }
            }
            return Ok(i);
        }
        self.node_loads.push(NodeLoad { node, f });
        Ok(self.node_loads.len() - 1)
    }

    /// Adds a uniform load of `w` N/m (positive along local y) over a whole member.
    pub fn add_uniform_load(&mut self, member: usize, w: f64) -> Result<()> {
        let Some(length) = self.member_length(member) else {
            return invalid(format!("There is no member {member}"));
        };
        if !w.is_finite() {
            return invalid("A load must be a finite number");
        }
        self.member_loads.push(MemberLoad {
            member,
            kind: LoadKind::Distributed {
                w1: w,
                w2: w,
                from: 0.0,
                to: length,
            },
        });
        Ok(())
    }

    /// Gives a node a support of this kind and returns whether it has one now: the same kind
    /// again takes it away. `spring` (N/m, N/m, N·m/rad) only matters for [`SupportKind::Spring`],
    /// which needs one of the three above zero. A settlement already set stays where its
    /// direction is still held.
    pub fn set_support(
        &mut self,
        node: usize,
        kind: SupportKind,
        spring: [f64; 3],
    ) -> Result<bool> {
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        let spring = if kind == SupportKind::Spring {
            if spring.iter().any(|k| !(k.is_finite() && *k >= 0.0)) {
                return invalid("A spring stiffness must not be negative");
            }
            if spring.iter().all(|k| *k == 0.0) {
                return invalid("A spring needs a stiffness above zero");
            }
            spring
        } else {
            [0.0; 3]
        };
        let held = kind.held();
        let old = self.supports.iter().find(|s| s.node == node).cloned();
        self.supports.retain(|s| s.node != node);
        if old
            .as_ref()
            .is_some_and(|s| s.fixed == held && s.spring == spring)
        {
            return Ok(false);
        }
        let mut prescribed = old.map_or([0.0; 3], |s| s.prescribed);
        for (p, h) in prescribed.iter_mut().zip(held) {
            if !h {
                *p = 0.0;
            }
        }
        self.supports.push(Support {
            node,
            fixed: held,
            spring,
            prescribed,
        });
        Ok(true)
    }

    /// Takes a node's support away.
    pub fn clear_support(&mut self, node: usize) -> Result<()> {
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        self.supports.retain(|s| s.node != node);
        Ok(())
    }

    /// Sets how far a supported node settles (m, m, rad): only along directions the support holds.
    pub fn set_settlement(&mut self, node: usize, settlement: [f64; 3]) -> Result<()> {
        if settlement.iter().any(|v| !v.is_finite()) {
            return invalid("A settlement must be a finite number");
        }
        let Some(support) = self.supports.iter_mut().find(|s| s.node == node) else {
            return invalid("Only a supported node can settle");
        };
        if settlement
            .iter()
            .zip(support.fixed)
            .any(|(v, held)| *v != 0.0 && !held)
        {
            return invalid("A node can only settle along a direction its support holds");
        }
        support.prescribed = settlement;
        Ok(())
    }

    /// Flips the hinge at one end of a member and returns whether it is hinged now.
    pub fn toggle_hinge(&mut self, member: usize, at_start: bool) -> Result<bool> {
        let Some(m) = self.members.get_mut(member) else {
            return invalid(format!("There is no member {member}"));
        };
        if m.kind == Kind::Truss {
            return invalid("A truss bar is already hinged at both ends");
        }
        let flag = if at_start {
            &mut m.release_start
        } else {
            &mut m.release_end
        };
        *flag = !*flag;
        Ok(*flag)
    }

    /// Makes a member a beam (axial force, shear and bending) or a truss bar (axial force only).
    /// A truss bar cannot carry a load between its ends, so one with such a load is refused.
    pub fn set_member_kind(&mut self, member: usize, kind: Kind) -> Result<()> {
        if self.members.get(member).is_none() {
            return invalid(format!("There is no member {member}"));
        }
        if kind == Kind::Truss
            && self.member_loads.iter().any(|l| {
                l.member == member
                    && !matches!(
                        l.kind,
                        LoadKind::AxialUniform { .. } | LoadKind::AxialPoint { .. }
                    )
            })
        {
            return invalid(
                "Take the loads between the ends off the member before making it a truss bar",
            );
        }
        if let Some(m) = self.members.get_mut(member) {
            m.kind = kind;
            if kind == Kind::Truss {
                m.release_start = false;
                m.release_end = false;
            }
        }
        Ok(())
    }

    /// Gives a member another material or section from the lists the model has.
    pub fn set_member_properties(
        &mut self,
        member: usize,
        material: usize,
        section: usize,
    ) -> Result<()> {
        if self.materials.get(material).is_none() || self.sections.get(section).is_none() {
            return invalid("The model has no such material or section");
        }
        match self.members.get_mut(member) {
            Some(m) => {
                m.material = material;
                m.section = section;
                Ok(())
            }
            None => invalid(format!("There is no member {member}")),
        }
    }

    /// Puts a load of any kind on a member. Positions are kept inside it; a truss bar takes only
    /// axial ones.
    pub fn add_member_load(&mut self, member: usize, kind: LoadKind) -> Result<()> {
        let Some(length) = self.member_length(member) else {
            return invalid(format!("There is no member {member}"));
        };
        let at = |a: f64| a.clamp(0.0, length);
        let kind = match kind {
            LoadKind::Point { p, a } => LoadKind::Point { p, a: at(a) },
            LoadKind::Moment { m, a } => LoadKind::Moment { m, a: at(a) },
            LoadKind::AxialPoint { p, a } => LoadKind::AxialPoint { p, a: at(a) },
            other => other,
        };
        let finite = match kind {
            LoadKind::Distributed { w1, w2, .. } => w1.is_finite() && w2.is_finite(),
            LoadKind::Point { p, a } | LoadKind::AxialPoint { p, a } => {
                p.is_finite() && a.is_finite()
            }
            LoadKind::Moment { m, a } => m.is_finite() && a.is_finite(),
            LoadKind::AxialUniform { q } => q.is_finite(),
        };
        if !finite {
            return invalid("A load must be a finite number");
        }
        let transverse = !matches!(
            kind,
            LoadKind::AxialUniform { .. } | LoadKind::AxialPoint { .. }
        );
        if transverse
            && self
                .members
                .get(member)
                .is_some_and(|m| m.kind == Kind::Truss)
        {
            return invalid("A truss bar cannot take a load between its ends");
        }
        self.member_loads.push(MemberLoad { member, kind });
        Ok(())
    }

    /// Takes a load off a member by its place in the list.
    pub fn remove_member_load(&mut self, index: usize) -> Result<()> {
        if index >= self.member_loads.len() {
            return invalid(format!("There is no load {index}"));
        }
        self.member_loads.remove(index);
        Ok(())
    }

    /// Replaces the loads on a node with these (N, N, N·m); all zero takes them away.
    pub fn set_node_load(&mut self, node: usize, f: [f64; 3]) -> Result<()> {
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        if f.iter().any(|v| !v.is_finite()) {
            return invalid("A load must be a finite number");
        }
        self.node_loads.retain(|l| l.node != node);
        if f != [0.0; 3] {
            self.node_loads.push(NodeLoad { node, f });
        }
        Ok(())
    }
}

fn check_position(x: f64, y: f64) -> Result<()> {
    if x.is_finite() && y.is_finite() && x.abs() <= LIMIT && y.abs() <= LIMIT {
        Ok(())
    } else {
        invalid("A node must be a finite distance from the origin")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{examples, solve, text};

    fn model(id: &str) -> Model {
        let text = examples::find(id).map(|e| e.text).unwrap_or_default();
        text::parse(text).unwrap_or_default()
    }

    #[test]
    fn a_dragged_node_moves_and_hostile_positions_are_refused() {
        let mut m = model("portal");
        assert!(m.move_node(1, 2.5, 4.0).is_ok());
        assert_eq!((m.nodes[1].x, m.nodes[1].y), (2.5, 4.0));
        assert!(m.move_node(1, f64::NAN, 0.0).is_err());
        assert!(m.move_node(1, 0.0, 1e9).is_err());
        assert!(m.move_node(999, 0.0, 0.0).is_err());
        assert_eq!((m.nodes[1].x, m.nodes[1].y), (2.5, 4.0));
    }

    #[test]
    fn stretching_a_member_keeps_its_loads_inside_it() {
        let mut m = model("portal");
        let i = m
            .member_loads
            .iter()
            .find_map(|l| matches!(l.kind, LoadKind::Point { .. }).then_some(l.member))
            .unwrap_or(0);
        let end = m.members[i].end;
        let n = &m.nodes[end];
        let (x, y) = (n.x + 2.0, n.y);
        m.move_node(end, x, y).unwrap();
        m.validate().unwrap();
        let (x, y) = (x - 4.0, y + 1.0);
        m.move_node(end, x, y).unwrap();
        m.validate().unwrap();
    }

    #[test]
    fn nodes_and_members_are_found_near_a_point() {
        let m = model("portal");
        let n = &m.nodes[1];
        assert_eq!(m.nearest_node(n.x + 0.05, n.y - 0.05, 0.2), Some(1));
        assert_eq!(m.nearest_node(n.x + 5.0, n.y + 5.0, 0.2), None);
        let (a, b) = (&m.nodes[m.members[0].start], &m.nodes[m.members[0].end]);
        let mid = ((a.x + b.x) / 2.0 + 0.05, (a.y + b.y) / 2.0);
        assert_eq!(m.nearest_member(mid.0, mid.1, 0.2), Some(0));
        assert_eq!(m.nearest_member(1e3, 1e3, 0.2), None);
    }

    #[test]
    fn a_new_node_gets_a_free_name_and_a_member_needs_two_nodes() {
        let mut m = model("simple");
        let n = m.add_node(3.0, 2.0).unwrap();
        let name = m.nodes[n].name.clone();
        assert_eq!(m.nodes.iter().filter(|x| x.name == name).count(), 1);
        assert!(m.add_member(n, n).is_err());
        assert!(m.add_member(n, 99).is_err());
        let first = m.add_member(0, n).unwrap();
        assert_eq!(m.members[first].start, 0);
        // The same pair, in either order, is not added twice.
        assert!(m.add_member(0, n).is_err());
        assert!(m.add_member(n, 0).is_err());
    }

    #[test]
    fn removing_a_node_takes_what_touches_it_and_keeps_indices_valid() {
        for id in ["portal", "storeys", "simple"] {
            let mut m = model(id);
            let before = m.nodes.len();
            m.remove_node(0).unwrap();
            assert_eq!(m.nodes.len(), before - 1);
            assert!(
                m.members
                    .iter()
                    .all(|x| x.start < m.nodes.len() && x.end < m.nodes.len())
            );
            assert!(m.supports.iter().all(|s| s.node < m.nodes.len()));
            assert!(m.node_loads.iter().all(|s| s.node < m.nodes.len()));
            assert!(m.member_loads.iter().all(|l| l.member < m.members.len()));
            // The text of what is left still reads back.
            let back = text::parse(&text::to_text(&m));
            assert!(back.is_ok() || m.members.is_empty(), "{id}: {back:?}");
        }
        assert!(model("portal").remove_node(99).is_err());
    }

    #[test]
    fn removing_a_member_renumbers_the_loads_on_the_ones_after_it() {
        let mut m = model("portal");
        m.add_uniform_load(1, -5e3).unwrap();
        let loads = m.member_loads.len();
        m.remove_member(0).unwrap();
        assert!(m.member_loads.iter().all(|l| l.member < m.members.len()));
        assert_eq!(m.member_loads.len(), loads);
        assert!(m.remove_member(99).is_err());
    }

    #[test]
    fn clicking_a_support_goes_pin_roller_fixed_none_and_starts_again() {
        let mut m = model("simple");
        m.supports.clear();
        assert_eq!(m.cycle_support(0).unwrap(), [true, true, false]);
        assert_eq!(m.cycle_support(0).unwrap(), [false, true, false]);
        assert_eq!(m.cycle_support(0).unwrap(), [true, true, true]);
        assert_eq!(m.cycle_support(0).unwrap(), [false, false, false]);
        assert!(m.supports.is_empty());
        assert_eq!(m.cycle_support(0).unwrap(), [true, true, false]);
        assert_eq!(m.supports.len(), 1);
        assert!(m.cycle_support(99).is_err());
    }

    #[test]
    fn loads_add_up_on_a_node_and_refuse_junk() {
        let mut m = model("simple");
        m.node_loads.clear();
        m.add_node_load(1, [0.0, -1e3, 0.0]).unwrap();
        m.add_node_load(1, [0.0, -2e3, 0.0]).unwrap();
        assert_eq!(m.node_loads.len(), 1);
        assert_eq!(m.node_loads[0].f[1], -3e3);
        assert!(m.add_node_load(1, [f64::INFINITY, 0.0, 0.0]).is_err());
        assert!(m.add_node_load(99, [0.0; 3]).is_err());
        assert!(m.add_uniform_load(99, 1.0).is_err());
        assert!(m.add_uniform_load(0, f64::NAN).is_err());
    }

    #[test]
    fn a_structure_drawn_by_hand_solves() {
        // Two supports, a node between them, two members, a load: what a person draws.
        let mut m = model("simple");
        m.nodes.clear();
        m.members.clear();
        m.supports.clear();
        m.node_loads.clear();
        m.member_loads.clear();
        m.node_masses.clear();
        let a = m.add_node(0.0, 0.0).unwrap();
        let b = m.add_node(3.0, 0.0).unwrap();
        let c = m.add_node(6.0, 0.0).unwrap();
        m.add_member(a, b).unwrap();
        m.add_member(b, c).unwrap();
        m.cycle_support(a).unwrap();
        m.cycle_support(c).unwrap();
        m.cycle_support(c).unwrap();
        m.add_node_load(b, [0.0, -1e4, 0.0]).unwrap();
        let s = solve(&m).unwrap();
        // The reactions carry the load between them.
        let up: f64 = s.reactions.iter().map(|r| r.f[1]).sum();
        assert!((up - 1e4).abs() < 1e-6, "{up}");
    }

    /// A straight beam of `n` equal members, `length` metres long, with nothing on it.
    fn beam(n: usize, length: f64) -> Model {
        let mut m = model("simple");
        m.nodes.clear();
        m.members.clear();
        m.supports.clear();
        m.node_loads.clear();
        m.member_loads.clear();
        m.node_masses.clear();
        let mut last = m.add_node(0.0, 0.0).unwrap();
        for i in 1..=n {
            let next = m.add_node(length * i as f64 / n as f64, 0.0).unwrap();
            m.add_member(last, next).unwrap();
            last = next;
        }
        m
    }

    #[test]
    fn every_support_kind_holds_what_it_says_and_the_same_one_again_takes_it_off() {
        let mut m = beam(1, 4.0);
        for kind in SupportKind::ALL {
            let spring = [1e6; 3];
            assert!(m.set_support(0, kind, spring).unwrap(), "{kind:?}");
            let s = m.supports.iter().find(|s| s.node == 0).unwrap();
            assert_eq!(s.fixed, kind.held());
            assert_eq!(SupportKind::of(s), Some(kind));
            assert_eq!(m.supports.len(), 1, "one support per node");
            // Pressing the same kind again leaves the node free.
            assert!(!m.set_support(0, kind, spring).unwrap(), "{kind:?}");
            assert!(m.supports.is_empty());
        }
        assert!(m.set_support(0, SupportKind::Spring, [0.0; 3]).is_err());
        assert!(
            m.set_support(0, SupportKind::Spring, [-1.0, 0.0, 0.0])
                .is_err()
        );
        assert!(
            m.set_support(0, SupportKind::Spring, [f64::NAN, 0.0, 0.0])
                .is_err()
        );
        assert!(m.set_support(99, SupportKind::Pin, [0.0; 3]).is_err());
        assert!(m.clear_support(99).is_err());
    }

    #[test]
    fn a_pin_and_a_roller_share_a_midspan_load_and_the_roller_holds_nothing_sideways() {
        let mut m = beam(2, 6.0);
        m.set_support(0, SupportKind::Pin, [0.0; 3]).unwrap();
        m.set_support(2, SupportKind::RollerH, [0.0; 3]).unwrap();
        m.add_node_load(1, [0.0, -10e3, 0.0]).unwrap();
        let s = solve(&m).unwrap();
        for r in &s.reactions {
            assert!((r.f[1] - 5e3).abs() < 1e-3, "{r:?}");
        }
        let roller = s.reactions.iter().find(|r| r.node == 2).unwrap();
        assert_eq!(roller.held, [false, true, false]);
        assert!(roller.f[0].abs() < 1e-6);
    }

    #[test]
    fn a_clamp_takes_the_moment_of_a_tip_load_and_a_slider_still_balances() {
        let mut m = beam(1, 4.0);
        m.set_support(0, SupportKind::Fixed, [0.0; 3]).unwrap();
        m.add_node_load(1, [0.0, -10e3, 0.0]).unwrap();
        let s = solve(&m).unwrap();
        let r = &s.reactions[0];
        assert!((r.f[1] - 10e3).abs() < 1e-3);
        // P L = 10 kN × 4 m, counter-clockwise on the support.
        assert!((r.f[2] - 40e3).abs() < 1e-3, "{r:?}");

        // A clamp that slides along x with a pin at the other end: the vertical load still
        // goes into the two of them.
        let mut m = beam(2, 6.0);
        m.set_support(0, SupportKind::SlideH, [0.0; 3]).unwrap();
        m.set_support(2, SupportKind::Pin, [0.0; 3]).unwrap();
        m.add_node_load(1, [0.0, -10e3, 0.0]).unwrap();
        let s = solve(&m).unwrap();
        let up: f64 = s.reactions.iter().map(|r| r.f[1]).sum();
        assert!((up - 10e3).abs() < 1e-3, "{up}");
        assert!(
            s.reactions
                .iter()
                .all(|r| r.node != 0 || r.f[0].abs() < 1e-6)
        );
    }

    #[test]
    fn a_hinge_lets_go_of_the_moment_and_toggles_back() {
        let mut m = beam(2, 8.0);
        m.set_support(0, SupportKind::Fixed, [0.0; 3]).unwrap();
        m.set_support(2, SupportKind::RollerH, [0.0; 3]).unwrap();
        m.add_uniform_load(0, -5e3).unwrap();
        m.add_uniform_load(1, -5e3).unwrap();
        let before = solve(&m).unwrap();
        assert!(
            before.members[0].end_forces[5].abs() > 1.0,
            "a moment at the joint"
        );
        assert!(m.toggle_hinge(0, false).unwrap());
        let after = solve(&m).unwrap();
        let scale = after.scale.max(1.0);
        assert!(
            after.members[0].end_forces[5].abs() < 1e-9 * scale,
            "{:?}",
            after.members[0]
        );
        assert!(!m.toggle_hinge(0, false).unwrap());
        assert!(!m.members[0].release_end);
        assert!(m.toggle_hinge(99, true).is_err());
    }

    #[test]
    fn a_spring_carries_its_share_and_gives_by_force_over_stiffness() {
        // A beam pinned at one end and sprung at the other: the spring balances the moment about
        // the pin whatever its stiffness, and how far it gives is that force over the stiffness.
        let at_spring = |k: f64| {
            let mut m = beam(2, 6.0);
            m.set_support(0, SupportKind::Pin, [0.0; 3]).unwrap();
            m.set_support(2, SupportKind::Spring, [0.0, k, 0.0])
                .unwrap();
            m.add_node_load(1, [0.0, -10e3, 0.0]).unwrap();
            let s = solve(&m).unwrap();
            let r = s.reactions.iter().find(|r| r.node == 2).unwrap().f[1];
            (r, s.displacements[2][1])
        };
        let (stiff_r, stiff_u) = at_spring(1e13);
        let (soft_r, soft_u) = at_spring(1e4);
        for (r, u, k) in [(stiff_r, stiff_u, 1e13), (soft_r, soft_u, 1e4)] {
            assert!((r - 5e3).abs() < 1.0, "{r}");
            assert!((u + r / k).abs() < 1e-6 * (r / k).abs().max(1e-12), "{u}");
        }
        assert!(stiff_u.abs() < 1e-6 && soft_u.abs() > 0.1);
    }

    #[test]
    fn a_settlement_moves_the_node_only_where_it_is_held() {
        let mut m = beam(2, 6.0);
        m.set_support(0, SupportKind::Pin, [0.0; 3]).unwrap();
        m.set_support(2, SupportKind::RollerH, [0.0; 3]).unwrap();
        m.add_node_load(1, [0.0, -10e3, 0.0]).unwrap();
        m.set_settlement(2, [0.0, -0.01, 0.0]).unwrap();
        let s = solve(&m).unwrap();
        assert!((s.displacements[2][1] + 0.01).abs() < 1e-9);
        // The rotation of a roller is free; nor can an unsupported node settle.
        assert!(m.set_settlement(2, [0.0, 0.0, 0.01]).is_err());
        assert!(m.set_settlement(1, [0.0, -0.01, 0.0]).is_err());
        assert!(m.set_settlement(2, [f64::NAN, 0.0, 0.0]).is_err());
        // Changing the support keeps the settlement only where it is still held.
        m.set_support(2, SupportKind::RollerV, [0.0; 3]).unwrap();
        assert_eq!(
            m.supports.iter().find(|s| s.node == 2).unwrap().prescribed,
            [0.0; 3]
        );
    }

    #[test]
    fn a_truss_bar_takes_no_hinges_and_no_load_between_its_ends() {
        let mut m = beam(2, 6.0);
        m.add_uniform_load(0, -1e3).unwrap();
        assert!(m.set_member_kind(0, Kind::Truss).is_err());
        assert_eq!(m.members[0].kind, Kind::Frame);
        assert!(m.set_member_kind(1, Kind::Truss).is_ok());
        assert!(m.toggle_hinge(1, true).is_err());
        assert!(
            m.add_member_load(1, LoadKind::Point { p: 1.0, a: 1.0 })
                .is_err()
        );
        assert!(
            m.add_member_load(1, LoadKind::AxialUniform { q: 1.0 })
                .is_ok()
        );
        assert!(m.set_member_kind(99, Kind::Truss).is_err());
        // Back to a beam, and it takes hinges again.
        m.set_member_kind(1, Kind::Frame).unwrap();
        assert!(m.toggle_hinge(1, true).unwrap());
    }

    #[test]
    fn member_loads_stay_inside_the_member_and_come_off_by_index() {
        let mut m = beam(1, 4.0);
        m.add_member_load(0, LoadKind::Point { p: -1e3, a: 99.0 })
            .unwrap();
        m.add_member_load(0, LoadKind::Moment { m: 2e3, a: -5.0 })
            .unwrap();
        m.validate().unwrap();
        assert!(matches!(m.member_loads[0].kind, LoadKind::Point { a, .. } if a == 4.0));
        assert!(matches!(m.member_loads[1].kind, LoadKind::Moment { a, .. } if a == 0.0));
        assert!(
            m.add_member_load(
                0,
                LoadKind::Point {
                    p: f64::NAN,
                    a: 1.0
                }
            )
            .is_err()
        );
        assert!(
            m.add_member_load(9, LoadKind::AxialUniform { q: 1.0 })
                .is_err()
        );
        m.remove_member_load(0).unwrap();
        assert_eq!(m.member_loads.len(), 1);
        assert!(m.remove_member_load(5).is_err());
    }

    #[test]
    fn a_node_load_is_replaced_and_zero_takes_it_off() {
        let mut m = beam(1, 4.0);
        m.set_node_load(1, [1e3, -2e3, 3e3]).unwrap();
        m.set_node_load(1, [0.0, -5e3, 0.0]).unwrap();
        assert_eq!(m.node_loads.len(), 1);
        assert_eq!(m.node_loads[0].f, [0.0, -5e3, 0.0]);
        m.set_node_load(1, [0.0; 3]).unwrap();
        assert!(m.node_loads.is_empty());
        assert!(m.set_node_load(1, [f64::INFINITY, 0.0, 0.0]).is_err());
        assert!(m.set_node_load(9, [0.0; 3]).is_err());
    }

    #[test]
    fn a_member_can_change_material_and_section_only_to_ones_that_exist() {
        let mut m = beam(1, 4.0);
        assert!(m.set_member_properties(0, 0, 0).is_ok());
        assert!(m.set_member_properties(0, 99, 0).is_err());
        assert!(m.set_member_properties(0, 0, 99).is_err());
        assert!(m.set_member_properties(9, 0, 0).is_err());
    }

    #[test]
    fn a_point_is_found_along_a_member_from_its_start() {
        let m = beam(1, 4.0);
        assert_eq!(m.along(0, 1.0, 3.0), Some(0.25));
        assert_eq!(m.along(0, -5.0, 0.0), Some(0.0));
        assert_eq!(m.along(0, 99.0, 0.0), Some(1.0));
        assert_eq!(m.along(9, 0.0, 0.0), None);
    }
}
