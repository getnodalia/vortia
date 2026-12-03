// SPDX-License-Identifier: GPL-3.0-or-later
//! Editing a space frame the way a person draws it in the 3D view: move a node, add or remove
//! nodes and members, change a support, put a load on.
//!
//! The twin of [`crate::edit`] for [`SpaceModel`]. Every edit keeps the model consistent
//! (indices stay valid, nothing dangles) so the page can write it back with
//! [`crate::space_to_text`] and solve it again at once. Positions that arrive from the pointer
//! are untrusted: non-finite or absurd values are refused.

use crate::model::Kind;
use crate::space::{
    MAX_SPACE_MEMBERS, MAX_SPACE_NODES, SpaceLoadKind, SpaceMember, SpaceNode, SpaceNodeLoad,
    SpaceSupport,
};
use crate::{Result, SpaceModel, invalid};

/// How far from the origin a drawn node may be (m).
const LIMIT: f64 = 1e6;

/// What a click on a support does next: nothing, a pin (the three translations), a fixed end
/// (all six), nothing again.
pub const SPACE_SUPPORT_CYCLE: [[bool; 6]; 3] = [
    [false; 6],
    [true, true, true, false, false, false],
    [true; 6],
];

impl SpaceModel {
    /// The length of a member, if it exists.
    pub fn member_length(&self, member: usize) -> Option<f64> {
        let m = self.members.get(member)?;
        let a = self.nodes.get(m.start)?.position();
        let b = self.nodes.get(m.end)?.position();
        Some(((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt())
    }

    /// Moves a node. A load placed along a member keeps its place as a share of the member's
    /// length, so stretching a member never leaves a load beyond its end.
    pub fn move_node(&mut self, node: usize, p: [f64; 3]) -> Result<()> {
        check_position(p)?;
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
            n.x = p[0];
            n.y = p[1];
            n.z = p[2];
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
                    SpaceLoadKind::Distributed { from, to, .. } => {
                        *from = (*from * k).min(new);
                        *to = (*to * k).min(new);
                    }
                    SpaceLoadKind::Point { a, .. } => *a = (*a * k).min(new),
                }
            }
        }
        Ok(())
    }

    /// Adds a node and returns its index. Its name is the first free letter, then `N` and a number.
    pub fn add_node(&mut self, p: [f64; 3]) -> Result<usize> {
        check_position(p)?;
        if self.nodes.len() >= MAX_SPACE_NODES {
            return invalid(format!("A space frame has at most {MAX_SPACE_NODES} nodes"));
        }
        let name = self.free_node_name();
        self.nodes.push(SpaceNode {
            name,
            x: p[0],
            y: p[1],
            z: p[2],
        });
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
        let (Some(a), Some(b)) = (self.nodes.get(start), self.nodes.get(end)) else {
            return invalid("A member joins two nodes that exist");
        };
        if a.position() == b.position() {
            return invalid("Those two nodes are at the same place");
        }
        if self
            .members
            .iter()
            .any(|m| (m.start, m.end) == (start, end) || (m.start, m.end) == (end, start))
        {
            return invalid("Those two nodes are already joined by a member");
        }
        if self.members.len() >= MAX_SPACE_MEMBERS {
            return invalid(format!(
                "A space frame has at most {MAX_SPACE_MEMBERS} members"
            ));
        }
        let (material, section, kind) = match self.members.last() {
            Some(m) => (m.material, m.section, m.kind),
            None => (0, 0, Kind::Frame),
        };
        if self.materials.get(material).is_none() || self.sections.get(section).is_none() {
            return invalid("The model has no material and section to give the member");
        }
        let name = self.free_member_name();
        self.members.push(SpaceMember {
            name,
            start,
            end,
            material,
            section,
            kind,
            release_start: false,
            release_end: false,
            roll: 0.0,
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

    /// Changes a node's support to the next in [`SPACE_SUPPORT_CYCLE`] and returns the held
    /// directions it now has.
    pub fn cycle_support(&mut self, node: usize) -> Result<[bool; 6]> {
        if self.nodes.get(node).is_none() {
            return invalid(format!("There is no node {node}"));
        }
        let current = self
            .supports
            .iter()
            .find(|s| s.node == node)
            .map_or([false; 6], |s| s.fixed);
        let at = SPACE_SUPPORT_CYCLE.iter().position(|c| *c == current);
        // A support the cycle does not know (springs, a custom mix) starts it again.
        let next = SPACE_SUPPORT_CYCLE
            .get(at.map_or(1, |i| (i + 1) % SPACE_SUPPORT_CYCLE.len()))
            .copied()
            .unwrap_or([false; 6]);
        self.supports.retain(|s| s.node != node);
        if next != [false; 6] {
            self.supports.push(SpaceSupport {
                node,
                fixed: next,
                spring: [0.0; 6],
                prescribed: [0.0; 6],
            });
        }
        Ok(next)
    }

    /// Adds a load to a node (N, N·m) and returns its index. A second load on the node adds to
    /// the first so that the model keeps one line per node.
    pub fn add_node_load(&mut self, node: usize, f: [f64; 6]) -> Result<usize> {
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
        self.node_loads.push(SpaceNodeLoad { node, f });
        Ok(self.node_loads.len() - 1)
    }

    /// Adds a uniform load of `w` N/m along the global Y axis (positive up) over a whole member.
    pub fn add_uniform_load(&mut self, member: usize, w: f64) -> Result<()> {
        let Some(length) = self.member_length(member) else {
            return invalid(format!("There is no member {member}"));
        };
        if !w.is_finite() {
            return invalid("A load must be a finite number");
        }
        self.member_loads.push(crate::space::SpaceMemberLoad {
            member,
            kind: SpaceLoadKind::Distributed {
                w1: [0.0, w, 0.0],
                w2: [0.0, w, 0.0],
                from: 0.0,
                to: length,
                global: true,
            },
        });
        Ok(())
    }
}

fn check_position(p: [f64; 3]) -> Result<()> {
    if p.iter().all(|v| v.is_finite() && v.abs() <= LIMIT) {
        Ok(())
    } else {
        invalid("A node must be a finite distance from the origin")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{examples, parse_space, solve_space, space_to_text};

    fn first_example() -> SpaceModel {
        let e = examples::SPACE.first().expect("an example");
        parse_space(e.text).expect("parses")
    }

    #[test]
    fn a_dragged_node_moves_and_hostile_positions_are_refused() {
        let mut m = first_example();
        m.move_node(0, [1.0, 2.0, 3.0]).expect("moves");
        assert_eq!(m.nodes[0].position(), [1.0, 2.0, 3.0]);
        assert!(m.move_node(0, [f64::NAN, 0.0, 0.0]).is_err());
        assert!(m.move_node(0, [0.0, 2e6, 0.0]).is_err());
        assert!(m.move_node(999, [0.0; 3]).is_err());
        assert_eq!(m.nodes[0].position(), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn stretching_a_member_keeps_its_loads_inside_it() {
        let mut m = first_example();
        m.add_uniform_load(0, -1000.0).expect("load");
        let (s, e) = (m.members[0].start, m.members[0].end);
        let far = m.nodes[s].position();
        m.move_node(e, [far[0] + 1.0, far[1], far[2] + 0.5])
            .expect("moves");
        let len = m.member_length(0).expect("length");
        for l in m.member_loads.iter().filter(|l| l.member == 0) {
            if let SpaceLoadKind::Distributed { to, .. } = l.kind {
                assert!(to <= len + 1e-9);
            }
        }
        assert!(m.validate().is_ok());
    }

    #[test]
    fn removing_a_node_takes_what_touches_it_and_keeps_indices_valid() {
        let mut m = first_example();
        let before = m.nodes.len();
        m.remove_node(0).expect("removes");
        assert_eq!(m.nodes.len(), before - 1);
        for mem in &m.members {
            assert!(mem.start < m.nodes.len() && mem.end < m.nodes.len());
        }
        for s in &m.supports {
            assert!(s.node < m.nodes.len());
        }
        for l in &m.node_loads {
            assert!(l.node < m.nodes.len());
        }
        assert!(m.remove_node(999).is_err());
    }

    #[test]
    fn removing_a_member_renumbers_the_loads_on_the_ones_after_it() {
        let mut m = first_example();
        assert!(m.members.len() >= 2);
        m.add_uniform_load(1, -500.0).expect("load");
        m.remove_member(0).expect("removes");
        assert!(m.member_loads.iter().all(|l| l.member < m.members.len()));
        assert!(m.member_loads.iter().any(|l| l.member == 0));
    }

    #[test]
    fn a_member_needs_two_distinct_nodes_at_distinct_places() {
        let mut m = first_example();
        let a = m.add_node([40.0, 0.0, 0.0]).expect("node");
        let b = m.add_node([40.0, 0.0, 0.0]).expect("node");
        assert!(m.add_member(a, a).is_err());
        assert!(m.add_member(a, b).is_err(), "same place");
        assert!(m.add_member(a, 999).is_err());
        m.move_node(b, [40.0, 3.0, 0.0]).expect("moves");
        let k = m.add_member(a, b).expect("member");
        assert!(m.add_member(b, a).is_err(), "twice");
        assert_eq!(m.members[k].start, a);
        let names: Vec<_> = m.nodes.iter().map(|n| &n.name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "names stay unique");
    }

    #[test]
    fn clicking_a_support_goes_pin_fixed_none_and_starts_again() {
        let mut m = first_example();
        let node = m.nodes.len() - 1;
        m.supports.retain(|s| s.node != node);
        let seen: Vec<_> = (0..4)
            .map(|_| m.cycle_support(node).expect("cycles"))
            .collect();
        assert_eq!(seen[0], SPACE_SUPPORT_CYCLE[1]);
        assert_eq!(seen[1], SPACE_SUPPORT_CYCLE[2]);
        assert_eq!(seen[2], [false; 6]);
        assert_eq!(seen[3], SPACE_SUPPORT_CYCLE[1]);
        assert_eq!(m.supports.iter().filter(|s| s.node == node).count(), 1);
    }

    #[test]
    fn loads_add_up_on_a_node_and_refuse_junk() {
        let mut m = first_example();
        m.node_loads.clear();
        m.add_node_load(1, [0.0, -10.0, 0.0, 0.0, 0.0, 0.0])
            .expect("load");
        m.add_node_load(1, [0.0, -5.0, 0.0, 0.0, 0.0, 0.0])
            .expect("load");
        assert_eq!(m.node_loads.len(), 1);
        assert_eq!(m.node_loads[0].f[1], -15.0);
        assert!(
            m.add_node_load(1, [f64::INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0])
                .is_err()
        );
        assert!(m.add_node_load(99, [0.0; 6]).is_err());
    }

    #[test]
    fn a_frame_drawn_by_hand_solves_and_reads_back() {
        let mut m = first_example();
        m.nodes.clear();
        m.members.clear();
        m.supports.clear();
        m.node_loads.clear();
        m.member_loads.clear();
        m.node_masses.clear();
        let a = m.add_node([0.0, 0.0, 0.0]).expect("a");
        let b = m.add_node([0.0, 4.0, 0.0]).expect("b");
        let c = m.add_node([5.0, 4.0, 2.0]).expect("c");
        m.add_member(a, b).expect("column");
        m.add_member(b, c).expect("beam");
        m.cycle_support(a).expect("pin");
        m.cycle_support(a).expect("fixed");
        m.add_node_load(c, [0.0, -10_000.0, 0.0, 0.0, 0.0, 0.0])
            .expect("load");
        assert!(solve_space(&m).is_ok());
        let back = parse_space(&space_to_text(&m)).expect("reads back");
        assert_eq!(back.nodes.len(), 3);
        assert!(solve_space(&back).is_ok());
    }
}
