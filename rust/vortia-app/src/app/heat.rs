// SPDX-License-Identifier: GPL-3.0-or-later
//! The Heat page of Home: a plate drawn with the temperature on it, a condition on each of its
//! lines, and the numbers beside it. Everything is solved again, on a worker, whenever
//! anything changes; the hole can be dragged and the lines picked on the drawing itself.

use super::structures::short;
use crate::heat::{
    EDGES, EXAMPLES, Fineness, Heat, Hole, Kind, MATERIALS, Outcome, Setup, Solved, line_name,
};
use crate::i18n::tr;
use eframe::egui::{self, Align, Color32, Pos2, RichText, Stroke, Vec2};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{Palette, font_size, for_egui, space};
use vortia_fem::Condition;

/// The least height of the drawing, however short the window.
const CANVAS_MIN: f32 = 420.0;
/// Empty margin around the plate, in points.
const MARGIN_X: f32 = 120.0;
const MARGIN_Y: f32 = 60.0;
/// How near the pointer has to be to a line to pick it, in points.
const REACH: f32 = 10.0;

/// Draws the page. Returns whether the person asked to leave it.
pub(super) fn page(ui: &mut egui::Ui, look: &Look, state: &mut Heat) -> bool {
    state.tick(ui.ctx());
    let from = ui.cursor().min;
    let right = (ui.clip_rect().right() - 28.0).max(from.x + 640.0);
    let wide = egui::Rect::from_min_max(from, Pos2::new(right, from.y + 100_000.0));
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(wide)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    let close = workspace(&mut inner, look, state);
    ui.advance_cursor_after_rect(inner.min_rect());
    close
}

fn workspace(ui: &mut egui::Ui, look: &Look, state: &mut Heat) -> bool {
    let p = &look.palette;
    let mut close = false;
    let mut pick = None;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr("Heat"))
                .size(font_size::HEADLINE)
                .strong()
                .color(for_egui::color(p.text_primary)),
        );
        egui::ComboBox::from_id_salt("vortia_heat_examples")
            .selected_text(tr("Examples"))
            .width(260.0)
            .show_ui(ui, |ui| {
                for e in &EXAMPLES {
                    if ui
                        .selectable_label(state.example == Some(e.id), tr(e.title))
                        .on_hover_text(tr(e.detail))
                        .clicked()
                    {
                        pick = Some(e.id);
                    }
                }
            });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr("Close heat")).clicked() {
                close = true;
            }
        });
    });
    if let Some(id) = pick {
        state.load_example(id);
    }
    ui.add_space(space::SM);
    let height = (ui.ctx().content_rect().height() - ui.cursor().top() - space::LG)
        .clamp(CANVAS_MIN, 1400.0);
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
                .id_salt("vortia_heat_panel")
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| side_panel(ui, look, state));
        });
    });
    close
}

// --- the drawing -----------------------------------------------------------------------------

/// Plate coordinates (metres, y up) to the screen and back.
struct View {
    origin: Pos2,
    scale: f32,
}

impl View {
    fn new(rect: egui::Rect, width: f64, height: f64) -> Self {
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
        }
    }

    fn at(&self, q: [f64; 2]) -> Pos2 {
        Pos2::new(
            self.origin.x + q[0] as f32 * self.scale,
            self.origin.y - q[1] as f32 * self.scale,
        )
    }

    fn world(&self, pos: Pos2) -> [f64; 2] {
        [
            f64::from((pos.x - self.origin.x) / self.scale),
            f64::from((self.origin.y - pos.y) / self.scale),
        ]
    }
}

fn kind_colour(p: &Palette, c: Condition) -> Color32 {
    for_egui::color(match c {
        Condition::Insulated => p.text_tertiary,
        Condition::Temperature(_) => p.status_danger_fg,
        Condition::Flux(_) => p.status_warning_fg,
        Condition::Convection { .. } => p.status_info_fg,
    })
}

fn condition_text(c: Condition) -> Option<String> {
    match c {
        Condition::Insulated => None,
        Condition::Temperature(t) => Some(format!("{} °C", short(t))),
        Condition::Flux(q) => Some(format!("{} W/m²", short(q))),
        Condition::Convection { h, ambient } => {
            Some(format!("h {} · {} °C", short(h), short(ambient)))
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

/// The corners of the square hole, in plate coordinates.
fn square_corners(setup: &Setup) -> [[f64; 2]; 4] {
    let [cx, cy] = setup.hole_at;
    let r = setup.hole_size;
    [
        [cx - r, cy - r],
        [cx + r, cy - r],
        [cx + r, cy + r],
        [cx - r, cy + r],
    ]
}

/// The corners of the plate's sides: bottom, right, top, left.
fn sides(setup: &Setup) -> [[[f64; 2]; 2]; 4] {
    let (w, h) = (setup.width, setup.height);
    [
        [[0.0, 0.0], [w, 0.0]],
        [[w, 0.0], [w, h]],
        [[w, h], [0.0, h]],
        [[0.0, h], [0.0, 0.0]],
    ]
}

/// Which line is under `pos`, if any.
fn pick(view: &View, setup: &Setup, pos: Pos2) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    let mut consider = |index: usize, distance: f32| {
        if distance <= REACH && best.is_none_or(|(_, d)| distance < d) {
            best = Some((index, distance));
        }
    };
    for (i, [a, b]) in sides(setup).iter().enumerate() {
        consider(i, segment_distance(pos, view.at(*a), view.at(*b)));
    }
    match setup.hole {
        Hole::None => {}
        Hole::Round => {
            let centre = view.at(setup.hole_at);
            let d = ((pos - centre).length() - setup.hole_size as f32 * view.scale).abs();
            consider(EDGES.len(), d);
        }
        Hole::Square => {
            let c = square_corners(setup).map(|q| view.at(q));
            let d = (0..4)
                .map(|i| {
                    segment_distance(
                        pos,
                        c.get(i).copied().unwrap_or(pos),
                        c.get((i + 1) % 4).copied().unwrap_or(pos),
                    )
                })
                .fold(f32::MAX, f32::min);
            consider(EDGES.len(), d);
        }
    }
    best.map(|(i, _)| i)
}

/// Whether `pos` is on the hole or just outside it.
fn on_hole(view: &View, setup: &Setup, pos: Pos2) -> bool {
    let centre = view.at(setup.hole_at);
    let reach = setup.hole_size as f32 * view.scale + REACH;
    match setup.hole {
        Hole::None => false,
        Hole::Round => (pos - centre).length() <= reach,
        Hole::Square => (pos.x - centre.x).abs() <= reach && (pos.y - centre.y).abs() <= reach,
    }
}

fn drawing(ui: &mut egui::Ui, look: &Look, state: &mut Heat, height: f32) {
    let p = &look.palette;
    let timeline = state.shown().is_some_and(|s| s.frames() > 1);
    let bar = if timeline { 64.0 } else { 0.0 };
    let width = ui.available_width().max(320.0);
    let (response, painter) = ui.allocate_painter(
        Vec2::new(width, (height - bar).max(300.0)),
        egui::Sense::click_and_drag(),
    );
    painter.rect_filled(response.rect, 12.0, for_egui::color(p.surface_sunken));
    let painter = painter.with_clip_rect(response.rect);
    let view = View::new(response.rect, state.setup.width, state.setup.height);
    let hover = response.hover_pos();
    let hovered_line = hover.and_then(|pos| pick(&view, &state.setup, pos));

    // --- what the pointer does -----------------------------------------------------------
    if response.drag_started()
        && let Some(pos) = response.interact_pointer_pos()
        && on_hole(&view, &state.setup, pos)
    {
        state.dragging = true;
        state.selected = Some(EDGES.len());
    }
    if state.dragging {
        if response.dragged() {
            let d = response.drag_delta();
            state.setup.hole_at[0] += f64::from(d.x / view.scale);
            state.setup.hole_at[1] -= f64::from(d.y / view.scale);
        }
        if response.drag_stopped() || !response.dragged() && !response.drag_started() {
            state.dragging = false;
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if hover.is_some_and(|pos| on_hole(&view, &state.setup, pos)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    } else if hovered_line.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        state.selected = hovered_line;
    }

    // --- the plate -------------------------------------------------------------------------
    let shown = state.shown().cloned();
    match &shown {
        Some(solved) => paint_field(&painter, &view, solved, state.frame),
        None => {
            let (w, h) = (state.setup.width, state.setup.height);
            painter.rect_filled(
                egui::Rect::from_two_pos(view.at([0.0, 0.0]), view.at([w, h])),
                0.0,
                for_egui::color(p.surface_panel),
            );
        }
    }
    if let Some(solved) = &shown {
        let last = state.frame + 1 >= solved.frames().max(1);
        if state.show_mesh {
            paint_mesh(&painter, &view, solved);
        }
        if state.show_flux && last {
            paint_flux(&painter, &view, solved);
        }
    }
    paint_hole(&painter, &view, &state.setup, p);
    paint_lines(
        &painter,
        &view,
        &state.setup,
        p,
        state.selected,
        hovered_line,
    );

    if let Some(solved) = &shown {
        legend(&painter, response.rect, solved, p);
        if let Some(pos) = hover.filter(|_| !state.dragging) {
            probe(&painter, &view, solved, state.frame, pos, p);
        }
    }
    status(&painter, response.rect, state, p);
    if timeline {
        time_bar(ui, look, state);
    }
}

/// The temperature as colour, smooth between the points of the mesh.
fn paint_field(painter: &egui::Painter, view: &View, solved: &Solved, frame: usize) {
    let sol = &solved.solution;
    let field = solved.field(frame);
    let (lo, hi) = solved.range;
    let span = (hi - lo).max(1e-12);
    let mut mesh = egui::Mesh::default();
    for (q, t) in sol.points.iter().zip(field) {
        let [r, g, b] = crate::fieldview::scale(((t - lo) / span) as f32);
        mesh.colored_vertex(view.at(*q), Color32::from_rgb(r, g, b));
    }
    for tri in &sol.triangles {
        let [a, b, c] = *tri;
        mesh.add_triangle(a as u32, b as u32, c as u32);
    }
    painter.add(egui::Shape::mesh(mesh));
}

fn paint_mesh(painter: &egui::Painter, view: &View, solved: &Solved) {
    let sol = &solved.solution;
    if sol.triangles.len() > 30_000 {
        return;
    }
    let stroke = Stroke::new(0.6, Color32::from_black_alpha(70));
    for tri in &sol.triangles {
        let corner = |i: usize| {
            tri.get(i)
                .and_then(|&v| sol.points.get(v))
                .map(|q| view.at(*q))
        };
        if let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) {
            painter.add(egui::Shape::closed_line(vec![a, b, c], stroke));
        }
    }
}

/// The heat flux as arrows on a sparse set of triangles.
fn paint_flux(painter: &egui::Painter, view: &View, solved: &Solved) {
    let sol = &solved.solution;
    let peak = sol
        .flux
        .iter()
        .map(|q| q[0].hypot(q[1]))
        .fold(0.0_f64, f64::max);
    if !(peak.is_finite() && peak > 0.0) {
        return;
    }
    let stride = (sol.triangles.len() / 120).max(1);
    let colour = Color32::from_black_alpha(210);
    for (i, (tri, q)) in sol.triangles.iter().zip(&sol.flux).enumerate() {
        if i % stride != 0 {
            continue;
        }
        let magnitude = q[0].hypot(q[1]);
        if magnitude < peak * 0.02 {
            continue;
        }
        let mut centre = [0.0, 0.0];
        for &v in tri {
            if let Some(pt) = sol.points.get(v) {
                centre[0] += pt[0] / 3.0;
                centre[1] += pt[1] / 3.0;
            }
        }
        let length = (6.0 + 22.0 * (magnitude / peak)) as f32;
        let dir = Vec2::new((q[0] / magnitude) as f32, (-q[1] / magnitude) as f32);
        let tail = view.at(centre) - dir * (length / 2.0);
        let head = tail + dir * length;
        arrow(painter, tail, head, colour);
    }
}

fn arrow(painter: &egui::Painter, tail: Pos2, head: Pos2, colour: Color32) {
    let stroke = Stroke::new(1.4, colour);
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

/// The hole is cut out of the colours: it takes the colour of the drawing's ground.
fn paint_hole(painter: &egui::Painter, view: &View, setup: &Setup, p: &Palette) {
    let ground = for_egui::color(p.surface_sunken);
    match setup.hole {
        Hole::None => {}
        Hole::Round => {
            painter.circle_filled(
                view.at(setup.hole_at),
                setup.hole_size as f32 * view.scale,
                ground,
            );
        }
        Hole::Square => {
            let c: Vec<Pos2> = square_corners(setup).iter().map(|q| view.at(*q)).collect();
            painter.add(egui::Shape::convex_polygon(c, ground, Stroke::NONE));
        }
    }
}

/// The sides and the hole, each in the colour of its condition, with its value beside it.
fn paint_lines(
    painter: &egui::Painter,
    view: &View,
    setup: &Setup,
    p: &Palette,
    selected: Option<usize>,
    hovered: Option<usize>,
) {
    let halo = for_egui::color(p.surface_sunken);
    let outline = |points: Vec<Pos2>, index: usize, closed: bool| {
        let Some(&condition) = setup.conditions.get(index) else {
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
        let colour = kind_colour(p, condition);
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
    for (i, [a, b]) in sides(setup).iter().enumerate() {
        outline(vec![view.at(*a), view.at(*b)], i, false);
    }
    let hole_index = EDGES.len();
    match setup.hole {
        Hole::None => {}
        Hole::Round => {
            let centre = view.at(setup.hole_at);
            let r = setup.hole_size as f32 * view.scale;
            let ring: Vec<Pos2> = (0..96)
                .map(|i| {
                    let a = std::f32::consts::TAU * i as f32 / 96.0;
                    centre + Vec2::new(a.cos(), -a.sin()) * r
                })
                .collect();
            outline(ring, hole_index, true);
        }
        Hole::Square => {
            let c: Vec<Pos2> = square_corners(setup).iter().map(|q| view.at(*q)).collect();
            outline(c, hole_index, true);
        }
    }
    // The values, outside each side and inside the hole.
    let label_font = egui::FontId::proportional(font_size::SMALL);
    let outward = [
        Vec2::new(0.0, 16.0),
        Vec2::new(16.0, 0.0),
        Vec2::new(0.0, -16.0),
        Vec2::new(-16.0, 0.0),
    ];
    let anchor = [
        egui::Align2::CENTER_TOP,
        egui::Align2::LEFT_CENTER,
        egui::Align2::CENTER_BOTTOM,
        egui::Align2::RIGHT_CENTER,
    ];
    for (i, ([a, b], (push, align))) in sides(setup)
        .iter()
        .zip(outward.iter().zip(anchor))
        .enumerate()
    {
        let Some(text) = setup.conditions.get(i).copied().and_then(condition_text) else {
            continue;
        };
        let mid = view.at([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
        let colour = setup
            .conditions
            .get(i)
            .map_or(Color32::GRAY, |c| kind_colour(p, *c));
        badge(painter, mid + *push, align, &text, &label_font, colour, p);
    }
    if setup.has_hole()
        && let Some(text) = setup
            .conditions
            .get(hole_index)
            .copied()
            .and_then(condition_text)
    {
        let colour = setup
            .conditions
            .get(hole_index)
            .map_or(Color32::GRAY, |c| kind_colour(p, *c));
        painter.text(
            view.at(setup.hole_at),
            egui::Align2::CENTER_CENTER,
            text,
            label_font,
            colour,
        );
    }
}

fn badge(
    painter: &egui::Painter,
    at: Pos2,
    align: egui::Align2,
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

/// The colour scale in the corner, with the range it spans.
fn legend(painter: &egui::Painter, rect: egui::Rect, solved: &Solved, p: &Palette) {
    let (lo, hi) = solved.range;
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
        egui::Align2::LEFT_TOP,
        format!("{} °C", short(lo)),
        font.clone(),
        colour,
    );
    painter.text(
        bar.right_bottom() + Vec2::new(0.0, 3.0),
        egui::Align2::RIGHT_TOP,
        format!("{} °C", short(hi)),
        font,
        colour,
    );
}

/// The temperature under the pointer.
fn probe(
    painter: &egui::Painter,
    view: &View,
    solved: &Solved,
    frame: usize,
    pos: Pos2,
    p: &Palette,
) {
    let [x, y] = view.world(pos);
    let Some(t) = solved.solution.temperature_in(solved.field(frame), x, y) else {
        return;
    };
    painter.circle_stroke(pos, 4.0, Stroke::new(1.5, for_egui::color(p.text_inverse)));
    let font = egui::FontId::monospace(font_size::SMALL);
    let text = format!("{} °C", short(t));
    let galley = painter.layout_no_wrap(text, font, for_egui::color(p.text_primary));
    let rect = egui::Align2::LEFT_BOTTOM.anchor_size(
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

/// A word in the corner on what the solver is doing, or why it refused.
fn status(painter: &egui::Painter, rect: egui::Rect, state: &Heat, p: &Palette) {
    let (text, colour) = match &state.outcome {
        Outcome::Failed(why) => (
            crate::engine_es::message(why),
            for_egui::color(p.status_danger_fg),
        ),
        Outcome::Solving | Outcome::Idle if state.solving() => {
            (tr("Solving…").to_owned(), for_egui::color(p.text_secondary))
        }
        _ => {
            let hint = if state.setup.has_hole() {
                tr("Drag the hole to move it. Pick a line to give it a condition.")
            } else {
                tr("Pick a line to give it a condition.")
            };
            (hint.to_owned(), for_egui::color(p.text_tertiary))
        }
    };
    painter.text(
        rect.left_top() + Vec2::new(16.0, 14.0),
        egui::Align2::LEFT_TOP,
        text,
        egui::FontId::proportional(font_size::SMALL),
        colour,
    );
}

/// Play, the slider over the frames of a transient run, and the time.
fn time_bar(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let Some(solved) = state.shown().cloned() else {
        return;
    };
    let frames = solved.frames();
    let last = frames.saturating_sub(1);
    if state.playing {
        ui.ctx().request_repaint();
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        // The whole run in about six seconds.
        let step = (frames as f32 * dt / 6.0).max(0.01);
        state.carry += step;
        let whole = state.carry.floor();
        state.carry -= whole;
        state.frame += whole as usize;
        if state.frame >= last {
            state.frame = last;
            state.playing = false;
        }
    }
    ui.add_space(space::SM);
    ui.horizontal(|ui| {
        let label = if state.playing {
            tr("Pause")
        } else {
            tr("Play")
        };
        if super::accent_button(ui, &look.palette, label).clicked() {
            if state.frame >= last {
                state.frame = 0;
            }
            state.playing = !state.playing;
        }
        ui.spacing_mut().slider_width = (ui.available_width() - 150.0).max(120.0);
        let mut frame = state.frame.min(last);
        if ui
            .add(egui::Slider::new(&mut frame, 0..=last).show_value(false))
            .changed()
        {
            state.frame = frame;
            state.playing = false;
        }
        ui.label(
            RichText::new(clock(solved.time(state.frame.min(last))))
                .monospace()
                .color(for_egui::color(look.palette.text_secondary)),
        );
    });
}

/// A time in seconds as seconds, minutes, hours or days.
fn clock(seconds: f64) -> String {
    if seconds < 120.0 {
        format!("{} s", short(seconds))
    } else if seconds < 7200.0 {
        format!("{} min", short(seconds / 60.0))
    } else if seconds < 172_800.0 {
        format!("{} h", short(seconds / 3600.0))
    } else {
        format!("{} d", short(seconds / 86_400.0))
    }
}

// --- the panels ------------------------------------------------------------------------------

fn side_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    plate_panel(ui, look, state);
    ui.add_space(space::MD);
    material_panel(ui, look, state);
    ui.add_space(space::MD);
    lines_panel(ui, look, state);
    ui.add_space(space::MD);
    analysis_panel(ui, look, state);
    ui.add_space(space::MD);
    results_panel(ui, look, state);
}

fn number(ui: &mut egui::Ui, value: &mut f64, speed: f64, suffix: &str) -> bool {
    ui.add(
        egui::DragValue::new(value)
            .speed(speed)
            .max_decimals(3)
            .suffix(suffix),
    )
    .changed()
}

fn plate_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    eng::panel_header(ui, look, tr("Plate"), |_| {});
    eng::island(look).show(ui, |ui| {
        let s = &mut state.setup;
        eng::properties(ui, "heat-plate", |ui| {
            eng::property(ui, look, tr("Width"), |ui| {
                number(ui, &mut s.width, 0.005, " m");
            });
            eng::property(ui, look, tr("Height"), |ui| {
                number(ui, &mut s.height, 0.005, " m");
            });
            eng::property(ui, look, tr("Depth"), |ui| {
                number(ui, &mut s.thickness, 0.002, " m");
            });
            eng::property(ui, look, tr("Hole"), |ui| {
                egui::ComboBox::from_id_salt("vortia_heat_hole")
                    .selected_text(tr(s.hole.title()))
                    .show_ui(ui, |ui| {
                        for hole in Hole::ALL {
                            if ui
                                .selectable_label(s.hole == hole, tr(hole.title()))
                                .clicked()
                            {
                                s.hole = hole;
                            }
                        }
                    });
            });
            if s.has_hole() {
                let name = if s.hole == Hole::Round {
                    tr("Radius")
                } else {
                    tr("Half side")
                };
                eng::property(ui, look, name, |ui| {
                    number(ui, &mut s.hole_size, 0.002, " m");
                });
                eng::property(ui, look, "x", |ui| {
                    number(ui, &mut s.hole_at[0], 0.005, " m");
                });
                eng::property(ui, look, "y", |ui| {
                    number(ui, &mut s.hole_at[1], 0.005, " m");
                });
            }
        });
    });
    if !state.setup.has_hole() && state.selected == Some(EDGES.len()) {
        state.selected = None;
    }
}

fn material_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    eng::panel_header(ui, look, tr("Material"), |_| {});
    eng::island(look).show(ui, |ui| {
        let s = &mut state.setup;
        let custom = s.material >= MATERIALS.len();
        eng::properties(ui, "heat-material", |ui| {
            eng::property(ui, look, tr("Material"), |ui| {
                let shown = MATERIALS.get(s.material).map_or("Custom", |(n, _)| *n);
                egui::ComboBox::from_id_salt("vortia_heat_material")
                    .selected_text(tr(shown))
                    .show_ui(ui, |ui| {
                        for (i, (name, m)) in MATERIALS.iter().enumerate() {
                            if ui.selectable_label(s.material == i, tr(name)).clicked() {
                                if custom {
                                    s.custom = *m;
                                }
                                s.material = i;
                            }
                        }
                        if ui.selectable_label(custom, tr("Custom")).clicked() {
                            s.custom = s.properties();
                            s.material = MATERIALS.len();
                        }
                    });
            });
            let mut m = s.properties();
            let mut changed = false;
            eng::property(ui, look, tr("Conductivity"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.conductivity, 0.1, " W/(m·K)");
                } else {
                    eng::value(ui, look, &format!("{} W/(m·K)", short(m.conductivity)));
                }
            });
            eng::property(ui, look, tr("Density"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.density, 10.0, " kg/m³");
                } else {
                    eng::value(ui, look, &format!("{} kg/m³", short(m.density)));
                }
            });
            eng::property(ui, look, tr("Specific heat"), |ui| {
                if custom {
                    changed |= number(ui, &mut m.specific_heat, 10.0, " J/(kg·K)");
                } else {
                    eng::value(ui, look, &format!("{} J/(kg·K)", short(m.specific_heat)));
                }
            });
            if changed {
                s.custom = m;
            }
            eng::property(ui, look, tr("Heat source"), |ui| {
                number(ui, &mut s.source, 1000.0, " W/m³");
            });
        });
    });
}

fn line_title(index: usize) -> &'static str {
    match line_name(index) {
        "bottom" => "Bottom side",
        "right" => "Right side",
        "top" => "Top side",
        "left" => "Left side",
        _ => "Hole",
    }
}

fn lines_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let p = &look.palette;
    eng::panel_header(ui, look, tr("Boundary lines"), |_| {});
    eng::island(look).show(ui, |ui| {
        for index in 0..state.setup.lines() {
            let Some(&condition) = state.setup.conditions.get(index) else {
                continue;
            };
            let picked = state.selected == Some(index);
            let detail =
                condition_text(condition).unwrap_or_else(|| tr(Kind::Insulated.title()).to_owned());
            let row = ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot.center(), 4.5, kind_colour(p, condition));
                let clicked = ui.selectable_label(picked, tr(line_title(index))).clicked();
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
        match state.selected {
            Some(index) if state.setup.has_line(index) => condition_editor(ui, look, state, index),
            _ => {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr(
                            "Pick a line here or on the drawing to change its condition.",
                        ))
                        .color(for_egui::color(p.text_secondary)),
                    )
                    .wrap(),
                );
            }
        }
    });
}

fn condition_editor(ui: &mut egui::Ui, look: &Look, state: &mut Heat, index: usize) {
    let Some(current) = state.setup.conditions.get(index).copied() else {
        return;
    };
    let mut next = current;
    eng::properties(ui, "heat-condition", |ui| {
        eng::property(ui, look, tr("Condition"), |ui| {
            egui::ComboBox::from_id_salt("vortia_heat_condition")
                .selected_text(tr(Kind::of(current).title()))
                .show_ui(ui, |ui| {
                    for kind in Kind::ALL {
                        if ui
                            .selectable_label(Kind::of(current) == kind, tr(kind.title()))
                            .clicked()
                        {
                            next = kind.convert(current);
                        }
                    }
                });
        });
        match &mut next {
            Condition::Insulated => {}
            Condition::Temperature(t) => {
                eng::property(ui, look, tr("Temperature"), |ui| {
                    number(ui, t, 0.5, " °C");
                });
            }
            Condition::Flux(q) => {
                eng::property(ui, look, tr("Heat flux in"), |ui| {
                    number(ui, q, 10.0, " W/m²");
                });
            }
            Condition::Convection { h, ambient } => {
                eng::property(ui, look, tr("Coefficient h"), |ui| {
                    number(ui, h, 0.5, " W/(m²·K)");
                });
                eng::property(ui, look, tr("Ambient"), |ui| {
                    number(ui, ambient, 0.5, " °C");
                });
            }
        }
    });
    if let Some(slot) = state.setup.conditions.get_mut(index) {
        *slot = next;
    }
}

fn analysis_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    eng::panel_header(ui, look, tr("Analysis"), |_| {});
    eng::island(look).show(ui, |ui| {
        let s = &mut state.setup;
        ui.horizontal(|ui| {
            if ui.selectable_label(!s.transient, tr("Steady")).clicked() {
                s.transient = false;
                state.frame = 0;
                state.playing = false;
            }
            if ui.selectable_label(s.transient, tr("In time")).clicked() {
                s.transient = true;
            }
        });
        ui.add_space(space::XS);
        eng::properties(ui, "heat-analysis", |ui| {
            if s.transient {
                eng::property(ui, look, tr("Initial"), |ui| {
                    number(ui, &mut s.initial, 0.5, " °C");
                });
                eng::property(ui, look, tr("Duration"), |ui| {
                    number(ui, &mut s.duration, 10.0, " s");
                });
                eng::property(ui, look, tr("Steps"), |ui| {
                    ui.add(egui::DragValue::new(&mut s.steps).speed(1.0));
                });
            }
            eng::property(ui, look, tr("Mesh"), |ui| {
                egui::ComboBox::from_id_salt("vortia_heat_mesh")
                    .selected_text(tr(s.fineness.title()))
                    .show_ui(ui, |ui| {
                        for f in Fineness::ALL {
                            if ui
                                .selectable_label(s.fineness == f, tr(f.title()))
                                .clicked()
                            {
                                s.fineness = f;
                            }
                        }
                    });
            });
        });
        ui.add_space(space::XS);
        ui.horizontal(|ui| {
            ui.checkbox(&mut state.show_mesh, tr("Show mesh"));
            ui.checkbox(&mut state.show_flux, tr("Show heat flow"));
        });
    });
}

fn results_panel(ui: &mut egui::Ui, look: &Look, state: &mut Heat) {
    let p = &look.palette;
    eng::panel_header(ui, look, tr("Results"), |_| {});
    eng::island(look).show(ui, |ui| {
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
        eng::properties(ui, "heat-results", |ui| {
            eng::property(ui, look, tr("Lowest"), |ui| {
                eng::value(ui, look, &format!("{} °C", short(solved.range.0)));
            });
            eng::property(ui, look, tr("Highest"), |ui| {
                eng::value(ui, look, &format!("{} °C", short(solved.range.1)));
            });
            eng::property(ui, look, tr("Triangles"), |ui| {
                eng::value(ui, look, &sol.triangles.len().to_string());
            });
            eng::property(ui, look, tr("Iterations"), |ui| {
                eng::value(ui, look, &sol.iterations.to_string());
            });
        });
        if let Some(balance) = &sol.balance {
            ui.add_space(space::SM);
            ui.label(
                RichText::new(tr("Heat into the plate"))
                    .size(font_size::SMALL)
                    .color(for_egui::color(p.text_tertiary)),
            );
            egui::Grid::new("vortia_heat_balance")
                .num_columns(2)
                .spacing([20.0, 2.0])
                .show(ui, |ui| {
                    if solved.setup.source != 0.0 {
                        ui.label(tr("Generated"));
                        ui.monospace(format!("{} W", short(balance.generated)));
                        ui.end_row();
                    }
                    for b in &balance.boundaries {
                        let index = EDGES
                            .iter()
                            .position(|e| *e == b.name)
                            .unwrap_or(EDGES.len());
                        ui.label(tr(line_title(index)));
                        ui.monospace(format!("{} W", short(b.heat)));
                        ui.end_row();
                    }
                    ui.label(
                        RichText::new(tr("Imbalance")).color(for_egui::color(p.text_secondary)),
                    );
                    ui.monospace(format!("{:.1e} W", balance.imbalance));
                    ui.end_row();
                });
        }
    });
}
