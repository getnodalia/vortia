// SPDX-License-Identifier: GPL-3.0-or-later
//! The space-frame half of the Structures page: an orbiting 3D view of the frame with its
//! supports, loads and diagrams, what the pointer reads on it, and the tables beneath. The
//! geometry (camera, diagram points, probe) is in `space3d`, where it is tested.

// Fixed-size vectors of three components indexed by 0..3: no input decides the index.
#![allow(clippy::indexing_slicing)]

use super::structures::{heading, number, short};
use super::structures_cad as cad;
use crate::i18n::{tr, trf};
use crate::space3d::{self, Camera, Projection, SpaceView, V3};
use crate::structures::{Outcome, Structures};
use crate::structures_edit::{Editor, SpaceEvent};
use eframe::egui::{self, Color32, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_struct::{SpaceLoadKind, SpaceModel, SpaceSolution};

/// How much of the view's short side the structure fills.
pub(super) const FILL: f64 = 0.86;

/// The tabs, the 3D view and its camera buttons.
pub(super) fn results(ui: &mut egui::Ui, look: &Look, state: &mut Structures, height: f32) {
    let p = &look.palette;
    let top = ui.cursor().top();
    ui.horizontal(|ui| {
        let items: Vec<(SpaceView, &str)> =
            SpaceView::ALL.iter().map(|&v| (v, tr(v.title()))).collect();
        super::module_bar::tabs(ui, look, &items, &mut state.space_view);
        if state.space_draft.is_some() {
            ui.separator();
            cad::edit_toggle(ui, state);
        }
    });
    let dynamic = matches!(state.space_view, SpaceView::Modes | SpaceView::Seismic);
    let editing = state.editor.on && state.space_draft.is_some() && !dynamic;
    if editing {
        if cad::has_options(state.editor.tool, true) {
            cad::options(ui, look, state, true);
        } else {
            // The strip keeps its height so the drawing does not jump between tools.
            ui.allocate_space(egui::vec2(0.0, cad::OPTIONS_HEIGHT));
        }
    }
    ui.add_space(space::SM);
    let rest = (height - (ui.cursor().top() - top)).max(300.0);
    let drawing = if editing { rest - 36.0 } else { rest };
    let view = state.space_view;
    match view {
        SpaceView::Modes => return super::structures_3d_dynamics::modes(ui, look, state, rest),
        SpaceView::Seismic => {
            return super::structures_3d_dynamics::quake_view(ui, look, state, rest);
        }
        _ => {}
    }
    let note = match (&state.outcome, &state.notice) {
        (_, Some(notice)) if state.editor.on => Some(crate::engine_es::message(notice)),
        (Outcome::Failed(why), _) if !why.is_empty() => Some(crate::engine_es::message(why)),
        _ => None,
    };
    let out = ui
        .horizontal_top(|ui| {
            if editing {
                cad::palette(ui, look, state, true, drawing);
            }
            let (model, solution) = match (&state.outcome, &state.space_draft) {
                (Outcome::Space(both), _) => (&both.0, Some(&both.1)),
                (_, Some(draft)) => (draft, None),
                _ => return None,
            };
            Some(canvas(
                ui,
                p,
                model,
                solution,
                view,
                &mut state.camera,
                drawing,
                &state.editor,
                note.filter(|_| solution.is_none() || state.editor.on),
            ))
        })
        .inner;
    let Some(out) = out else {
        let why = super::structures::nothing_to_draw(state);
        super::structures::placeholder(ui, p, why, rest);
        return;
    };
    if editing {
        cad::status(ui, look, state, true);
    }
    for event in out.events {
        state.space_edit_event(event);
        match event {
            // A grabbed node keeps the view's frame still until it is let go.
            SpaceEvent::Press { .. } if state.editor.dragging.is_some() => {
                state.editor.frame = Some(out.frame);
            }
            SpaceEvent::Release | SpaceEvent::Cancel => state.editor.frame = None,
            _ => {}
        }
    }
}

/// What the person did with the pointer over the view, as camera moves.
pub(super) fn steer(
    ui: &mut egui::Ui,
    response: &egui::Response,
    camera: &mut Camera,
    size: f64,
    owns_drag: bool,
) {
    let drag = if owns_drag {
        Vec2::ZERO
    } else {
        response.drag_delta()
    };
    let (dx, dy) = (f64::from(drag.x), f64::from(drag.y));
    let shift = ui.input(|i| i.modifiers.shift);
    if response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
        || (response.dragged_by(egui::PointerButton::Primary) && shift && !owns_drag)
    {
        camera.slide(dx, dy, size);
    } else if response.dragged_by(egui::PointerButton::Primary) && !owns_drag {
        let turn = f64::from(crate::gestures::orbit_speed());
        camera.orbit(dx * turn, dy * turn);
    }
    if response.hovered() {
        let gesture = crate::gestures::read(ui, 0.002);
        if gesture.pan != Vec2::ZERO {
            camera.slide(gesture.pan.x.into(), gesture.pan.y.into(), size);
        }
        if gesture.zoom != 1.0 {
            camera.magnify(f64::from(gesture.zoom));
        }
    }
    if response.double_clicked() {
        *camera = Camera::iso();
    }
}

/// The camera presets, in the corner of the view where a 3D program keeps them.
pub(super) fn camera_buttons(ui: &mut egui::Ui, rect: egui::Rect, camera: &mut Camera) {
    let area = egui::Rect::from_min_max(
        rect.left_top() + Vec2::new(12.0, 8.0),
        rect.right_top() + Vec2::new(-12.0, 40.0),
    );
    let mut overlay = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::right_to_left(egui::Align::Min)),
    );
    overlay.spacing_mut().item_spacing.x = 4.0;
    if overlay.button(tr("Fit")).clicked() {
        camera.zoom = 1.0;
        camera.pan = [0.0; 2];
    }
    for (label, preset) in [
        ("Top", Camera::top()),
        ("Side", Camera::side()),
        ("Front", Camera::front()),
        ("3D", Camera::iso()),
    ] {
        if overlay.button(tr(label)).clicked() {
            *camera = preset;
        }
    }
}

pub(super) fn pos(q: [f64; 2]) -> Pos2 {
    Pos2::new(q[0] as f32, q[1] as f32)
}

/// What the view hands back: the pointer's events over the model, and the frame it was fitted to.
struct CanvasOut {
    events: Vec<SpaceEvent>,
    frame: (V3, f64),
}

#[allow(clippy::too_many_arguments)]
fn canvas(
    ui: &mut egui::Ui,
    p: &Palette,
    model: &SpaceModel,
    solution: Option<&SpaceSolution>,
    view: SpaceView,
    camera: &mut Camera,
    height: f32,
    editor: &Editor,
    note: Option<String>,
) -> CanvasOut {
    let width = ui.available_width().max(320.0);
    let (response, painter) =
        ui.allocate_painter(Vec2::new(width, height), egui::Sense::click_and_drag());
    let rect = response.rect;
    painter.rect_filled(rect, 12.0, for_egui::color(p.surface_sunken));
    let painter = painter.with_clip_rect(rect);
    let fit = f64::from(rect.width().min(rect.height())) * FILL;
    let middle = [
        f64::from(rect.center().x),
        f64::from(rect.center().y) + f64::from(rect.height()) * 0.04,
    ];
    let frame = editor
        .frame
        .unwrap_or_else(|| space3d::bounds(model.nodes.iter().map(|n| n.position())));
    let mut events = Vec::new();
    let mut owns_drag = false;
    if editor.on {
        let before = camera.projection(frame.0, frame.1, middle, fit);
        let (found, grabbed) =
            super::structures_3d_edit::pointer(ui, &response, model, &before, editor);
        events = found;
        owns_drag = grabbed || editor.dragging.is_some();
    }
    steer(ui, &response, camera, fit, owns_drag);
    let proj = camera.projection(frame.0, frame.1, middle, fit);

    draw_ground(&painter, p, model, &proj);
    match solution {
        Some(solution) if view != SpaceView::Loads => {
            let k = space3d::scale(view, model, solution);
            draw_members(&painter, p, model, Some(solution), view, &proj);
            for i in 0..model.members.len() {
                if is_bar(model, i) && view != SpaceView::Deflection {
                    continue;
                }
                draw_diagram(&painter, p, model, solution, i, view, k, &proj);
            }
            draw_peak(&painter, p, model, solution, view, k, &proj);
            let scale_text = if view == SpaceView::Deflection {
                format!("×{}", short(k))
            } else {
                tr(view.unit()).to_owned()
            };
            painter.text(
                rect.left_top() + Vec2::new(14.0, 12.0),
                egui::Align2::LEFT_TOP,
                format!("{} ({})", tr(view.title()), scale_text),
                egui::FontId::proportional(font_size::SMALL),
                for_egui::color(p.text_secondary),
            );
        }
        // Loads asked for, or a structure that does not solve yet: what has been drawn and loaded.
        _ => {
            draw_members(&painter, p, model, solution, view, &proj);
            draw_loads(&painter, p, model, &proj);
        }
    }
    draw_supports(&painter, p, model, &proj);
    draw_names(&painter, p, model, &proj);
    draw_gizmo(&painter, p, rect, &proj);
    if !editor.on {
        painter.text(
            rect.right_bottom() - Vec2::new(14.0, 12.0),
            egui::Align2::RIGHT_BOTTOM,
            tr("Drag to turn, Shift-drag to slide, scroll to zoom, double-click to reset."),
            egui::FontId::proportional(font_size::SMALL),
            for_egui::color(p.text_tertiary),
        );
    }
    if editor.on {
        super::structures_3d_edit::overlay(ui, &response, &painter, p, model, &proj, editor);
    } else if let Some(solution) = solution {
        hover(&response, &painter, p, model, solution, &proj);
    }
    if let Some(note) = note {
        super::structures::banner(&painter, p, rect, &note);
    }
    camera_buttons(ui, rect, camera);
    CanvasOut { events, frame }
}

/// Whether member `i` is a truss bar.
fn is_bar(model: &SpaceModel, i: usize) -> bool {
    model
        .members
        .get(i)
        .is_some_and(|m| m.kind == vortia_struct::Kind::Truss)
}

// --- the scene -------------------------------------------------------------------------------

/// A faint grid on the floor of the structure, so the turning of the view reads as depth.
pub(super) fn draw_ground(
    painter: &egui::Painter,
    p: &Palette,
    model: &SpaceModel,
    proj: &Projection,
) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for n in &model.nodes {
        let q = n.position();
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    if lo[0] > hi[0] {
        return;
    }
    let reach = space3d::extent(model);
    let step = space3d::floor_step(reach);
    let margin = step;
    let (x0, x1) = (
        ((lo[0] - margin) / step).floor() * step,
        ((hi[0] + margin) / step).ceil() * step,
    );
    let (z0, z1) = (
        ((lo[2] - margin) / step).floor() * step,
        ((hi[2] + margin) / step).ceil() * step,
    );
    let floor = lo[1];
    let stroke = Stroke::new(1.0, for_egui::color(p.border_subtle));
    let lines = (((x1 - x0) / step) as usize + 1).max(((z1 - z0) / step) as usize + 1);
    if lines > 200 {
        return;
    }
    let mut x = x0;
    while x <= x1 + 1e-9 {
        let (a, _) = proj.point([x, floor, z0]);
        let (b, _) = proj.point([x, floor, z1]);
        painter.line_segment([pos(a), pos(b)], stroke);
        x += step;
    }
    let mut z = z0;
    while z <= z1 + 1e-9 {
        let (a, _) = proj.point([x0, floor, z]);
        let (b, _) = proj.point([x1, floor, z]);
        painter.line_segment([pos(a), pos(b)], stroke);
        z += step;
    }
}

fn node_point(model: &SpaceModel, i: usize) -> Option<V3> {
    model.nodes.get(i).map(|n| n.position())
}

fn draw_members(
    painter: &egui::Painter,
    p: &Palette,
    model: &SpaceModel,
    solution: Option<&SpaceSolution>,
    view: SpaceView,
    proj: &Projection,
) {
    let plain = Stroke::new(3.5, for_egui::color(p.text_secondary));
    let tension = for_egui::color(p.status_info_fg);
    let compression = for_egui::color(p.status_danger_fg);
    for (i, m) in model.members.iter().enumerate() {
        let (Some(a), Some(b)) = (node_point(model, m.start), node_point(model, m.end)) else {
            continue;
        };
        let (pa, _) = proj.point(a);
        let (pb, _) = proj.point(b);
        let mut stroke = plain;
        let bar_force = if is_bar(model, i) && view == SpaceView::Axial {
            solution
                .and_then(|s| s.members.get(i))
                .and_then(|r| r.n.first().copied())
                .filter(|n| n.abs() > 1e-9)
        } else {
            None
        };
        if let Some(n) = bar_force {
            stroke = Stroke::new(5.0, if n > 0.0 { tension } else { compression });
        }
        painter.line_segment([pos(pa), pos(pb)], stroke);
        if let Some(n) = bar_force {
            let mid = pos([(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0]);
            label_box(painter, p, mid + Vec2::new(0.0, -12.0), short(n / 1e3));
        }
        // A hinge is a small open ring just inside the end that is released.
        let ring = Stroke::new(1.5, for_egui::color(p.text_primary));
        let fill = for_egui::color(p.surface_sunken);
        let toward = |from: [f64; 2], to: [f64; 2]| {
            let d = [to[0] - from[0], to[1] - from[1]];
            let n = d[0].hypot(d[1]).max(1.0);
            pos([from[0] + d[0] / n * 8.0, from[1] + d[1] / n * 8.0])
        };
        if m.release_start && m.kind != vortia_struct::Kind::Truss {
            painter.circle(toward(pa, pb), 4.5, fill, ring);
        }
        if m.release_end && m.kind != vortia_struct::Kind::Truss {
            painter.circle(toward(pb, pa), 4.5, fill, ring);
        }
    }
    for n in &model.nodes {
        let (q, _) = proj.point(n.position());
        painter.circle_filled(pos(q), 3.2, for_egui::color(p.text_primary));
    }
}

fn draw_names(painter: &egui::Painter, p: &Palette, model: &SpaceModel, proj: &Projection) {
    if model.nodes.len() > 40 {
        return;
    }
    for n in &model.nodes {
        let (q, _) = proj.point(n.position());
        painter.text(
            pos(q) + Vec2::new(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            &n.name,
            egui::FontId::proportional(font_size::SMALL),
            for_egui::color(p.text_tertiary),
        );
    }
}

/// The three axes, drawn in a corner so the turning of the view is never lost.
pub(super) fn draw_gizmo(
    painter: &egui::Painter,
    p: &Palette,
    rect: egui::Rect,
    proj: &Projection,
) {
    draw_axes(
        painter,
        p,
        rect,
        proj,
        [
            ("X", [1.0, 0.0, 0.0]),
            ("Y", [0.0, 1.0, 0.0]),
            ("Z", [0.0, 0.0, 1.0]),
        ],
    );
}

/// Three axes, named and pointed as the camera sees them, in the corner of the view: the first in
/// red, the second in green and the third in blue.
pub(super) fn draw_axes(
    painter: &egui::Painter,
    p: &Palette,
    rect: egui::Rect,
    proj: &Projection,
    axes: [(&str, V3); 3],
) {
    draw_axes_at(
        painter,
        p,
        rect.left_bottom() + Vec2::new(38.0, -38.0),
        proj,
        axes,
    );
}

/// The same three axes, with their meeting point where the caller wants it.
pub(super) fn draw_axes_at(
    painter: &egui::Painter,
    p: &Palette,
    origin: Pos2,
    proj: &Projection,
    axes: [(&str, V3); 3],
) {
    for ((name, axis), colour) in
        axes.into_iter()
            .zip([p.status_danger_fg, p.status_success_fg, p.status_info_fg])
    {
        let Some(d) = proj.direction(axis) else {
            continue;
        };
        // How much of the axis lies across the screen: one pointing at the eye is short.
        let (a, _) = proj.point([0.0; 3]);
        let (b, _) = proj.point(axis);
        let reach = ((b[0] - a[0]).hypot(b[1] - a[1]) / proj.pixels_per_metre()).clamp(0.25, 1.0);
        let tip = origin + Vec2::new(d[0] as f32, d[1] as f32) * 24.0 * reach as f32;
        let colour = for_egui::color(colour);
        painter.line_segment([origin, tip], Stroke::new(2.0, colour));
        painter.text(
            tip + Vec2::new(d[0] as f32, d[1] as f32) * 8.0,
            egui::Align2::CENTER_CENTER,
            name,
            egui::FontId::monospace(font_size::SMALL),
            colour,
        );
    }
    painter.circle_filled(origin, 2.5, for_egui::color(p.text_secondary));
}

/// A value on a small raised label.
pub(super) fn label_box(painter: &egui::Painter, p: &Palette, at: Pos2, text: String) {
    let font = egui::FontId::monospace(font_size::SMALL);
    let galley = painter.layout_no_wrap(text, font, for_egui::color(p.text_primary));
    let rect = egui::Rect::from_center_size(at, galley.size() + Vec2::new(10.0, 4.0));
    painter.rect_filled(rect, 6.0, for_egui::color(p.surface_panel));
    painter.galley(
        rect.min + Vec2::new(5.0, 2.0),
        galley,
        for_egui::color(p.text_primary),
    );
}

// --- the diagrams ----------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn draw_diagram(
    painter: &egui::Painter,
    p: &Palette,
    model: &SpaceModel,
    solution: &SpaceSolution,
    member: usize,
    view: SpaceView,
    k: f64,
    proj: &Projection,
) {
    let Some(r) = solution.members.get(member) else {
        return;
    };
    let curve = space3d::diagram_points(model, solution, member, view, k);
    if curve.len() < 2 {
        return;
    }
    let screen: Vec<Pos2> = curve.iter().map(|q| pos(proj.point(*q).0)).collect();
    let stride = (screen.len() / if model.members.len() > 20 { 40 } else { 120 }).max(1);
    if view != SpaceView::Deflection {
        let Some(start) = model
            .members
            .get(member)
            .and_then(|m| node_point(model, m.start))
        else {
            return;
        };
        let ex = r.axes[0];
        let base = |i: usize| {
            let s = r.x.get(i).copied().unwrap_or(0.0);
            pos(proj
                .point([
                    start[0] + ex[0] * s,
                    start[1] + ex[1] * s,
                    start[2] + ex[2] * s,
                ])
                .0)
        };
        let positive = for_egui::color(p.status_info_fg);
        let negative = for_egui::color(p.status_danger_fg);
        let mut mesh = egui::epaint::Mesh::default();
        let mut i = 0;
        while i + 1 < screen.len() {
            let j = (i + stride).min(screen.len() - 1);
            if j <= i {
                break;
            }
            let mean = (space3d::value_at(view, r, i) + space3d::value_at(view, r, j)) / 2.0;
            let colour = if mean >= 0.0 { positive } else { negative }.gamma_multiply(0.26);
            let (ci, cj) = (
                screen.get(i).copied().unwrap_or(Pos2::ZERO),
                screen.get(j).copied().unwrap_or(Pos2::ZERO),
            );
            let at = u32::try_from(mesh.vertices.len()).unwrap_or(0);
            for c in [base(i), base(j), cj, ci] {
                mesh.colored_vertex(c, colour);
            }
            mesh.add_triangle(at, at + 1, at + 2);
            mesh.add_triangle(at, at + 2, at + 3);
            i = j;
        }
        painter.add(egui::Shape::mesh(mesh));
    }
    let line: Vec<Pos2> = screen.iter().step_by(stride).copied().collect();
    painter.add(egui::Shape::line(
        line,
        Stroke::new(2.0, for_egui::color(p.accent_default)),
    ));
}

/// The biggest value of the view on the whole frame, written where it happens.
fn draw_peak(
    painter: &egui::Painter,
    p: &Palette,
    model: &SpaceModel,
    solution: &SpaceSolution,
    view: SpaceView,
    k: f64,
    proj: &Projection,
) {
    let mut best: Option<(usize, usize, f64)> = None;
    for (mi, r) in solution.members.iter().enumerate() {
        if is_bar(model, mi) && view != SpaceView::Deflection {
            continue;
        }
        for i in 0..r.x.len() {
            let v = space3d::value_at(view, r, i);
            if best.is_none_or(|(_, _, b)| v.abs() > b.abs()) {
                best = Some((mi, i, v));
            }
        }
    }
    let Some((mi, i, v)) = best else { return };
    if v.abs() < 1e-9 {
        return;
    }
    let curve = space3d::diagram_points(model, solution, mi, view, k);
    let Some(q) = curve.get(i) else { return };
    let text = if view == SpaceView::Deflection {
        format!("{} mm", short(v * 1e3))
    } else {
        short(v / 1e3)
    };
    label_box(
        painter,
        p,
        pos(proj.point(*q).0) + Vec2::new(0.0, -16.0),
        text,
    );
}

// --- supports and loads ----------------------------------------------------------------------

pub(super) fn draw_supports(
    painter: &egui::Painter,
    p: &Palette,
    model: &SpaceModel,
    proj: &Projection,
) {
    let stroke = Stroke::new(1.8, for_egui::color(p.text_primary));
    let ground = for_egui::color(p.text_secondary);
    for s in &model.supports {
        let Some(n) = model.nodes.get(s.node) else {
            continue;
        };
        let (q, _) = proj.point(n.position());
        let at = pos(q);
        let held_t = s.fixed[..3].iter().filter(|f| **f).count();
        let held_r = s.fixed[3..].iter().filter(|f| **f).count();
        let springy = s.spring.iter().any(|k| *k > 0.0);
        if held_t == 3 && held_r == 3 {
            let r = egui::Rect::from_center_size(at + Vec2::new(0.0, 9.0), Vec2::splat(14.0));
            painter.rect(
                r,
                2.0,
                ground.gamma_multiply(0.35),
                stroke,
                egui::StrokeKind::Inside,
            );
        } else if held_t > 0 {
            let tri = vec![
                at + Vec2::new(0.0, 2.0),
                at + Vec2::new(-9.0, 17.0),
                at + Vec2::new(9.0, 17.0),
            ];
            painter.add(egui::Shape::convex_polygon(
                tri,
                ground.gamma_multiply(0.35),
                stroke,
            ));
            if held_t < 3 {
                painter.line_segment(
                    [at + Vec2::new(-11.0, 21.0), at + Vec2::new(11.0, 21.0)],
                    stroke,
                );
            }
        } else if held_r > 0 || springy {
            painter.circle_stroke(at + Vec2::new(0.0, 9.0), 6.0, stroke);
        }
    }
}

/// An arrow with a head, from `tail` to `head`.
fn arrow(painter: &egui::Painter, tail: Pos2, head: Pos2, colour: Color32, double: bool) {
    let stroke = Stroke::new(1.6, colour);
    painter.line_segment([tail, head], stroke);
    let d = head - tail;
    let n = d.length();
    if n < 3.0 {
        return;
    }
    let u = d / n;
    let side = Vec2::new(-u.y, u.x);
    let heads: &[(Pos2, f32)] = if double {
        &[(head, 1.0), (head - u * 7.0, 1.0)]
    } else {
        &[(head, 1.0)]
    };
    for (tip, s) in heads {
        for sign in [1.0f32, -1.0] {
            painter.line_segment([*tip, *tip - u * 8.0 + side * 4.0 * sign * *s], stroke);
        }
    }
}

/// The global direction of a load component triple.
fn global_vector(axes: &[[f64; 3]; 3], v: [f64; 3], global: bool) -> V3 {
    if global {
        v
    } else {
        std::array::from_fn(|c| axes[0][c] * v[0] + axes[1][c] * v[1] + axes[2][c] * v[2])
    }
}

fn draw_loads(painter: &egui::Painter, p: &Palette, model: &SpaceModel, proj: &Projection) {
    let colour = for_egui::color(p.status_warning_fg);
    let font = egui::FontId::monospace(font_size::SMALL);
    let label = |at: Pos2, text: String| {
        painter.text(at, egui::Align2::CENTER_CENTER, text, font.clone(), colour);
    };
    let push = |at: V3, v: V3, length: f32, double: bool, text: Option<String>| {
        let (q, _) = proj.point(at);
        let Some(d) = proj.direction(v) else {
            // A load along the line of sight is a dot with a ring.
            painter.circle_stroke(pos(q), 6.0, Stroke::new(1.6, colour));
            painter.circle_filled(pos(q), 2.0, colour);
            if let Some(t) = text {
                label(pos(q) + Vec2::new(0.0, -14.0), t);
            }
            return;
        };
        let dir = Vec2::new(d[0] as f32, d[1] as f32);
        arrow(
            painter,
            pos(q) - dir * (length + 4.0),
            pos(q) - dir * 4.0,
            colour,
            double,
        );
        if let Some(t) = text {
            label(
                pos(q) - dir * (length + 4.0)
                    + Vec2::new(0.0, if dir.y > 0.0 { -10.0 } else { 10.0 }),
                t,
            );
        }
    };
    for load in &model.node_loads {
        let Some(n) = model.nodes.get(load.node) else {
            continue;
        };
        let at = n.position();
        let f = [load.f[0], load.f[1], load.f[2]];
        let force = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
        if force > 0.0 {
            push(
                at,
                f,
                44.0,
                false,
                Some(format!("{} kN", short(force / 1e3))),
            );
        }
        let m = [load.f[3], load.f[4], load.f[5]];
        let moment = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
        if moment > 0.0 {
            push(
                at,
                m,
                30.0,
                true,
                Some(format!("{} kN·m", short(moment / 1e3))),
            );
        }
    }
    for load in &model.member_loads {
        let Some(m) = model.members.get(load.member) else {
            continue;
        };
        let (Some(a), Some(b)) = (node_point(model, m.start), node_point(model, m.end)) else {
            continue;
        };
        let Ok((length, axes)) = vortia_struct::space::member_axes(a, b, m.roll) else {
            continue;
        };
        let ex = axes[0];
        let on = |s: f64| -> V3 { std::array::from_fn(|c| a[c] + ex[c] * s) };
        match load.kind {
            SpaceLoadKind::Distributed {
                w1,
                w2,
                from,
                to,
                global,
            } => {
                let big = (0..3)
                    .map(|c| w1[c].abs().max(w2[c].abs()))
                    .fold(0.0_f64, f64::max);
                if big <= 0.0 || to <= from {
                    continue;
                }
                let n = ((to - from) / length.max(1e-9) * 7.0)
                    .ceil()
                    .clamp(2.0, 9.0) as usize;
                let mut tails = Vec::new();
                for j in 0..=n {
                    let t = j as f64 / n as f64;
                    let w: [f64; 3] = std::array::from_fn(|c| w1[c] + (w2[c] - w1[c]) * t);
                    let g = global_vector(&axes, w, global);
                    let mag = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
                    if mag <= 0.0 {
                        continue;
                    }
                    let at = on(from + (to - from) * t);
                    let len = (10.0 + 24.0 * mag / big.max(mag)) as f32;
                    let (q, _) = proj.point(at);
                    if let Some(d) = proj.direction(g) {
                        let dir = Vec2::new(d[0] as f32, d[1] as f32);
                        arrow(
                            painter,
                            pos(q) - dir * (len + 3.0),
                            pos(q) - dir * 3.0,
                            colour,
                            false,
                        );
                        tails.push(pos(q) - dir * (len + 3.0));
                    }
                }
                if tails.len() > 1 {
                    painter.add(egui::Shape::line(tails, Stroke::new(1.2, colour)));
                }
                let mid = on((from + to) / 2.0);
                let g = global_vector(&axes, w1, global);
                let mag = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
                let g2 = global_vector(&axes, w2, global);
                let mag2 = (g2[0] * g2[0] + g2[1] * g2[1] + g2[2] * g2[2]).sqrt();
                let (q, _) = proj.point(mid);
                label(
                    pos(q) + Vec2::new(0.0, 34.0),
                    format!("{} kN/m", short(mag.max(mag2) / 1e3)),
                );
            }
            SpaceLoadKind::Point { p: f, a: s, global } => {
                let g = global_vector(&axes, f, global);
                let mag = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
                if mag > 0.0 {
                    push(
                        on(s),
                        g,
                        44.0,
                        false,
                        Some(format!("{} kN", short(mag / 1e3))),
                    );
                }
            }
        }
    }
}

// --- the pointer -----------------------------------------------------------------------------

fn hover(
    response: &egui::Response,
    painter: &egui::Painter,
    p: &Palette,
    model: &SpaceModel,
    solution: &SpaceSolution,
    proj: &Projection,
) {
    let Some(pointer) = response.hover_pos() else {
        return;
    };
    if response.dragged() {
        return;
    }
    let Some(hit) = space3d::probe(
        model,
        solution,
        proj,
        [f64::from(pointer.x), f64::from(pointer.y)],
        14.0,
    ) else {
        return;
    };
    let (Some(m), Some(r)) = (
        model.members.get(hit.member),
        solution.members.get(hit.member),
    ) else {
        return;
    };
    let Some(a) = node_point(model, m.start) else {
        return;
    };
    let ex = r.axes[0];
    let on: V3 = std::array::from_fn(|c| a[c] + ex[c] * hit.at);
    painter.circle(
        pos(proj.point(on).0),
        5.0,
        for_egui::color(p.accent_default),
        Stroke::new(1.5, for_egui::color(p.surface_panel)),
    );
    let name = m.name.clone();
    response.clone().on_hover_ui_at_pointer(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(format!("{name}  x = {} m", short(hit.at))).strong());
        let line = |ui: &mut egui::Ui, label: &'static str, value: String| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr(label)).color(for_egui::color(p.text_secondary)));
                ui.label(RichText::new(value).font(eng::value_font()));
            });
        };
        line(ui, "Axial force", format!("{} kN", short(hit.n / 1e3)));
        line(ui, "Shear Vy", format!("{} kN", short(hit.v[0] / 1e3)));
        line(ui, "Shear Vz", format!("{} kN", short(hit.v[1] / 1e3)));
        line(ui, "Torque", format!("{} kN·m", short(hit.t / 1e3)));
        line(ui, "Moment My", format!("{} kN·m", short(hit.m[0] / 1e3)));
        line(ui, "Moment Mz", format!("{} kN·m", short(hit.m[1] / 1e3)));
        let total = (hit.d[1] * hit.d[1] + hit.d[2] * hit.d[2]).sqrt();
        line(ui, "Deflection", format!("{} mm", short(total * 1e3)));
    });
}

// --- the tables ------------------------------------------------------------------------------

fn range(v: &[f64]) -> (f64, f64) {
    v.iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(*x), hi.max(*x)))
}

fn peak(v: &[f64]) -> f64 {
    v.iter().fold(0.0_f64, |m, x| m.max(x.abs()))
}

/// The reactions and the member extremes of a solved space frame.
pub(super) fn tables(ui: &mut egui::Ui, look: &Look, model: &SpaceModel, solution: &SpaceSolution) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "st3-reactions", tr("Reactions"), |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("vortia_space_reactions_scroll")
            .show(ui, |ui| {
                egui::Grid::new("vortia_space_reactions")
                    .num_columns(7)
                    .spacing([26.0, 2.0])
                    .show(ui, |ui| {
                        for head in [
                            "Node",
                            "Fx (kN)",
                            "Fy (kN)",
                            "Fz (kN)",
                            "Mx (kN·m)",
                            "My (kN·m)",
                            "Mz (kN·m)",
                        ] {
                            heading(ui, p, head);
                        }
                        ui.end_row();
                        for r in &solution.reactions {
                            let name = model.nodes.get(r.node).map_or("?", |n| n.name.as_str());
                            ui.label(name);
                            for value in r.f {
                                if value.abs() < 1e-6 {
                                    ui.label(
                                        RichText::new("–").color(for_egui::color(p.text_tertiary)),
                                    );
                                } else {
                                    number(ui, short(value / 1e3));
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
    });
    ui.add_space(space::MD);
    super::module_bar::section(ui, look, "st3-members", tr("Members"), |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("vortia_space_members")
            .show(ui, |ui| {
                egui::Grid::new("vortia_space_extremes")
                    .num_columns(10)
                    .spacing([22.0, 2.0])
                    .show(ui, |ui| {
                        for head in [
                            "Member",
                            "Length (m)",
                            "N min…max (kN)",
                            "Vy max (kN)",
                            "Vz max (kN)",
                            "T max (kN·m)",
                            "My max (kN·m)",
                            "Mz max (kN·m)",
                            "Deflection (mm)",
                            "Stress (MPa)",
                            "Use of yield",
                        ] {
                            heading(ui, p, head);
                        }
                        ui.end_row();
                        for (m, r) in model.members.iter().zip(&solution.members) {
                            let (n_lo, n_hi) = range(&r.n);
                            ui.label(&m.name);
                            number(ui, short(r.length));
                            number(ui, format!("{} … {}", short(n_lo / 1e3), short(n_hi / 1e3)));
                            for v in [&r.vy, &r.vz, &r.t, &r.my, &r.mz] {
                                number(ui, short(peak(v) / 1e3));
                            }
                            let defl =
                                r.dy.iter()
                                    .zip(&r.dz)
                                    .fold(0.0_f64, |b, (y, z)| b.max(y.hypot(*z)));
                            number(ui, short(defl * 1e3));
                            number(ui, short(r.max_stress / 1e6));
                            if r.utilisation > 0.0 {
                                let u = r.utilisation;
                                let colour = if u > 1.0 {
                                    p.status_danger_fg
                                } else if u > 0.8 {
                                    p.status_warning_fg
                                } else {
                                    p.status_success_fg
                                };
                                ui.label(
                                    RichText::new(format!("{:.0} %", u * 100.0))
                                        .font(eng::value_font())
                                        .color(for_egui::color(colour)),
                                );
                            } else {
                                ui.label(
                                    RichText::new("–").color(for_egui::color(p.text_tertiary)),
                                );
                            }
                            ui.end_row();
                        }
                    });
            });
    });
    ui.add_space(space::SM);
    let worst = solution
        .residual
        .iter()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let ok = worst <= 1e-6 * solution.scale.max(1.0);
    ui.label(
        RichText::new(if ok {
            tr("Equilibrium check passed: the loads and the reactions balance.").to_owned()
        } else {
            trf(
                "Equilibrium check failed: {} N out of balance.",
                &[&short(worst)],
            )
        })
        .color(for_egui::color(if ok {
            p.status_success_fg
        } else {
            p.status_danger_fg
        })),
    );
    for note in &solution.notes {
        ui.add(
            egui::Label::new(
                RichText::new(crate::engine_es::message(note))
                    .color(for_egui::color(p.status_info_fg)),
            )
            .wrap(),
        );
    }
}
