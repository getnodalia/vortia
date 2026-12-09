// SPDX-License-Identifier: GPL-3.0-or-later
//! What the pages about a plate (heat, stress) draw and read the same way: the plate on the
//! canvas, its four sides and its hole, picking a line, dragging the hole, the colour scale and the
//! tag under the pointer. A page adds what is its own: its conditions and its field.

use crate::heat::{Fineness, Hole};
use crate::i18n::tr;
use crate::stress::MATERIALS;
use eframe::egui::{self, Align2, Color32, Pos2, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui};
use vortia_fem::ElasticMaterial as Material;

/// Empty margin around the plate, in points.
const MARGIN_X: f32 = 120.0;
const MARGIN_Y: f32 = 60.0;
/// A megapascal in pascals.
pub(super) const MPA: f64 = 1e6;
/// How near the pointer has to be to a line to pick it, in points.
const REACH: f32 = 10.0;
/// The index of the hole among the lines: after the four sides.
pub(super) const HOLE_LINE: usize = 4;

/// Plate coordinates (metres, y up) to the screen and back.
pub(super) struct View {
    origin: Pos2,
    pub scale: f32,
    /// The plate coordinates of the corner the drawing starts from.
    offset: [f64; 2],
}

impl View {
    pub fn new(rect: egui::Rect, width: f64, height: f64) -> Self {
        Self::over(rect, [0.0, 0.0, width, height])
    }

    /// A view over the box `[x0, y0, x1, y1]`, in metres.
    pub fn over(rect: egui::Rect, bounds: [f64; 4]) -> Self {
        let [x0, y0, x1, y1] = bounds;
        let (width, height) = ((x1 - x0).max(1e-9), (y1 - y0).max(1e-9));
        let avail = Vec2::new(
            (rect.width() - 2.0 * MARGIN_X).max(40.0),
            (rect.height() - 2.0 * MARGIN_Y).max(40.0),
        );
        let scale = (avail.x / width as f32).min(avail.y / height as f32);
        let used = Vec2::new(width as f32 * scale, height as f32 * scale);
        let corner = rect.center() + Vec2::new(-used.x / 2.0, used.y / 2.0);
        Self {
            origin: corner,
            scale,
            offset: [x0, y0],
        }
    }

    pub fn at(&self, q: [f64; 2]) -> Pos2 {
        Pos2::new(
            self.origin.x + (q[0] - self.offset[0]) as f32 * self.scale,
            self.origin.y - (q[1] - self.offset[1]) as f32 * self.scale,
        )
    }

    pub fn world(&self, pos: Pos2) -> [f64; 2] {
        [
            f64::from((pos.x - self.origin.x) / self.scale) + self.offset[0],
            f64::from((self.origin.y - pos.y) / self.scale) + self.offset[1],
        ]
    }
}

/// The geometry of a plate, as far as the drawing is concerned.
#[derive(Clone, Copy)]
pub(super) struct Plate {
    pub width: f64,
    pub height: f64,
    pub hole: Hole,
    pub hole_at: [f64; 2],
    /// The radius of a round hole, or the half side of a square one.
    pub hole_size: f64,
}

/// The plate a page draws: the parametric one, or an outline the person drew.
pub(super) enum Geom {
    Plate(Plate),
    Drawn(super::drawn_view::Drawn),
}

impl Geom {
    /// The view that fits the plate in `rect`.
    pub fn view(&self, rect: egui::Rect) -> View {
        match self {
            Geom::Plate(p) => View::new(rect, p.width, p.height),
            Geom::Drawn(d) => View::over(rect, d.bounds),
        }
    }
}

/// The distance in points from `pos` to the segment `a`–`b`.
fn segment_distance(pos: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 {
        (((pos - a).dot(ab)) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (pos - (a + ab * t)).length()
}

impl Plate {
    pub fn has_hole(&self) -> bool {
        self.hole != Hole::None
    }

    /// The corners of the square hole, in plate coordinates.
    pub fn square_corners(&self) -> [[f64; 2]; 4] {
        let [cx, cy] = self.hole_at;
        let r = self.hole_size;
        [
            [cx - r, cy - r],
            [cx + r, cy - r],
            [cx + r, cy + r],
            [cx - r, cy + r],
        ]
    }

    /// The ends of the plate's sides: bottom, right, top, left.
    pub fn sides(&self) -> [[[f64; 2]; 2]; 4] {
        let (w, h) = (self.width, self.height);
        [
            [[0.0, 0.0], [w, 0.0]],
            [[w, 0.0], [w, h]],
            [[w, h], [0.0, h]],
            [[0.0, h], [0.0, 0.0]],
        ]
    }

    /// Which line is under `pos`, if any.
    pub fn pick(&self, view: &View, pos: Pos2) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        let mut consider = |index: usize, distance: f32| {
            if distance <= REACH && best.is_none_or(|(_, d)| distance < d) {
                best = Some((index, distance));
            }
        };
        for (i, [a, b]) in self.sides().iter().enumerate() {
            consider(i, segment_distance(pos, view.at(*a), view.at(*b)));
        }
        match self.hole {
            Hole::None => {}
            Hole::Round => {
                let centre = view.at(self.hole_at);
                let d = ((pos - centre).length() - self.hole_size as f32 * view.scale).abs();
                consider(HOLE_LINE, d);
            }
            Hole::Square => {
                let c = self.square_corners().map(|q| view.at(q));
                let d = (0..4)
                    .map(|i| {
                        segment_distance(
                            pos,
                            c.get(i).copied().unwrap_or(pos),
                            c.get((i + 1) % 4).copied().unwrap_or(pos),
                        )
                    })
                    .fold(f32::MAX, f32::min);
                consider(HOLE_LINE, d);
            }
        }
        best.map(|(i, _)| i)
    }

    /// Whether `pos` is on the hole or just outside it.
    fn on_hole(&self, view: &View, pos: Pos2) -> bool {
        let centre = view.at(self.hole_at);
        let reach = self.hole_size as f32 * view.scale + REACH;
        match self.hole {
            Hole::None => false,
            Hole::Round => (pos - centre).length() <= reach,
            Hole::Square => (pos.x - centre.x).abs() <= reach && (pos.y - centre.y).abs() <= reach,
        }
    }

    /// The outline of the hole on the screen, closed.
    pub fn hole_ring(&self, view: &View) -> Vec<Pos2> {
        match self.hole {
            Hole::None => Vec::new(),
            Hole::Round => {
                let centre = view.at(self.hole_at);
                let r = self.hole_size as f32 * view.scale;
                (0..96)
                    .map(|i| {
                        let a = std::f32::consts::TAU * i as f32 / 96.0;
                        centre + Vec2::new(a.cos(), -a.sin()) * r
                    })
                    .collect()
            }
            Hole::Square => self.square_corners().iter().map(|q| view.at(*q)).collect(),
        }
    }
}

/// Places along a line, evenly, about `step` points apart, each with the direction pointing out of
/// the body there (into the hole, for the hole): where a page draws its marks.
fn line_samples_of(plate: &Plate, view: &View, index: usize, step: f32) -> Vec<(Pos2, Vec2)> {
    let along = |a: Pos2, b: Pos2, normal: Vec2, out: &mut Vec<(Pos2, Vec2)>| {
        let count = ((b - a).length() / step).floor().max(2.0) as usize;
        for k in 0..count {
            let t = (k as f32 + 0.5) / count as f32;
            out.push((a + (b - a) * t, normal));
        }
    };
    let mut out = Vec::new();
    if let Some([a, b]) = plate.sides().get(index) {
        let normal = [
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, -1.0),
            Vec2::new(-1.0, 0.0),
        ];
        along(
            view.at(*a),
            view.at(*b),
            normal.get(index).copied().unwrap_or(Vec2::ZERO),
            &mut out,
        );
    } else if plate.hole == Hole::Round {
        let centre = view.at(plate.hole_at);
        let r = plate.hole_size as f32 * view.scale;
        let count = (std::f32::consts::TAU * r / step).floor().max(6.0) as usize;
        for k in 0..count {
            let a = std::f32::consts::TAU * (k as f32 + 0.5) / count as f32;
            let radial = Vec2::new(a.cos(), -a.sin());
            out.push((centre + radial * r, -radial));
        }
    } else if plate.hole == Hole::Square {
        let c = plate.square_corners().map(|q| view.at(q));
        let centre = view.at(plate.hole_at);
        for i in 0..4 {
            let (Some(&a), Some(&b)) = (c.get(i), c.get((i + 1) % 4)) else {
                continue;
            };
            let mid = a + (b - a) * 0.5;
            let normal = (centre - mid).normalized();
            along(a, b, normal, &mut out);
        }
    }
    out
}

/// What the pointer does on the drawing: picks a line, and drags the hole. Returns the line the
/// pointer is over.
fn pointer_of(
    ui: &egui::Ui,
    response: &egui::Response,
    view: &View,
    plate: &Plate,
    dragging: &mut bool,
    selected: &mut Option<usize>,
    hole_at: &mut [f64; 2],
) -> Option<usize> {
    let hover = response.hover_pos();
    let hovered_line = hover.and_then(|pos| plate.pick(view, pos));
    if response.drag_started()
        && let Some(pos) = response.interact_pointer_pos()
        && plate.on_hole(view, pos)
    {
        *dragging = true;
        *selected = Some(HOLE_LINE);
    }
    if *dragging {
        if response.dragged() {
            let d = response.drag_delta();
            hole_at[0] += f64::from(d.x / view.scale);
            hole_at[1] -= f64::from(d.y / view.scale);
        }
        if response.drag_stopped() || !response.dragged() && !response.drag_started() {
            *dragging = false;
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if hover.is_some_and(|pos| plate.on_hole(view, pos)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    } else if hovered_line.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        *selected = hovered_line;
    }
    hovered_line
}

/// The plate as a flat panel with its hole cut out: what shows before there is a solution.
fn blank_of(painter: &egui::Painter, view: &View, plate: &Plate, p: &Palette) {
    painter.rect_filled(
        egui::Rect::from_two_pos(view.at([0.0, 0.0]), view.at([plate.width, plate.height])),
        0.0,
        for_egui::color(p.surface_panel),
    );
    paint_hole_of(painter, view, plate, p);
}

/// The hole is cut out of the colours: it takes the colour of the drawing's ground.
fn paint_hole_of(painter: &egui::Painter, view: &View, plate: &Plate, p: &Palette) {
    let ground = for_egui::color(p.surface_sunken);
    match plate.hole {
        Hole::None => {}
        Hole::Round => {
            painter.circle_filled(
                view.at(plate.hole_at),
                plate.hole_size as f32 * view.scale,
                ground,
            );
        }
        Hole::Square => {
            painter.add(egui::Shape::convex_polygon(
                plate.hole_ring(view),
                ground,
                Stroke::NONE,
            ));
        }
    }
}

/// The sides and the hole, each in the colour `colour` gives its line (none: not drawn).
fn outlines_of(
    painter: &egui::Painter,
    view: &View,
    plate: &Plate,
    p: &Palette,
    selected: Option<usize>,
    hovered: Option<usize>,
    colour: impl Fn(usize) -> Option<Color32>,
) {
    let halo = for_egui::color(p.surface_sunken);
    let draw = |points: Vec<Pos2>, index: usize, closed: bool| {
        let Some(colour) = colour(index) else {
            return;
        };
        let live = selected == Some(index) || hovered == Some(index);
        let width = if selected == Some(index) {
            5.0
        } else if live {
            4.0
        } else {
            3.0
        };
        let (back, front) = if closed {
            (
                egui::Shape::closed_line(points.clone(), Stroke::new(width + 4.0, halo)),
                egui::Shape::closed_line(points, Stroke::new(width, colour)),
            )
        } else {
            (
                egui::Shape::line(points.clone(), Stroke::new(width + 4.0, halo)),
                egui::Shape::line(points, Stroke::new(width, colour)),
            )
        };
        painter.add(back);
        painter.add(front);
    };
    for (i, [a, b]) in plate.sides().iter().enumerate() {
        draw(vec![view.at(*a), view.at(*b)], i, false);
    }
    if plate.has_hole() {
        draw(plate.hole_ring(view), HOLE_LINE, true);
    }
}

/// A short text beside each side, and one in the middle of the hole.
fn badges_of(
    painter: &egui::Painter,
    view: &View,
    plate: &Plate,
    p: &Palette,
    text: impl Fn(usize) -> Option<(String, Color32)>,
) {
    let font = egui::FontId::proportional(font_size::SMALL);
    let outward = [
        Vec2::new(0.0, 16.0),
        Vec2::new(16.0, 0.0),
        Vec2::new(0.0, -16.0),
        Vec2::new(-16.0, 0.0),
    ];
    let anchor = [
        Align2::CENTER_TOP,
        Align2::LEFT_CENTER,
        Align2::CENTER_BOTTOM,
        Align2::RIGHT_CENTER,
    ];
    for (i, ([a, b], (push, align))) in plate
        .sides()
        .iter()
        .zip(outward.iter().zip(anchor))
        .enumerate()
    {
        let Some((words, colour)) = text(i) else {
            continue;
        };
        let mid = view.at([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
        badge(painter, mid + *push, align, &words, &font, colour, p);
    }
    if plate.has_hole()
        && let Some((words, colour)) = text(HOLE_LINE)
    {
        painter.text(
            view.at(plate.hole_at),
            Align2::CENTER_CENTER,
            words,
            font,
            colour,
        );
    }
}

fn badge(
    painter: &egui::Painter,
    at: Pos2,
    align: Align2,
    text: &str,
    font: &egui::FontId,
    colour: Color32,
    p: &Palette,
) {
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), colour);
    let rect = align.anchor_size(at, galley.size() + Vec2::new(12.0, 6.0));
    painter.rect_filled(rect, 8.0, for_egui::color(p.surface_panel));
    painter.galley(rect.min + Vec2::new(6.0, 3.0), galley, colour);
}

/// Places along a line about `step` points apart, each with the direction pointing out of the
/// body there: where a page draws its marks.
pub(super) fn line_samples(geom: &Geom, view: &View, index: usize, step: f32) -> Vec<(Pos2, Vec2)> {
    match geom {
        Geom::Plate(plate) => line_samples_of(plate, view, index, step),
        Geom::Drawn(d) => d.samples(view, index, step),
    }
}

/// What the pointer does on the drawing: picks a line, and drags the hole of a parametric plate.
/// Returns the line the pointer is over.
pub(super) fn pointer(
    ui: &egui::Ui,
    response: &egui::Response,
    view: &View,
    geom: &Geom,
    dragging: &mut bool,
    selected: &mut Option<usize>,
    hole_at: &mut [f64; 2],
) -> Option<usize> {
    match geom {
        Geom::Plate(plate) => pointer_of(ui, response, view, plate, dragging, selected, hole_at),
        Geom::Drawn(d) => {
            *dragging = false;
            let hovered = response.hover_pos().and_then(|pos| d.pick(view, pos));
            if hovered.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                *selected = hovered;
            }
            hovered
        }
    }
}

/// The plate as a flat panel with its hole cut out: what shows before there is a solution.
pub(super) fn blank(painter: &egui::Painter, view: &View, geom: &Geom, p: &Palette) {
    match geom {
        Geom::Plate(plate) => blank_of(painter, view, plate, p),
        Geom::Drawn(d) => d.blank(painter, view, p),
    }
}

/// The hole is cut out of the colours: it takes the colour of the drawing's ground.
pub(super) fn paint_hole(painter: &egui::Painter, view: &View, geom: &Geom, p: &Palette) {
    if let Geom::Plate(plate) = geom {
        paint_hole_of(painter, view, plate, p);
    }
}

/// The lines of the plate, each in the colour `colour` gives it (none: not drawn).
pub(super) fn outlines(
    painter: &egui::Painter,
    view: &View,
    geom: &Geom,
    p: &Palette,
    selected: Option<usize>,
    hovered: Option<usize>,
    colour: impl Fn(usize) -> Option<Color32>,
) {
    match geom {
        Geom::Plate(plate) => outlines_of(painter, view, plate, p, selected, hovered, colour),
        Geom::Drawn(d) => d.outlines(painter, view, p, selected, hovered, colour),
    }
}

/// A short text beside each line that has one.
pub(super) fn badges(
    painter: &egui::Painter,
    view: &View,
    geom: &Geom,
    p: &Palette,
    text: impl Fn(usize) -> Option<(String, Color32)>,
) {
    match geom {
        Geom::Plate(plate) => badges_of(painter, view, plate, p, text),
        Geom::Drawn(d) => d.badges(painter, view, p, text),
    }
}

/// An arrow from `tail` to `head`.
pub(super) fn arrow(painter: &egui::Painter, tail: Pos2, head: Pos2, stroke: Stroke) {
    painter.line_segment([tail, head], stroke);
    let d = head - tail;
    if d.length() < 1.0 {
        return;
    }
    let u = d / d.length();
    let n = Vec2::new(-u.y, u.x);
    for side in [1.0, -1.0] {
        painter.line_segment([head, head - u * 5.0 + n * 3.0 * side], stroke);
    }
}

/// The mesh's triangles as thin lines.
pub(super) fn mesh_lines(painter: &egui::Painter, points: &[Pos2], triangles: &[[usize; 3]]) {
    if triangles.len() > 30_000 {
        return;
    }
    let stroke = Stroke::new(0.6, Color32::from_black_alpha(70));
    for tri in triangles {
        let corner = |i: usize| tri.get(i).and_then(|&v| points.get(v)).copied();
        if let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) {
            painter.add(egui::Shape::closed_line(vec![a, b, c], stroke));
        }
    }
}

/// A mesh painted with a colour at each point, smooth between them.
pub(super) fn colour_mesh(
    painter: &egui::Painter,
    points: &[Pos2],
    colours: impl Iterator<Item = Color32>,
    triangles: &[[usize; 3]],
) {
    let mut mesh = egui::Mesh::default();
    for (at, colour) in points.iter().zip(colours) {
        mesh.colored_vertex(*at, colour);
    }
    for tri in triangles {
        let [a, b, c] = *tri;
        mesh.add_triangle(a as u32, b as u32, c as u32);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The colour scale in the corner, with the range it spans and its unit.
pub(super) fn legend(painter: &egui::Painter, rect: egui::Rect, labels: (&str, &str), p: &Palette) {
    let width = 190.0_f32.min(rect.width() - 28.0);
    let bar = egui::Rect::from_min_size(
        Pos2::new(rect.left() + 16.0, rect.bottom() - 40.0),
        Vec2::new(width, 10.0),
    );
    let mut mesh = egui::Mesh::default();
    const STEPS: u32 = 24;
    for step in 0..=STEPS {
        let t = step as f32 / STEPS as f32;
        let x = bar.left() + bar.width() * t;
        let [r, g, b] = crate::fieldview::scale(t);
        let colour = Color32::from_rgb(r, g, b);
        mesh.colored_vertex(Pos2::new(x, bar.top()), colour);
        mesh.colored_vertex(Pos2::new(x, bar.bottom()), colour);
    }
    for step in 0..STEPS {
        let i = step * 2;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
    let font = egui::FontId::monospace(font_size::SMALL);
    let colour = for_egui::color(p.text_secondary);
    painter.text(
        bar.left_bottom() + Vec2::new(0.0, 3.0),
        Align2::LEFT_TOP,
        labels.0,
        font.clone(),
        colour,
    );
    painter.text(
        bar.right_bottom() + Vec2::new(0.0, 3.0),
        Align2::RIGHT_TOP,
        labels.1,
        font,
        colour,
    );
}

/// The reading under the pointer: a ring on the spot and a tag beside it.
pub(super) fn probe_tag(painter: &egui::Painter, pos: Pos2, text: String, p: &Palette) {
    painter.circle_stroke(pos, 4.0, Stroke::new(1.5, for_egui::color(p.text_inverse)));
    let font = egui::FontId::monospace(font_size::SMALL);
    let galley = painter.layout_no_wrap(text, font, for_egui::color(p.text_primary));
    let rect = Align2::LEFT_BOTTOM.anchor_size(
        pos + Vec2::new(10.0, -8.0),
        galley.size() + Vec2::new(12.0, 6.0),
    );
    painter.rect_filled(rect, 8.0, for_egui::color(p.surface_panel));
    painter.galley(
        rect.min + Vec2::new(6.0, 3.0),
        galley,
        for_egui::color(p.text_primary),
    );
}

/// A word in the corner, in a colour.
pub(super) fn corner_note(
    painter: &egui::Painter,
    rect: egui::Rect,
    text: String,
    colour: Color32,
) {
    painter.text(
        rect.left_top() + Vec2::new(16.0, 14.0),
        Align2::LEFT_TOP,
        text,
        egui::FontId::proportional(font_size::SMALL),
        colour,
    );
}

/// The title of a line by the name it carries: the sides and the hole have words of their own,
/// a line the person named shows the name as typed.
pub(super) fn label(name: &str) -> String {
    match name {
        "bottom" => tr("Bottom side").to_owned(),
        "right" => tr("Right side").to_owned(),
        "top" => tr("Top side").to_owned(),
        "left" => tr("Left side").to_owned(),
        "hole" => tr("Hole").to_owned(),
        other => other.to_owned(),
    }
}

// --- the parts of the side panel the plate pages share ----------------------------------------

/// A number field: true when the person changed it.
pub(super) fn number(ui: &mut egui::Ui, value: &mut f64, speed: f64, suffix: &str) -> bool {
    ui.add(
        egui::DragValue::new(value)
            .speed(speed)
            .max_decimals(3)
            .suffix(suffix),
    )
    .changed()
}

/// A number the person reads in one unit and the page keeps in another: `unit` of the shown unit
/// make one of the kept one (1e6 for MPa kept as Pa).
pub(super) fn scaled(
    ui: &mut egui::Ui,
    value: &mut f64,
    unit: f64,
    speed: f64,
    suffix: &str,
) -> bool {
    let mut shown = *value / unit;
    let changed = number(ui, &mut shown, speed, suffix);
    if changed {
        *value = shown * unit;
    }
    changed
}

/// The size, the depth and the hole of the plate, as the fields of whatever page owns them.
pub(super) struct Shape<'a> {
    /// What the person picked in the Shape row, for the page to act on.
    pub choice: &'a mut Option<super::drawn_view::ShapeChoice>,
    pub width: &'a mut f64,
    pub height: &'a mut f64,
    pub depth: &'a mut f64,
    pub hole: &'a mut Hole,
    pub hole_at: &'a mut [f64; 2],
    pub hole_size: &'a mut f64,
}

/// The foldable Plate panel.
pub(super) fn plate_section(ui: &mut egui::Ui, look: &Look, key: &'static str, shape: Shape) {
    super::module_bar::section(ui, look, key, tr("Plate"), |ui| {
        *shape.choice = super::drawn_view::shape_choice(ui, look, key, false);
        eng::properties(ui, key, |ui| {
            eng::property(ui, look, tr("Width"), |ui| {
                number(ui, shape.width, 0.005, " m");
            });
            eng::property(ui, look, tr("Height"), |ui| {
                number(ui, shape.height, 0.005, " m");
            });
            eng::property(ui, look, tr("Depth"), |ui| {
                number(ui, shape.depth, 0.002, " m");
            });
            eng::property(ui, look, tr("Hole"), |ui| {
                egui::ComboBox::from_id_salt((key, "hole"))
                    .selected_text(tr(shape.hole.title()))
                    .show_ui(ui, |ui| {
                        for hole in Hole::ALL {
                            if ui
                                .selectable_label(*shape.hole == hole, tr(hole.title()))
                                .clicked()
                            {
                                *shape.hole = hole;
                            }
                        }
                    });
            });
            if *shape.hole != Hole::None {
                let name = if *shape.hole == Hole::Round {
                    tr("Radius")
                } else {
                    tr("Half side")
                };
                eng::property(ui, look, name, |ui| {
                    number(ui, shape.hole_size, 0.002, " m");
                });
                eng::property(ui, look, "x", |ui| {
                    number(ui, &mut shape.hole_at[0], 0.005, " m");
                });
                eng::property(ui, look, "y", |ui| {
                    number(ui, &mut shape.hole_at[1], 0.005, " m");
                });
            }
        });
    });
}

/// A number with three significant figures.
pub(super) fn sig(v: f64) -> String {
    let a = v.abs();
    if a < 1e-12 {
        return "0".to_owned();
    }
    let decimals = if a >= 100.0 {
        0
    } else if a >= 10.0 {
        1
    } else if a >= 1.0 {
        2
    } else if a >= 0.1 {
        3
    } else {
        4
    };
    let text = format!("{v:.decimals$}");
    // A value that rounds to nothing is zero, whatever its sign.
    if text
        .trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        return "0".to_owned();
    }
    text
}

/// A stress in pascals as megapascals.
pub(super) fn mpa(pa: f64) -> String {
    format!("{} MPa", sig(pa / MPA))
}

/// A force in newtons, as newtons or kilonewtons.
pub(super) fn newtons(f: f64) -> String {
    if f.abs() >= 1e4 {
        format!("{} kN", sig(f / 1e3))
    } else {
        format!("{} N", sig(f))
    }
}

/// The foldable Material panel: the material from the list, or the numbers of a custom one.
pub(super) fn material_section(
    ui: &mut egui::Ui,
    look: &Look,
    key: &'static str,
    material: &mut usize,
    custom_material: &mut Material,
    custom_yield: &mut f64,
) {
    super::module_bar::section(ui, look, key, tr("Material"), |ui| {
        let custom = *material >= MATERIALS.len();
        let properties = |material: usize, custom: Material| {
            MATERIALS.get(material).map_or(custom, |(_, m, _)| *m)
        };
        let strength =
            |material: usize, custom: f64| MATERIALS.get(material).map_or(custom, |(_, _, y)| *y);
        eng::properties(ui, key, |ui| {
            eng::property(ui, look, tr("Material"), |ui| {
                let shown = MATERIALS.get(*material).map_or("Custom", |(n, _, _)| *n);
                egui::ComboBox::from_id_salt((key, "material"))
                    .selected_text(tr(shown))
                    .show_ui(ui, |ui| {
                        for (i, (name, m, y)) in MATERIALS.iter().enumerate() {
                            if ui.selectable_label(*material == i, tr(name)).clicked() {
                                if custom {
                                    *custom_material = *m;
                                    *custom_yield = *y;
                                }
                                *material = i;
                            }
                        }
                        if ui.selectable_label(custom, tr("Custom")).clicked() {
                            *custom_material = properties(*material, *custom_material);
                            *custom_yield = strength(*material, *custom_yield);
                            *material = MATERIALS.len();
                        }
                    });
            });
            let mut m = properties(*material, *custom_material);
            let mut y = strength(*material, *custom_yield);
            let mut changed = false;
            eng::property(ui, look, tr("Young's modulus"), |ui| {
                if custom {
                    changed |= scaled(ui, &mut m.young, 1e9, 1.0, " GPa");
                } else {
                    eng::value(ui, look, &format!("{} GPa", sig(m.young / 1e9)));
                }
            });
            eng::property(ui, look, tr("Poisson's ratio"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.poisson, 0.005, "");
                } else {
                    eng::value(ui, look, &sig(m.poisson));
                }
            });
            eng::property(ui, look, tr("Density"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.density, 10.0, " kg/m³");
                } else {
                    eng::value(ui, look, &format!("{} kg/m³", sig(m.density)));
                }
            });
            eng::property(ui, look, tr("Yield stress"), |ui| {
                if custom {
                    changed |= scaled(ui, &mut y, MPA, 1.0, " MPa");
                } else {
                    eng::value(ui, look, &mpa(y));
                }
            });
            if changed {
                *custom_material = m;
                *custom_yield = y;
            }
        });
    });
}

/// The row that picks how much the deformed shape is exaggerated: automatically, or by a factor.
/// `current` is the factor in use, when there is an answer on show.
pub(super) fn magnification_row(
    ui: &mut egui::Ui,
    look: &Look,
    magnification: &mut Option<f64>,
    current: Option<f64>,
) {
    let auto = magnification.is_none();
    ui.horizontal(|ui| {
        if ui.selectable_label(auto, tr("Auto")).clicked() {
            *magnification = if auto { current } else { None };
        }
        if let Some(m) = magnification {
            ui.add(
                egui::DragValue::new(m)
                    .speed(1.0)
                    .range(1.0..=100_000.0)
                    .max_decimals(0)
                    .prefix("× "),
            );
        } else if let Some(m) = current {
            ui.label(
                egui::RichText::new(format!("× {}", sig(m)))
                    .monospace()
                    .color(for_egui::color(look.palette.text_secondary)),
            );
        }
        ui.label(
            egui::RichText::new(tr("magnification"))
                .color(for_egui::color(look.palette.text_secondary)),
        );
    });
}

/// How many times the yield stress the body carries, green when it holds and red when it yields.
pub(super) fn safety_value(ui: &mut egui::Ui, look: &Look, safety: Option<f64>) {
    let p = &look.palette;
    match safety {
        Some(n) => {
            let ink = if n >= 1.0 {
                p.status_success_fg
            } else {
                p.status_danger_fg
            };
            let text = if n >= 1.0 {
                format!("{n:.2}")
            } else {
                format!("{n:.2} · {}", tr("yields"))
            };
            ui.label(
                egui::RichText::new(text)
                    .font(eng::value_font())
                    .color(for_egui::color(ink)),
            );
        }
        None => {
            eng::value(ui, look, "—");
        }
    }
}

/// The row that picks how fine the mesh is.
pub(super) fn mesh_property(
    ui: &mut egui::Ui,
    look: &Look,
    key: &'static str,
    mesh: &mut Fineness,
) {
    eng::property(ui, look, tr("Mesh"), |ui| {
        egui::ComboBox::from_id_salt((key, "mesh"))
            .selected_text(tr(mesh.title()))
            .show_ui(ui, |ui| {
                for f in Fineness::ALL {
                    if ui.selectable_label(*mesh == f, tr(f.title())).clicked() {
                        *mesh = f;
                    }
                }
            });
    });
}

/// The Examples menu of a page's bar. Returns the id that was picked.
pub(super) fn examples_menu(
    ui: &mut egui::Ui,
    key: &'static str,
    current: Option<&str>,
    examples: &[(&'static str, &'static str, &'static str)],
) -> Option<&'static str> {
    let mut pick = None;
    egui::ComboBox::from_id_salt(key)
        .selected_text(tr("Examples"))
        .width(260.0)
        .show_ui(ui, |ui| {
            for (id, title, detail) in examples {
                if ui
                    .selectable_label(current == Some(*id), tr(title))
                    .on_hover_text(tr(detail))
                    .clicked()
                {
                    pick = Some(*id);
                }
            }
        });
    pick
}
