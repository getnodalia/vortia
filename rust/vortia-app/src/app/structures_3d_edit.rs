// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing a space frame with the pointer in the 3D view: what is under the pointer, where a new
//! node would land, the events the tools receive, and what the view shows while it edits. The
//! tools themselves are in `structures_edit`; this only turns pixels into the model's metres.

// Fixed-size vectors of three components indexed by 0..3: no input decides the index.
#![allow(clippy::indexing_slicing)]

use crate::i18n::tr;
use crate::space3d::{self, Projection, V3};
use crate::structures_edit::{Editor, SpaceEvent, Tool, snap};
use eframe::egui::{self, Color32, Pos2, Stroke, Vec2};
use nodalia_theme::{Palette, font_size, for_egui};
use vortia_struct::SpaceModel;

/// How near (pixels) the pointer must be to pick a node.
const NODE_REACH: f64 = 14.0;
/// How near (pixels) it must be to pick a member.
const MEMBER_REACH: f64 = 8.0;

fn pixel(pos: Pos2) -> [f64; 2] {
    [f64::from(pos.x), f64::from(pos.y)]
}

fn screen(q: [f64; 2]) -> Pos2 {
    Pos2::new(q[0] as f32, q[1] as f32)
}

/// What the pointer is over and where it lands.
struct Hit {
    node: Option<usize>,
    member: Option<usize>,
    /// Where a new node would go, snapped; none when the view cannot say.
    at: Option<V3>,
}

/// The lowest height of the structure: where nodes drawn in the air come down to.
fn floor(model: &SpaceModel) -> f64 {
    model
        .nodes
        .iter()
        .map(|n| n.y)
        .fold(f64::MAX, f64::min)
        .clamp(-1e12, 1e12)
}

/// The plane a point is placed on and the axes that stay as they were: the floor (or the level of
/// the node a member starts from) when the view looks down at it, otherwise the plane across the
/// line of sight through `through`.
fn plane(proj: &Projection, through: V3) -> (V3, V3, [bool; 3]) {
    if proj.sees_ground() {
        (through, [0.0, 1.0, 0.0], [false, true, false])
    } else {
        let eye = proj.line_of_sight();
        (through, eye, std::array::from_fn(|k| eye[k].abs() > 0.98))
    }
}

/// The point of `plane` under a pixel, snapped to the grid on the axes it is free on.
fn spot(proj: &Projection, at: [f64; 2], through: V3, step: f64) -> Option<V3> {
    let (origin, normal, keep) = plane(proj, through);
    let p = proj.on_plane(at, origin, normal)?;
    Some(std::array::from_fn(|k| {
        if keep[k] { origin[k] } else { snap(p[k], step) }
    }))
}

/// The point new nodes are placed through: the node a member is being drawn from, or the floor
/// under the middle of the structure.
fn anchor(model: &SpaceModel, editor: &Editor) -> V3 {
    match editor.from.and_then(|i| model.nodes.get(i)) {
        Some(n) if editor.tool == Tool::Member => n.position(),
        _ => {
            let (middle, _) = space3d::bounds(model.nodes.iter().map(|n| n.position()));
            [middle[0], floor(model), middle[2]]
        }
    }
}

fn hit(model: &SpaceModel, proj: &Projection, editor: &Editor, at: [f64; 2], step: f64) -> Hit {
    let node = space3d::pick_node(model, proj, at, NODE_REACH);
    let member = if node.is_none() {
        space3d::pick_member(model, proj, at, MEMBER_REACH)
    } else {
        None
    };
    let spot = match editor.tool {
        Tool::Node | Tool::Member => spot(proj, at, anchor(model, editor), step),
        _ => None,
    };
    Hit {
        node,
        member,
        at: spot,
    }
}

/// The grid to snap to (m), or none while Shift is held.
fn grid(ui: &egui::Ui, model: &SpaceModel) -> f64 {
    if ui.input(|i| i.modifiers.shift) {
        0.0
    } else {
        space3d::floor_step(space3d::extent(model))
    }
}

/// The events the tools get from this frame's pointer, and whether a node was just grabbed (the
/// drag is the node's, not the camera's).
pub(super) fn pointer(
    ui: &egui::Ui,
    response: &egui::Response,
    model: &SpaceModel,
    proj: &Projection,
    editor: &Editor,
) -> (Vec<SpaceEvent>, bool) {
    let mut events = Vec::new();
    let mut grabbed = false;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        events.push(SpaceEvent::Cancel);
    }
    let step = grid(ui, model);
    let primary = egui::PointerButton::Primary;
    if editor.tool == Tool::Move {
        if response.drag_started_by(primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            let node = space3d::pick_node(model, proj, pixel(origin), NODE_REACH);
            if node.is_some() {
                events.push(SpaceEvent::Press {
                    at: None,
                    node,
                    member: None,
                });
                grabbed = true;
            }
        } else if let (true, Some(node), Some(pos)) = (
            response.dragged_by(primary),
            editor.dragging.and_then(|i| model.nodes.get(i)),
            response.interact_pointer_pos(),
        ) {
            let lift = ui.input(|i| i.modifiers.ctrl);
            if let Some(at) = dragged_to(proj, node.position(), pixel(pos), lift, step) {
                events.push(SpaceEvent::Drag { at });
            }
        }
        if response.drag_stopped_by(primary) && editor.dragging.is_some() {
            events.push(SpaceEvent::Release);
        }
    } else if response.clicked_by(primary)
        && let Some(pos) = response.interact_pointer_pos()
    {
        let h = hit(model, proj, editor, pixel(pos), step);
        events.push(SpaceEvent::Press {
            at: h.at,
            node: h.node,
            member: h.member,
        });
    }
    (events, grabbed)
}

/// Where a grabbed node goes when the pointer is at `at`: along the plane it is in, or straight
/// up and down while lifting.
fn dragged_to(proj: &Projection, from: V3, at: [f64; 2], lift: bool, step: f64) -> Option<V3> {
    if lift {
        let (q, _) = proj.point(from);
        let rise = proj.rise(q[1] - at[1])?;
        return Some([from[0], snap(from[1] + rise, step), from[2]]);
    }
    spot(proj, at, from, step)
}

/// The hint, the hovered node or member, where a new node would land, and the member being
/// drawn.
pub(super) fn overlay(
    ui: &egui::Ui,
    response: &egui::Response,
    painter: &egui::Painter,
    p: &Palette,
    model: &SpaceModel,
    proj: &Projection,
    editor: &Editor,
) {
    let accent = for_egui::color(p.accent_default);
    painter.text(
        // Right of the axes gizmo in the corner.
        response.rect.left_bottom() + Vec2::new(84.0, -12.0),
        egui::Align2::LEFT_BOTTOM,
        tr(editor.tool.space_hint()),
        egui::FontId::proportional(font_size::SMALL),
        for_egui::color(p.text_secondary),
    );
    let ring = |n: usize, colour: Color32| {
        if let Some(node) = model.nodes.get(n) {
            let (q, _) = proj.point(node.position());
            painter.circle_stroke(screen(q), 9.0, Stroke::new(2.0, colour));
        }
    };
    if let Some(from) = editor.from {
        ring(from, accent);
    }
    let Some(pointer) = response.hover_pos().or(response.interact_pointer_pos()) else {
        return;
    };
    let h = hit(model, proj, editor, pixel(pointer), grid(ui, model));
    let wants_member = matches!(editor.tool, Tool::Load | Tool::Erase);
    let grabs_node = !matches!(editor.tool, Tool::Node);
    match (h.node, h.member) {
        (Some(n), _) if grabs_node => ring(n, accent),
        (None, Some(i)) if wants_member => {
            if let Some((a, b)) = model.members.get(i).and_then(|m| {
                Some((
                    model.nodes.get(m.start)?.position(),
                    model.nodes.get(m.end)?.position(),
                ))
            }) {
                painter.line_segment(
                    [screen(proj.point(a).0), screen(proj.point(b).0)],
                    Stroke::new(5.0, accent.gamma_multiply(0.45)),
                );
            }
        }
        (None, _) => {
            if let Some(at) = h.at {
                let (q, _) = proj.point(at);
                painter.circle_stroke(screen(q), 5.0, Stroke::new(1.5, accent.gamma_multiply(0.8)));
            }
        }
        _ => {}
    }
    if let (Tool::Member, Some(from)) = (
        editor.tool,
        editor
            .from
            .and_then(|i| model.nodes.get(i))
            .map(|n| n.position()),
    ) {
        let to = h
            .node
            .and_then(|n| model.nodes.get(n))
            .map(|n| n.position())
            .or(h.at);
        if let Some(to) = to {
            painter.line_segment(
                [screen(proj.point(from).0), screen(proj.point(to).0)],
                Stroke::new(2.0, accent.gamma_multiply(0.7)),
            );
        }
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(match editor.tool {
            Tool::Move if editor.dragging.is_some() => egui::CursorIcon::Grabbing,
            Tool::Move if h.node.is_some() => egui::CursorIcon::Grab,
            Tool::Move => egui::CursorIcon::Default,
            Tool::Erase => egui::CursorIcon::NotAllowed,
            _ => egui::CursorIcon::Crosshair,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space3d::Camera;
    use vortia_struct::{examples, parse_space};

    fn frame() -> (SpaceModel, Projection, Projection) {
        let e = examples::SPACE.first().expect("an example");
        let model = parse_space(e.text).expect("parses");
        let (target, radius) = space3d::bounds(model.nodes.iter().map(|n| n.position()));
        let iso = Camera::iso().projection(target, radius, [400.0, 300.0], 500.0);
        let front = Camera::front().projection(target, radius, [400.0, 300.0], 500.0);
        (model, iso, front)
    }

    #[test]
    fn a_node_dragged_from_above_stays_at_its_height_and_snaps_across_the_floor() {
        let (model, iso, _) = frame();
        let from = model.nodes[1].position();
        let (q, _) = iso.point(from);
        let step = 0.5;
        let to = dragged_to(&iso, from, [q[0] + 40.0, q[1] + 10.0], false, step).expect("lands");
        assert!((to[1] - from[1]).abs() < 1e-9, "height kept: {to:?}");
        for k in [0, 2] {
            assert!(
                (to[k] / step - (to[k] / step).round()).abs() < 1e-9,
                "{to:?}"
            );
        }
        assert!(to != from);
    }

    #[test]
    fn lifting_moves_a_node_straight_up_and_down() {
        let (model, iso, _) = frame();
        let from = model.nodes[1].position();
        let (q, _) = iso.point(from);
        let to = dragged_to(&iso, from, [q[0] + 99.0, q[1] - 60.0], true, 0.0).expect("lifts");
        assert_eq!((to[0], to[2]), (from[0], from[2]));
        assert!(to[1] > from[1], "the pointer went up the screen");
    }

    #[test]
    fn seen_from_the_front_a_drag_moves_in_the_drawing_plane() {
        let (model, _, front) = frame();
        let from = model.nodes[1].position();
        let (q, _) = front.point(from);
        let to = dragged_to(&front, from, [q[0] + 30.0, q[1] - 30.0], false, 0.0).expect("lands");
        assert!((to[2] - from[2]).abs() < 1e-9, "depth kept: {to:?}");
        assert!(to[0] > from[0] && to[1] > from[1]);
    }

    #[test]
    fn nothing_lands_when_the_plane_is_seen_edge_on() {
        let (_, _, front) = frame();
        // From the front the floor is a line: a node cannot be placed on it by a pixel.
        assert!(
            front
                .on_plane([0.0, 0.0], [0.0; 3], [0.0, 1.0, 0.0])
                .is_none()
        );
    }
}
