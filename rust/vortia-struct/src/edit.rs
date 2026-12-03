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
}
