// SPDX-License-Identifier: GPL-3.0-or-later
//! The Solids page of Home: a block drawn in three dimensions, deformed and coloured by its
//! stress, held and loaded on each of its faces, with the numbers beside it. It is solved again,
//! on a worker, whenever anything changes; the view turns, slides and zooms like the 3D view of
//! Structures, the faces are picked on the drawing itself, and the load can be played from
//! nothing to the whole of it.

use super::drawn_view;
use super::plate_view::{self as pv, MPA, mpa, newtons, sig};
use super::structures_3d::{self as view3d, FILL};
use crate::drawn_plate::Start;
use crate::i18n::tr;
use crate::solids::{
    Condition, EXAMPLES, FACES, Field, Kind, Outcome, RAMP, Setup, Skin, Solids, Solved,
    face_title, mesh,
};
use crate::space3d::{Projection, V3};
use eframe::egui::{self, Align, Color32, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_fem::solid::Face;

/// The least height of the drawing, however short the window.
const CANVAS_MIN: f32 = 420.0;
/// The room the load player takes under the drawing.
const BAR: f32 = 64.0;

/// The four corners of each face, in order round it. A corner is a number of three bits: bit 0 is
/// set at the far end of x, bit 1 of y and bit 2 of z.
const QUADS: [(Face, [usize; 4]); 6] = [
    (Face::XMin, [0, 2, 6, 4]),
    (Face::XMax, [1, 3, 7, 5]),
    (Face::YMin, [0, 1, 5, 4]),
    (Face::YMax, [2, 3, 7, 6]),
    (Face::ZMin, [0, 1, 3, 2]),
    (Face::ZMax, [4, 5, 7, 6]),
];

/// A point of the block (x, y, z with z up) in the axes of the camera (y up, z towards the eye),
/// where the block's y runs away from the viewer.
fn to_view(p: [f64; 3]) -> V3 {
    [p[0], p[2], -p[1]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn add(a: V3, b: V3, k: f64) -> V3 {
    [a[0] + k * b[0], a[1] + k * b[1], a[2] + k * b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Draws the page. Returns whether the person asked to leave it.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Solids) -> bool {
    state.tick(ui.ctx());
    super::module_bar::wide(ui, |ui| workspace(ui, look, state))
}

fn workspace(ui: &mut egui::Ui, look: &Look, state: &mut Solids) -> bool {
    let mut pick = None;
    let mut save = false;
    let mut send = None;
    let mut list_asked = false;
    let close = super::module_bar::header(
        ui,
        look,
        "cube",
        tr("Solids"),
        tr("Stress and deformation in a solid"),
        |ui| {
            let list: Vec<_> = EXAMPLES.iter().map(|e| (e.id, e.title, e.detail)).collect();
            pick = pv::examples_menu(ui, "vortia_solids_examples", state.example, &list);
            if state.setup.piece.is_some()
                && let Some(to) = super::studies::study_menu(ui, "solids")
            {
                send = Some(to);
            }
            if ui.button(tr("Save")).clicked() {
                save = true;
            }
            if ui.button(tr("Studies")).clicked() {
                list_asked = true;
            }
        },
    );
    state.save_asked |= save;
    state.send = send.or(state.send);
    state.start |= list_asked;
    if let Some(id) = pick {
        state.load_example(id);
    }
    ui.add_space(space::SM);
    let height = super::module_bar::fit_height(ui, CANVAS_MIN, 1400.0);
    let total = ui.available_width();
    let panel_width = (total * 0.32).clamp(300.0, 400.0);
    let main_width = (total - panel_width - space::LG).max(360.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(main_width);
            drawing(ui, look, state, height);
        });
        ui.add_space(space::LG);
        ui.vertical(|ui| {
            ui.set_width(panel_width);
            egui::ScrollArea::vertical()
                .id_salt("vortia_solids_panel")
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| side_panel(ui, look, state));
        });
    });
    close
}

// --- the drawing -----------------------------------------------------------------------------

fn kind_colour(p: &Palette, c: Condition) -> Color32 {
    for_egui::color(match Kind::of(c) {
        Kind::Free => p.text_tertiary,
        Kind::Fixed | Kind::Roller => p.accent_default,
        Kind::Pressure => p.status_danger_fg,
        Kind::Traction => p.status_warning_fg,
    })
}

/// What a condition says in a few characters, or nothing for a free face.
fn condition_text(c: Condition) -> Option<String> {
    match c {
        Condition::Free => None,
        Condition::Fixed => Some(tr("Fixed").to_owned()),
        Condition::Roller => Some(tr("Roller").to_owned()),
        Condition::Pressure(p) => Some(mpa(p)),
        Condition::Traction(t) => {
            let parts: Vec<String> = ["x", "y", "z"]
                .iter()
                .zip(t)
                .filter(|(_, v)| v.abs() > 0.0)
                .map(|(axis, v)| format!("{axis} {}", sig(v / MPA)))
                .collect();
            Some(format!("{} MPa", parts.join(" · ")))
        }
    }
}

/// Where the block is on the screen: the camera, the corners and which faces look at the eye.
struct Frame {
    proj: Projection,
    /// The corners of the block in the camera's axes, moved by the displacement on show.
    corners: [V3; 8],
    /// Whether each face of [`FACES`] looks towards the eye.
    facing: [bool; 6],
    /// The direction to the eye, for a piece whose triangles each have a normal of their own.
    eye: V3,
    piece: bool,
}

impl Frame {
    /// Whether a triangle of the surface looks towards the eye.
    fn sees(&self, s: &Skin) -> bool {
        if self.piece {
            dot(to_view(s.normal), self.eye) > 0.0
        } else {
            self.facing.get(s.patch).copied().unwrap_or(false)
        }
    }

    fn screen(&self, p: V3) -> (Pos2, f64) {
        let (at, depth) = self.proj.point(p);
        (view3d::pos(at), depth)
    }

    fn faces_eye(&self, face: Face) -> bool {
        FACES
            .iter()
            .position(|f| *f == face)
            .and_then(|i| self.facing.get(i))
            .copied()
            .unwrap_or(false)
    }

    fn quad(&self, face: Face) -> [V3; 4] {
        let corner = |k: usize| {
            QUADS
                .iter()
                .find(|(f, _)| *f == face)
                .and_then(|(_, ids)| ids.get(k))
                .and_then(|&i| self.corners.get(i))
                .copied()
                .unwrap_or([0.0; 3])
        };
        [corner(0), corner(1), corner(2), corner(3)]
    }

    /// The face under the pointer: the nearest of those that look at the eye.
    fn face_at(&self, pos: Pos2) -> Option<usize> {
        FACES
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, f)| self.faces_eye(*f))
            .filter_map(|(index, face)| {
                let q = self.quad(face);
                let points = q.map(|c| self.screen(c).0);
                let depth = q.iter().map(|c| self.screen(*c).1).sum::<f64>() / 4.0;
                inside(&points, pos).then_some((index, depth))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }
}

/// Whether `pos` is inside the convex polygon `points`, whichever way round it is wound.
fn inside(points: &[Pos2; 4], pos: Pos2) -> bool {
    let mut sign = 0.0_f32;
    for k in 0..4 {
        let (Some(a), Some(b)) = (points.get(k), points.get((k + 1) % 4)) else {
            return false;
        };
        let side = (b.x - a.x) * (pos.y - a.y) - (b.y - a.y) * (pos.x - a.x);
        if side == 0.0 {
            continue;
        }
        if sign == 0.0 {
            sign = side.signum();
        } else if side.signum() != sign {
            return false;
        }
    }
    true
}

fn drawing(ui: &mut egui::Ui, look: &Look, state: &mut Solids, height: f32) {
    if let Some(draft) = state.draft.as_mut().filter(|d| d.editing) {
        drawn_view::editor_canvas(ui, draft, height);
        return;
    }
    let p = &look.palette;
    let dt = ui.input(|i| i.stable_dt);
    state.player.tick(dt, RAMP);
    let width = ui.available_width().max(320.0);
    let (response, painter) = ui.allocate_painter(
        Vec2::new(width, (height - BAR).max(300.0)),
        egui::Sense::click_and_drag(),
    );
    let rect = response.rect;
    painter.rect_filled(rect, 12.0, for_egui::color(p.surface_sunken));
    let painter = painter.with_clip_rect(rect);

    let fit = f64::from(rect.width().min(rect.height())) * FILL;
    let middle = [
        f64::from(rect.center().x),
        f64::from(rect.center().y) + f64::from(rect.height()) * 0.04,
    ];
    view3d::steer(ui, &response, &mut state.camera, fit, false);
    let size = state.setup.size;
    let centre = to_view(size.map(|s| s / 2.0));
    let radius = (size.iter().map(|s| s * s).sum::<f64>()).sqrt() / 2.0;
    let proj = state.camera.projection(centre, radius, middle, fit);

    let shown = state.shown().cloned();
    let share = state.load_share();
    let factor = match &shown {
        Some(solved) if state.deformed => state.scale(solved) * share,
        _ => 0.0,
    };
    let piece = !state.setup.is_block();
    let corners = std::array::from_fn(|k| {
        let at = match &shown {
            Some(solved) if !piece => {
                solved.moved(solved.corners.get(k).copied().unwrap_or(0), factor)
            }
            _ => {
                let [sx, sy, sz] = size;
                let at = |axis: usize, far: f64| if k >> axis & 1 == 1 { far } else { 0.0 };
                [at(0, sx), at(1, sy), at(2, sz)]
            }
        };
        to_view(at)
    });
    let eye = proj.line_of_sight();
    let facing = FACES.map(|face| dot(to_view(face.normal()), eye) > 0.0);
    let frame = Frame {
        proj,
        corners,
        facing,
        eye,
        piece,
    };

    let pointer = response.hover_pos().filter(|_| !response.dragged());
    // A block's faces are picked on its corners; a piece has no faces to speak of, so the triangle
    // under the pointer says which patch it is.
    let mut hovered = pointer
        .filter(|_| !piece)
        .and_then(|pos| frame.face_at(pos));

    let mut drawn = Vec::new();
    match &shown {
        Some(solved) => {
            drawn = paint_surface(&painter, &frame, solved, state, share, factor);
            if piece && state.setup.imported.is_none() {
                hovered = pointer
                    .and_then(|pos| triangle_at(&drawn, pos))
                    .map(|t| t.patch);
            }
            if state.show_mesh {
                mesh_lines(&painter, &frame, solved, factor);
            }
            paint_edges(&painter, &frame, p, Some(solved), factor);
        }
        None => {
            paint_block(&painter, &frame, p);
            paint_edges(&painter, &frame, p, None, factor);
        }
    }
    if hovered.is_some() {
        ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        state.selected = hovered;
    }
    paint_face_marks(
        &painter,
        &frame,
        p,
        state,
        hovered,
        shown.as_deref(),
        factor,
    );
    match (&shown, piece) {
        (Some(solved), true) if state.setup.imported.is_some() => {
            paint_deck_marks(&painter, &frame, p, solved, factor);
        }
        (Some(solved), true) => paint_piece_symbols(&painter, &frame, p, solved, factor),
        (None, true) if state.setup.imported.is_some() => {}
        _ => paint_symbols(&painter, &frame, p, &state.setup),
    }
    if let Some(solved) = &shown {
        legend(&painter, rect, solved, state, p);
        peak(
            &painter,
            &frame,
            &drawn,
            solved,
            state.field,
            share,
            factor,
            p,
        );
        if let Some(pos) = response.hover_pos().filter(|_| !response.dragged())
            && let Some(v) = value_at(&drawn, solved, state.field, pos)
        {
            pv::probe_tag(
                &painter,
                pos,
                format!(
                    "{} {}",
                    sig(show(state.field, v * share)),
                    unit(state.field)
                ),
                p,
            );
        }
    }
    status(&painter, rect, state, p);
    view3d::draw_axes_at(
        &painter,
        p,
        rect.right_bottom() + Vec2::new(-38.0, -38.0),
        &frame.proj,
        [
            ("x", [1.0, 0.0, 0.0]),
            ("y", [0.0, 0.0, -1.0]),
            ("z", [0.0, 1.0, 0.0]),
        ],
    );
    view3d::camera_buttons(ui, rect, &mut state.camera);
    load_bar(ui, look, state);
}

/// A field's value on the units it is read in: megapascals, or millimetres.
fn show(field: Field, v: f64) -> f64 {
    if field.is_stress() { v / MPA } else { v * 1e3 }
}

fn unit(field: Field) -> &'static str {
    if field.is_stress() { "MPa" } else { "mm" }
}

/// A triangle of the surface as drawn: its nodes and where they are on the screen.
struct Drawn {
    nodes: [usize; 3],
    points: [Pos2; 3],
    patch: usize,
}

/// The triangle under `pos`, the nearest of those drawn (they come nearest last).
fn triangle_at(drawn: &[Drawn], pos: Pos2) -> Option<&Drawn> {
    drawn.iter().rev().find(|t| {
        let [a, b, c] = t.points;
        let side = |p: Pos2, q: Pos2| (q.x - p.x) * (pos.y - p.y) - (q.y - p.y) * (pos.x - p.x);
        let (d1, d2, d3) = (side(a, b), side(b, c), side(c, a));
        let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
        let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
        !(negative && positive)
    })
}

/// The surface as colour, smooth between the nodes, shaded a little by how squarely each face
/// looks at the eye. The colours keep the scale of the whole load, so they grow as the ramp
/// plays. Returns the triangles drawn, nearest last.
fn paint_surface(
    painter: &egui::Painter,
    frame: &Frame,
    solved: &Solved,
    state: &Solids,
    share: f64,
    factor: f64,
) -> Vec<Drawn> {
    let (lo, hi) = solved.range(state.field);
    let span = (hi - lo).max(1e-12);
    let values = solved.field(state.field);
    let eye = frame.proj.line_of_sight();
    let mut visible: Vec<(f64, Drawn, f64)> = solved
        .skin
        .iter()
        .filter(|s| frame.sees(s))
        .filter_map(|s| {
            let at = |k: usize| {
                let node = *s.nodes.get(k)?;
                Some(frame.screen(to_view(solved.moved(node, factor))))
            };
            let (a, b, c) = (at(0)?, at(1)?, at(2)?);
            let shade = 0.78 + 0.22 * dot(to_view(s.normal), eye).clamp(0.0, 1.0);
            Some((
                (a.1 + b.1 + c.1) / 3.0,
                Drawn {
                    nodes: s.nodes,
                    points: [a.0, b.0, c.0],
                    patch: s.patch,
                },
                shade,
            ))
        })
        .collect();
    visible.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut mesh = egui::Mesh::default();
    for (_, tri, shade) in &visible {
        for (&node, &at) in tri.nodes.iter().zip(&tri.points) {
            let v = values.get(node).copied().unwrap_or(0.0) * share;
            let [r, g, b] = crate::fieldview::scale(((v - lo) / span) as f32);
            let lit = |c: u8| (f64::from(c) * shade).round().clamp(0.0, 255.0) as u8;
            mesh.colored_vertex(at, Color32::from_rgb(lit(r), lit(g), lit(b)));
        }
        let n = mesh.vertices.len() as u32;
        mesh.add_triangle(n - 3, n - 2, n - 1);
    }
    painter.add(egui::Shape::mesh(mesh));
    visible.into_iter().map(|(_, tri, _)| tri).collect()
}

/// The block before it has been solved: its faces in the colour of a panel.
fn paint_block(painter: &egui::Painter, frame: &Frame, p: &Palette) {
    let eye = frame.proj.line_of_sight();
    let mut faces: Vec<(f64, Face)> = FACES
        .iter()
        .copied()
        .filter(|f| frame.faces_eye(*f))
        .map(|f| {
            let depth = frame
                .quad(f)
                .iter()
                .map(|c| frame.screen(*c).1)
                .sum::<f64>()
                / 4.0;
            (depth, f)
        })
        .collect();
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    let base = for_egui::color(p.surface_panel);
    for (_, face) in faces {
        let shade = 0.84 + 0.16 * dot(to_view(face.normal()), eye).clamp(0.0, 1.0);
        let lit = |c: u8| (f64::from(c) * shade).round().clamp(0.0, 255.0) as u8;
        let fill = Color32::from_rgb(lit(base.r()), lit(base.g()), lit(base.b()));
        let points = frame.quad(face).map(|c| frame.screen(c).0).to_vec();
        painter.add(egui::Shape::convex_polygon(points, fill, Stroke::NONE));
    }
}

/// The lines where two faces meet, for the faces that can be seen.
fn paint_edges(
    painter: &egui::Painter,
    frame: &Frame,
    p: &Palette,
    solved: Option<&Solved>,
    factor: f64,
) {
    let stroke = Stroke::new(1.3, for_egui::color(p.border_strong));
    match solved {
        Some(solved) => {
            for &(a, b, ta, tb) in &solved.edges {
                let seen = [ta, tb]
                    .iter()
                    .any(|&t| solved.skin.get(t).is_some_and(|s| frame.sees(s)));
                if seen {
                    let at = |n: usize| frame.screen(to_view(solved.moved(n, factor))).0;
                    painter.line_segment([at(a), at(b)], stroke);
                }
            }
        }
        None => {
            for face in FACES.into_iter().filter(|f| frame.faces_eye(*f)) {
                let points: Vec<Pos2> = frame
                    .quad(face)
                    .iter()
                    .map(|c| frame.screen(*c).0)
                    .collect();
                painter.add(egui::Shape::closed_line(points, stroke));
            }
        }
    }
}

/// The triangles of the surface that can be seen, outlined.
fn mesh_lines(painter: &egui::Painter, frame: &Frame, solved: &Solved, factor: f64) {
    if solved.skin.len() > 30_000 {
        return;
    }
    let stroke = Stroke::new(0.6, Color32::from_black_alpha(70));
    for s in solved.skin.iter().filter(|s| frame.sees(s)) {
        let at = |k: usize| {
            s.nodes
                .get(k)
                .map(|&n| frame.screen(to_view(solved.moved(n, factor))).0)
        };
        if let (Some(a), Some(b), Some(c)) = (at(0), at(1), at(2)) {
            painter.add(egui::Shape::closed_line(vec![a, b, c], stroke));
        }
    }
}

/// The patch under the pointer and the one picked, tinted and outlined.
fn paint_face_marks(
    painter: &egui::Painter,
    frame: &Frame,
    p: &Palette,
    state: &Solids,
    hovered: Option<usize>,
    solved: Option<&Solved>,
    factor: f64,
) {
    let accent = for_egui::color(p.accent_default);
    for (patch, alpha, weight) in [(hovered, 36, 1.0), (state.selected, 70, 2.4)] {
        let Some(patch) = patch else {
            continue;
        };
        let tint = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha);
        let tinted = |solved: &Solved| {
            let mut mesh = egui::Mesh::default();
            for s in solved
                .skin
                .iter()
                .filter(|s| s.patch == patch && frame.sees(s))
            {
                for &node in &s.nodes {
                    mesh.colored_vertex(frame.screen(to_view(solved.moved(node, factor))).0, tint);
                }
                let n = mesh.vertices.len() as u32;
                mesh.add_triangle(n - 3, n - 2, n - 1);
            }
            painter.add(egui::Shape::mesh(mesh));
        };
        if frame.piece {
            let Some(solved) = solved else {
                continue;
            };
            tinted(solved);
            for &(a, b, ta, tb) in &solved.edges {
                let owned = [ta, tb].iter().any(|&t| {
                    solved
                        .skin
                        .get(t)
                        .is_some_and(|s| s.patch == patch && frame.sees(s))
                });
                if owned {
                    let at = |n: usize| frame.screen(to_view(solved.moved(n, factor))).0;
                    painter.line_segment([at(a), at(b)], Stroke::new(weight, accent));
                }
            }
            continue;
        }
        let Some(face) = FACES.get(patch).copied().filter(|f| frame.faces_eye(*f)) else {
            continue;
        };
        let outline = frame.quad(face).map(|c| frame.screen(c).0).to_vec();
        match solved {
            Some(solved) => tinted(solved),
            None => {
                painter.add(egui::Shape::convex_polygon(
                    outline.clone(),
                    tint,
                    Stroke::NONE,
                ));
            }
        }
        painter.add(egui::Shape::closed_line(
            outline,
            Stroke::new(weight, accent),
        ));
    }
}

/// A vector of the length one, or itself when it has no length.
fn unit_vector(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        a
    }
}

/// One mark of a condition at `at`: a hatch stroke for a wall, a roller, or an arrow for a load.
/// `normal` points out of the body; `tangent` runs along the surface.
#[allow(clippy::too_many_arguments)]
fn mark(
    painter: &egui::Painter,
    frame: &Frame,
    p: &Palette,
    condition: Condition,
    at: V3,
    normal: V3,
    tangent: V3,
    reach: f64,
) {
    let stroke = Stroke::new(1.7, kind_colour(p, condition));
    let (here, _) = frame.screen(at);
    match condition {
        Condition::Free => {}
        Condition::Fixed => {
            let tip = add(add(at, normal, 0.07 * reach), tangent, 0.05 * reach);
            painter.line_segment([here, frame.screen(tip).0], stroke);
        }
        Condition::Roller => {
            let centre = frame.screen(add(at, normal, 0.06 * reach)).0;
            painter.circle(centre, 4.5, for_egui::color(p.surface_sunken), stroke);
        }
        Condition::Pressure(pressure) => {
            let far = frame.screen(add(at, normal, 0.32 * reach)).0;
            if pressure >= 0.0 {
                pv::arrow(painter, far, here, stroke);
            } else {
                pv::arrow(painter, here, far, stroke);
            }
        }
        Condition::Traction(t) => {
            let force = unit_vector(to_view(t));
            if dot(force, force) < 0.5 {
                return;
            }
            let far = frame.screen(add(at, force, 0.32 * reach)).0;
            let back = frame.screen(add(at, force, -0.32 * reach)).0;
            if dot(force, normal) < -0.1 {
                pv::arrow(painter, back, here, stroke);
            } else {
                pv::arrow(painter, here, far, stroke);
            }
        }
    }
}

/// The marks a condition draws on its face: hatching for a wall, rollers, arrows for a load, and
/// what it says at the middle of the face.
fn paint_symbols(painter: &egui::Painter, frame: &Frame, p: &Palette, setup: &Setup) {
    let reach = frame
        .corners
        .iter()
        .flat_map(|a| frame.corners.iter().map(|b| dist(*a, *b)))
        .fold(0.0_f64, f64::max)
        / 2.0;
    for face in FACES {
        let condition = setup.condition(face);
        if condition == Condition::Free || !frame.faces_eye(face) {
            continue;
        }
        let [c0, c1, _, c3] = frame.quad(face);
        let (u, v) = (sub(c1, c0), sub(c3, c0));
        let normal = to_view(face.normal());
        let (nu, nv) = (grid(dot(u, u).sqrt(), reach), grid(dot(v, v).sqrt(), reach));
        for i in 0..nu {
            for j in 0..nv {
                let (s, t) = ((i as f64 + 0.5) / nu as f64, (j as f64 + 0.5) / nv as f64);
                let at = add(add(c0, u, s), v, t);
                mark(
                    painter,
                    frame,
                    p,
                    condition,
                    at,
                    normal,
                    unit_vector(u),
                    reach,
                );
            }
        }
        if let Some(text) = condition_text(condition) {
            let middle = add(add(c0, u, 0.5), v, 0.5);
            view3d::label_box(painter, p, frame.screen(middle).0, text);
        }
    }
}

/// The supports and the loads of a deck: a mark on each held node and an arrow on each node with a
/// force on it, as many as read on the screen.
fn paint_deck_marks(
    painter: &egui::Painter,
    frame: &Frame,
    p: &Palette,
    solved: &Solved,
    factor: f64,
) {
    let Some(imported) = &solved.setup.imported else {
        return;
    };
    let model = &imported.model;
    let [sx, sy, sz] = solved.setup.size;
    let reach = (sx * sx + sy * sy + sz * sz).sqrt() / 2.0;
    let at = |n: usize| to_view(solved.moved(n, factor));
    let held = kind_colour(p, Condition::Fixed);
    for n in mesh::held_nodes(model, mesh::MAX_MARKS) {
        let here = frame.screen(at(n)).0;
        painter.rect_filled(
            egui::Rect::from_center_size(here, Vec2::splat(5.0)),
            1.0,
            held,
        );
    }
    let stroke = Stroke::new(1.7, kind_colour(p, Condition::Traction([0.0; 3])));
    for (n, force) in mesh::loaded_nodes(model, mesh::MAX_MARKS / 5) {
        let direction = unit_vector(to_view(force));
        if dot(direction, direction) < 0.5 {
            continue;
        }
        let tail = at(n);
        let head = frame.screen(add(tail, direction, 0.18 * reach)).0;
        pv::arrow(painter, frame.screen(tail).0, head, stroke);
    }
}

/// The same marks on a drawn piece, spread over the triangles of each patch that can be seen, and
/// what each says at the middle of the part of the patch that is on show.
fn paint_piece_symbols(
    painter: &egui::Painter,
    frame: &Frame,
    p: &Palette,
    solved: &Solved,
    factor: f64,
) {
    let [sx, sy, sz] = solved.setup.size;
    let reach = (sx * sx + sy * sy + sz * sz).sqrt() / 2.0;
    for patch in 0..solved.setup.patch_count() {
        let condition = solved.setup.patch_condition(patch);
        if condition == Condition::Free {
            continue;
        }
        let seen: Vec<&Skin> = solved
            .skin
            .iter()
            .filter(|s| s.patch == patch && frame.sees(s))
            .collect();
        if seen.is_empty() {
            continue;
        }
        // About thirty marks on a patch, however finely it is cut.
        let step = (seen.len() / 30).max(1);
        let mut middle = [0.0; 3];
        for s in &seen {
            let corner =
                |k: usize| to_view(solved.moved(s.nodes.get(k).copied().unwrap_or(0), factor));
            let (a, b, c) = (corner(0), corner(1), corner(2));
            let centre = [
                (a[0] + b[0] + c[0]) / 3.0,
                (a[1] + b[1] + c[1]) / 3.0,
                (a[2] + b[2] + c[2]) / 3.0,
            ];
            middle = add(middle, centre, 1.0 / seen.len() as f64);
            if (s.nodes.first().copied().unwrap_or(0)) % step == 0 {
                mark(
                    painter,
                    frame,
                    p,
                    condition,
                    centre,
                    to_view(s.normal),
                    unit_vector(sub(b, a)),
                    reach,
                );
            }
        }
        if let Some(text) = condition_text(condition) {
            view3d::label_box(painter, p, frame.screen(middle).0, text);
        }
    }
}

fn dist(a: V3, b: V3) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

/// How many marks fit along a side `length` long on a block `reach` across.
fn grid(length: f64, reach: f64) -> usize {
    if reach <= 0.0 || !length.is_finite() {
        return 1;
    }
    ((length / reach * 3.0).round() as usize).clamp(1, 6)
}

/// The value of a field under the pointer, read off the triangle it is in.
fn value_at(drawn: &[Drawn], solved: &Solved, field: Field, pos: Pos2) -> Option<f64> {
    let values = solved.field(field);
    for tri in drawn.iter().rev() {
        let [a, b, c] = tri.points;
        let det = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        if det.abs() < 1e-9 {
            continue;
        }
        let l1 = ((pos.x - a.x) * (c.y - a.y) - (c.x - a.x) * (pos.y - a.y)) / det;
        let l2 = ((b.x - a.x) * (pos.y - a.y) - (pos.x - a.x) * (b.y - a.y)) / det;
        let l0 = 1.0 - l1 - l2;
        if l0 >= -1e-4 && l1 >= -1e-4 && l2 >= -1e-4 {
            let v = |k: usize| values.get(*tri.nodes.get(k)?).copied();
            return Some(f64::from(l0) * v(0)? + f64::from(l1) * v(1)? + f64::from(l2) * v(2)?);
        }
    }
    None
}

/// A ring and a tag where the field on show is at its largest, among the nodes that can be seen.
#[allow(clippy::too_many_arguments)]
fn peak(
    painter: &egui::Painter,
    frame: &Frame,
    drawn: &[Drawn],
    solved: &Solved,
    field: Field,
    share: f64,
    factor: f64,
    p: &Palette,
) {
    let values = solved.field(field);
    let Some((node, v)) = drawn
        .iter()
        .flat_map(|t| t.nodes)
        .filter_map(|n| Some((n, *values.get(n)?)))
        .filter(|(_, v)| v.is_finite())
        .max_by(|a, b| a.1.total_cmp(&b.1))
    else {
        return;
    };
    let pos = frame.screen(to_view(solved.moved(node, factor))).0;
    let ink = for_egui::color(p.text_primary);
    painter.circle_stroke(
        pos,
        7.0,
        Stroke::new(3.0, for_egui::color(p.surface_sunken)),
    );
    painter.circle_stroke(pos, 7.0, Stroke::new(1.6, ink));
    let galley = painter.layout_no_wrap(
        format!("max {} {}", sig(show(field, v * share)), unit(field)),
        egui::FontId::monospace(font_size::SMALL),
        ink,
    );
    let rect = egui::Align2::LEFT_BOTTOM.anchor_size(
        pos + Vec2::new(11.0, -9.0),
        galley.size() + Vec2::new(12.0, 6.0),
    );
    painter.rect_filled(rect, 8.0, for_egui::color(p.surface_panel));
    painter.galley(rect.min + Vec2::new(6.0, 3.0), galley, ink);
}

/// The colour scale in the corner with its range and the name of the field.
fn legend(painter: &egui::Painter, rect: egui::Rect, solved: &Solved, state: &Solids, p: &Palette) {
    let field = state.field;
    let (lo, hi) = solved.range(field);
    let u = unit(field);
    pv::legend(
        painter,
        rect,
        (
            &format!("{} {u}", sig(show(field, lo))),
            &format!("{} {u}", sig(show(field, hi))),
        ),
        p,
    );
    let title = if state.deformed {
        format!(
            "{} · {} ×{}",
            tr(field.title()),
            tr("deformation"),
            sig(state.scale(solved))
        )
    } else {
        tr(field.title()).to_owned()
    };
    painter.text(
        Pos2::new(rect.left() + 16.0, rect.bottom() - 62.0),
        egui::Align2::LEFT_TOP,
        title,
        egui::FontId::proportional(font_size::SMALL),
        for_egui::color(p.text_primary),
    );
}

/// A word in the corner on what the solver is doing, or why it refused.
fn status(painter: &egui::Painter, rect: egui::Rect, state: &Solids, p: &Palette) {
    let (text, colour) = match &state.outcome {
        Outcome::Failed(why) => (
            crate::engine_es::message(why),
            for_egui::color(p.status_danger_fg),
        ),
        Outcome::Solving | Outcome::Idle if state.solving() => {
            (tr("Solving…").to_owned(), for_egui::color(p.text_secondary))
        }
        _ if state.setup.imported.is_some() => (
            tr("Supports and loads are the deck's. Drag to turn, Shift-drag to slide, scroll to zoom.")
                .to_owned(),
            for_egui::color(p.text_tertiary),
        ),
        _ => (
            tr("Pick a surface to hold it or load it. Drag to turn, Shift-drag to slide, scroll to zoom.")
                .to_owned(),
            for_egui::color(p.text_tertiary),
        ),
    };
    // The camera buttons sit on the right of the same line, so the note wraps before them.
    let galley = painter.layout(
        text,
        egui::FontId::proportional(font_size::SMALL),
        colour,
        (rect.width() - 340.0).max(120.0),
    );
    painter.galley(rect.left_top() + Vec2::new(16.0, 14.0), galley, colour);
}

/// The shared player, over the load from nothing to the whole of it.
fn load_bar(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    ui.add_space(space::SM);
    let label = format!("{} {} %", tr("Load"), (state.load_share() * 100.0).round());
    crate::player::bar(ui, &look.palette, &mut state.player, RAMP, &label);
}

// --- the panels ------------------------------------------------------------------------------

fn side_panel(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    if state.setup.imported.is_some() {
        model_panel(ui, look, state);
        ui.add_space(space::MD);
        analysis_panel(ui, look, state);
        ui.add_space(space::MD);
        results_panel(ui, look, state);
        return;
    }
    block_panel(ui, look, state);
    ui.add_space(space::MD);
    material_panel(ui, look, state);
    ui.add_space(space::MD);
    faces_panel(ui, look, state);
    ui.add_space(space::MD);
    analysis_panel(ui, look, state);
    ui.add_space(space::MD);
    results_panel(ui, look, state);
}

fn block_panel(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    let piece = state.setup.piece.is_some();
    super::module_bar::section(
        ui,
        look,
        "solids-block",
        if piece { tr("Piece") } else { tr("Block") },
        |ui| {
            let mut start = None;
            let mut block = false;
            eng::properties(ui, "solids-shape", |ui| {
                eng::property(ui, look, tr("Shape"), |ui| {
                    let shown = if piece {
                        tr("Drawn outline")
                    } else {
                        tr("Block")
                    };
                    egui::ComboBox::from_id_salt("vortia_solids_shape")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(!piece, tr("Block")).clicked() {
                                block = true;
                            }
                            ui.separator();
                            ui.label(egui::RichText::new(tr("Draw your own from")).weak());
                            for s in Start::ALL {
                                if ui.selectable_label(false, tr(s.title())).clicked() {
                                    start = Some(s);
                                }
                            }
                        });
                });
            });
            if block && piece {
                state.use_block();
            }
            if let Some(start) = start {
                state.draw_own(start);
            }
            if let Some(draft) = state.draft.as_mut() {
                drawn_view::shape_editor(ui, look, "solids-piece", draft);
                ui.add_space(space::XS);
            }
            deck_row(ui, look, state);
            eng::properties(ui, "solids-block", |ui| match state.setup.piece.as_mut() {
                Some(piece) => {
                    eng::property(ui, look, tr("Depth"), |ui| {
                        pv::number(ui, &mut piece.depth, 0.005, " m");
                    });
                    let [w, h, _] = state.setup.size;
                    eng::property(ui, look, tr("Size"), |ui| {
                        eng::value(ui, look, &format!("{} × {} m", sig(w), sig(h)));
                    });
                }
                None => {
                    for (axis, name) in ["Length x", "Length y", "Height z"].into_iter().enumerate()
                    {
                        eng::property(ui, look, tr(name), |ui| {
                            if let Some(side) = state.setup.size.get_mut(axis) {
                                pv::number(ui, side, 0.005, " m");
                            }
                        });
                    }
                }
            });
        },
    );
}

/// The box that opens a deck, and what came of the last try.
fn deck_row(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    let p = &look.palette;
    ui.add_space(space::XS);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.deck_path)
                .hint_text(tr("An Abaqus or CalculiX .inp deck"))
                .desired_width((ui.available_width() - 70.0).max(80.0)),
        );
        if ui.button(tr("Open")).clicked() {
            let path = std::path::PathBuf::from(state.deck_path.trim());
            state.deck_notice = state.open_deck(&path).err();
        }
    });
    if let Some(notice) = &state.deck_notice {
        ui.add(
            egui::Label::new(
                RichText::new(crate::engine_es::message(notice))
                    .color(for_egui::color(p.status_danger_fg)),
            )
            .wrap(),
        );
    }
    ui.add_space(space::XS);
}

/// What the page knows of a model read from a deck: its name, what it is made of, what the reader
/// had to say, and the way back to the block.
fn model_panel(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    let p = &look.palette;
    let Some(imported) = state.setup.imported.clone() else {
        return;
    };
    let mut back = false;
    let mut units = imported.units;
    super::module_bar::section(ui, look, "solids-model", tr("Model"), |ui| {
        deck_row(ui, look, state);
        let model = &imported.model;
        eng::properties(ui, "solids-model", |ui| {
            eng::property(ui, look, tr("File"), |ui| {
                eng::value(ui, look, &imported.name);
            });
            eng::property(ui, look, tr("Units of the deck"), |ui| {
                egui::ComboBox::from_id_salt("vortia_solids_deck_units")
                    .selected_text(imported.units.title())
                    .show_ui(ui, |ui| {
                        for u in mesh::Units::ALL {
                            if ui
                                .selectable_label(imported.units == u, u.title())
                                .clicked()
                            {
                                units = u;
                            }
                        }
                    });
            });
            eng::property(ui, look, tr("Nodes"), |ui| {
                eng::value(ui, look, &model.nodes.len().to_string());
            });
            for (kind, n) in imported.counts() {
                eng::property(ui, look, tr(mesh::kind_title(kind)), |ui| {
                    eng::value(ui, look, &n.to_string());
                });
            }
            eng::property(ui, look, tr("Held displacements"), |ui| {
                eng::value(ui, look, &model.fixed.len().to_string());
            });
            eng::property(ui, look, tr("Forces on nodes"), |ui| {
                eng::value(ui, look, &model.forces.len().to_string());
            });
            eng::property(ui, look, tr("Pressures on faces"), |ui| {
                eng::value(ui, look, &model.pressures.len().to_string());
            });
        });
        ui.add_space(space::XS);
        ui.add(
            egui::Label::new(
                RichText::new(tr(
                    "Supports, loads and materials come from the deck and are not edited here.",
                ))
                .size(font_size::SMALL)
                .color(for_egui::color(p.text_secondary)),
            )
            .wrap(),
        );
        for note in &imported.notes {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::engine_es::message(note))
                        .size(font_size::SMALL)
                        .color(for_egui::color(p.text_tertiary)),
                )
                .wrap(),
            );
        }
        ui.add_space(space::SM);
        if ui.button(tr("Back to the block")).clicked() {
            back = true;
        }
    });
    if back {
        state.use_block();
    } else {
        state.set_deck_units(units);
    }
}

fn material_panel(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    let s = &mut state.setup;
    pv::material_section(
        ui,
        look,
        "solids-material",
        &mut s.material,
        &mut s.custom,
        &mut s.custom_yield,
    );
}

/// What patch `i` is called on the page: a face of the block, an end of the piece, or the name
/// the person gave a line of its outline.
fn patch_label(setup: &Setup, i: usize) -> String {
    match setup.patch_name(i) {
        None => FACES
            .get(i)
            .map_or_else(String::new, |f| tr(face_title(*f)).to_owned()),
        Some(vortia_fem::prism::BOTTOM) => tr("Bottom end (z = 0)").to_owned(),
        Some(vortia_fem::prism::TOP) => tr("Top end (z = depth)").to_owned(),
        Some(name) => name.to_owned(),
    }
}

fn faces_panel(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    let p = &look.palette;
    let piece = state.setup.piece.is_some();
    let title = if piece { tr("Surfaces") } else { tr("Faces") };
    super::module_bar::section(ui, look, "solids-faces", title, |ui| {
        for index in 0..state.setup.patch_count() {
            let condition = state.setup.patch_condition(index);
            let picked = state.selected == Some(index);
            let detail =
                condition_text(condition).unwrap_or_else(|| tr(Kind::Free.title()).to_owned());
            let label = patch_label(&state.setup, index);
            let row = ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot.center(), 4.5, kind_colour(p, condition));
                let clicked = ui.selectable_label(picked, label).clicked();
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(detail)
                            .monospace()
                            .size(font_size::SMALL)
                            .color(for_egui::color(p.text_secondary)),
                    );
                });
                clicked
            });
            if row.inner {
                state.selected = Some(index);
            }
        }
        ui.add_space(space::SM);
        match state.selected.filter(|i| *i < state.setup.patch_count()) {
            Some(index) => condition_editor(ui, look, state, index),
            None => {
                let hint = if piece {
                    "Pick a surface here or on the drawing to hold it or load it."
                } else {
                    "Pick a face here or on the drawing to hold it or load it."
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(tr(hint)).color(for_egui::color(p.text_secondary)),
                    )
                    .wrap(),
                );
            }
        }
    });
}

fn condition_editor(ui: &mut egui::Ui, look: &Look, state: &mut Solids, index: usize) {
    let current = state.setup.patch_condition(index);
    let normal = state.setup.patch_normal(index);
    let mut next = current;
    eng::properties(ui, "solids-condition", |ui| {
        eng::property(ui, look, tr("Condition"), |ui| {
            egui::ComboBox::from_id_salt("vortia_solids_condition")
                .selected_text(tr(Kind::of(current).title()))
                .show_ui(ui, |ui| {
                    for kind in Kind::ALL {
                        if ui
                            .selectable_label(Kind::of(current) == kind, tr(kind.title()))
                            .clicked()
                        {
                            next = kind.convert(current, normal);
                        }
                    }
                });
        });
        match &mut next {
            Condition::Pressure(pressure) => {
                eng::property(ui, look, tr("Pressure"), |ui| {
                    pv::scaled(ui, pressure, MPA, 0.5, " MPa");
                });
            }
            Condition::Traction(t) => {
                for (component, name) in t.iter_mut().zip([
                    "Force per area in x",
                    "Force per area in y",
                    "Force per area in z",
                ]) {
                    eng::property(ui, look, tr(name), |ui| {
                        pv::scaled(ui, component, MPA, 0.5, " MPa");
                    });
                }
            }
            _ => {}
        }
    });
    state.setup.set_patch_condition(index, next);
}

fn analysis_panel(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    super::module_bar::section(ui, look, "solids-analysis", tr("Analysis"), |ui| {
        let own_mesh = state.setup.imported.is_some();
        eng::properties(ui, "solids-analysis", |ui| {
            if !own_mesh {
                pv::mesh_property(ui, look, "solids-analysis", &mut state.setup.fineness);
                eng::property(ui, look, tr("Elements"), |ui| {
                    ui.checkbox(&mut state.setup.quadratic, tr("Quadratic"));
                });
            }
            eng::property(ui, look, tr("Show"), |ui| {
                egui::ComboBox::from_id_salt("vortia_solids_field")
                    .selected_text(tr(state.field.title()))
                    .show_ui(ui, |ui| {
                        for f in Field::ALL {
                            if ui
                                .selectable_label(state.field == f, tr(f.title()))
                                .clicked()
                            {
                                state.field = f;
                            }
                        }
                    });
            });
        });
        ui.add_space(space::XS);
        if !own_mesh {
            ui.checkbox(&mut state.setup.gravity, tr("Self weight"));
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut state.deformed, tr("Deformed shape"));
            ui.checkbox(&mut state.show_mesh, tr("Show mesh"));
        });
        if state.deformed {
            let current = state.shown().map(|solved| state.scale(solved));
            pv::magnification_row(ui, look, &mut state.magnification, current);
        }
    });
}

fn results_panel(ui: &mut egui::Ui, look: &Look, state: &mut Solids) {
    let p = &look.palette;
    super::module_bar::section(ui, look, "solids-results", tr("Results"), |ui| {
        if let Outcome::Failed(why) = &state.outcome {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::engine_es::message(why))
                        .color(for_egui::color(p.status_danger_fg)),
                )
                .wrap(),
            );
            if state.shown().is_none() {
                return;
            }
            ui.add_space(space::SM);
        }
        let Some(solved) = state.shown().cloned() else {
            ui.label(RichText::new(tr("Solving…")).color(for_egui::color(p.text_secondary)));
            return;
        };
        let sol = &solved.solution;
        eng::properties(ui, "solids-results", |ui| {
            eng::property(ui, look, tr("Largest von Mises"), |ui| {
                eng::value(ui, look, &mpa(sol.max_von_mises));
            });
            eng::property(ui, look, tr("Safety factor"), |ui| {
                pv::safety_value(ui, look, solved.safety());
            });
            eng::property(ui, look, tr("Largest tension σ1"), |ui| {
                eng::value(ui, look, &mpa(solved.max_tension));
            });
            eng::property(ui, look, tr("Largest compression σ3"), |ui| {
                eng::value(ui, look, &mpa(solved.max_compression));
            });
            eng::property(ui, look, tr("Largest displacement"), |ui| {
                eng::value(ui, look, &format!("{} mm", sig(sol.max_displacement * 1e3)));
            });
            eng::property(ui, look, tr("Volume"), |ui| {
                eng::value(ui, look, &format!("{} m³", sig(sol.volume)));
            });
            eng::property(ui, look, tr("Mass"), |ui| {
                eng::value(ui, look, &format!("{} kg", sig(solved.mass())));
            });
            match &solved.setup.imported {
                Some(imported) => eng::property(ui, look, tr("Elements"), |ui| {
                    eng::value(ui, look, &imported.model.elements.len().to_string());
                }),
                None => eng::property(ui, look, tr("Tetrahedra"), |ui| {
                    eng::value(ui, look, &sol.tets.len().to_string());
                }),
            }
            eng::property(ui, look, tr("Nodes"), |ui| {
                eng::value(ui, look, &sol.nodes.len().to_string());
            });
            eng::property(ui, look, tr("Iterations"), |ui| {
                eng::value(ui, look, &sol.iterations.to_string());
            });
        });
        ui.add_space(space::SM);
        ui.label(
            RichText::new(tr("Forces"))
                .size(font_size::SMALL)
                .color(for_egui::color(p.text_tertiary)),
        );
        let components = |f: [f64; 3]| {
            format!(
                "x {} · y {} · z {}",
                newtons(f[0]),
                newtons(f[1]),
                newtons(f[2])
            )
        };
        egui::Grid::new("vortia_solids_forces")
            .num_columns(2)
            .spacing([20.0, 2.0])
            .show(ui, |ui| {
                ui.label(tr("Applied"));
                ui.monospace(components(sol.applied));
                ui.end_row();
                ui.label(tr("Reactions"));
                ui.monospace(components(sol.reactions));
                ui.end_row();
                let off = [
                    sol.applied[0] + sol.reactions[0],
                    sol.applied[1] + sol.reactions[1],
                    sol.applied[2] + sol.reactions[2],
                ];
                ui.label(RichText::new(tr("Imbalance")).color(for_egui::color(p.text_secondary)));
                ui.monospace(format!(
                    "{:.1e} N",
                    (off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt()
                ));
                ui.end_row();
            });
    });
}
