// SPDX-License-Identifier: GPL-3.0-or-later
//! The simulation modules on Home: one card for each, with a small drawing of what it does, what it
//! is for and the engine behind it. The drawings are painted from tokens and the colour scale of
//! the results, so they follow the theme and say what the module's pictures look like.

use crate::fieldview;
use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, vec2,
};
use nodalia_theme::engineering::{self as eng, Look, layout};
use nodalia_theme::{Palette, for_egui, icons};

/// A card's size.
pub(super) const CARD: Vec2 = Vec2::new(272.0, 224.0);
/// The height of the drawing at the top of a card.
const ART: f32 = 108.0;

/// What a card's drawing shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Art {
    Flow,
    Tools,
    Structures,
    Heat,
    Stress,
    Solids,
}

/// One simulation module.
pub(super) struct Card<'a> {
    pub icon: &'a str,
    pub name: &'a str,
    pub detail: &'a str,
    /// The engine and the method behind it, in one line of data.
    pub facts: &'a str,
    pub art: Art,
}

/// The cards in a row that wraps to the width. Returns the index of the one clicked.
pub(super) fn cards(ui: &mut egui::Ui, look: &Look, cards: &[Card]) -> Option<usize> {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
        for (i, card) in cards.iter().enumerate() {
            if one(ui, look, card) {
                picked = Some(i);
            }
        }
    });
    picked
}

fn one(ui: &mut egui::Ui, look: &Look, card: &Card) -> bool {
    let p = &look.palette;
    let (rect, response) = ui.allocate_exact_size(CARD, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, card.name));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let (fill, edge) = if response.hovered() {
        (p.control_bg_hover, p.accent_default)
    } else {
        (p.surface_raised, p.border_subtle)
    };
    let painter = ui.painter();
    let radius = layout::ISLAND_RADIUS as u8;
    painter.rect(
        rect,
        layout::ISLAND_RADIUS,
        for_egui::color(fill),
        Stroke::new(1.0, for_egui::color(edge)),
        StrokeKind::Inside,
    );
    let art = Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(rect.width() - 2.0, ART));
    painter.rect_filled(
        art,
        CornerRadius {
            nw: radius.saturating_sub(1),
            ne: radius.saturating_sub(1),
            sw: 0,
            se: 0,
        },
        for_egui::color(p.surface_sunken),
    );
    paint_art(&painter.with_clip_rect(art), p, art, card.art);
    // The badge sits on the seam between the drawing and the text.
    let badge = Rect::from_min_size(
        Pos2::new(rect.left() + 14.0, art.bottom() - 17.0),
        vec2(34.0, 34.0),
    );
    painter.rect(
        badge,
        9.0,
        for_egui::color(p.accent_subtle),
        Stroke::new(2.0, for_egui::color(fill)),
        StrokeKind::Outside,
    );
    if let Some(glyph) = icons::get(card.icon) {
        icons::paint(
            painter,
            badge.shrink(7.0),
            glyph,
            icons::Style {
                accent: Some(for_egui::color(p.accent_default)),
                ..icons::Style::regular(for_egui::color(p.text_primary))
            },
        );
    }
    let left = rect.left() + 14.0;
    let width = rect.width() - 28.0;
    let name = painter.layout(
        card.name.to_owned(),
        eng::panel_title(),
        for_egui::color(p.text_primary),
        width,
    );
    let name_pos = Pos2::new(left, badge.bottom() + 8.0);
    let detail = painter.layout(
        card.detail.to_owned(),
        eng::caption(),
        for_egui::color(p.text_secondary),
        width,
    );
    let detail_pos = Pos2::new(left, name_pos.y + name.size().y + 3.0);
    let facts = painter.layout(
        card.facts.to_owned(),
        eng::caption(),
        for_egui::color(p.text_tertiary),
        width,
    );
    let facts_pos = Pos2::new(left, rect.bottom() - 12.0 - facts.size().y);
    painter.galley(name_pos, name, for_egui::color(p.text_primary));
    painter.galley(detail_pos, detail, for_egui::color(p.text_secondary));
    painter.galley(facts_pos, facts, for_egui::color(p.text_tertiary));
    response.clicked()
}

fn paint_art(painter: &egui::Painter, p: &Palette, area: Rect, art: Art) {
    // The drawing keeps clear of the badge that overlaps its lower edge.
    let area = Rect::from_min_max(area.min, Pos2::new(area.max.x, area.max.y - 10.0));
    match art {
        Art::Flow => flow(painter, p, area),
        Art::Tools => tools(painter, p, area),
        Art::Structures => structures(painter, p, area),
        Art::Heat => heat(painter, p, area),
        Art::Stress => stress(painter, p, area),
        Art::Solids => solids(painter, p, area),
    }
}

/// Streamlines bending round a cylinder.
fn flow(painter: &egui::Painter, p: &Palette, area: Rect) {
    let centre = area.center() + vec2(-8.0, 0.0);
    let r = area.height() * 0.2;
    let accent = for_egui::color(p.accent_default);
    for k in -3_i32..=3 {
        let y0 = f32::from(k as i8) * area.height() * 0.115;
        let line: Vec<Pos2> = (0..=40)
            .map(|i| {
                let x = area.left() + 10.0 + (area.width() - 20.0) * i as f32 / 40.0;
                let dx = x - centre.x;
                // The potential flow round a cylinder: the stream function's contour at y0.
                let y = potential_y(dx, y0, r);
                Pos2::new(x, centre.y + y)
            })
            .collect();
        let alpha = 255 - (k.unsigned_abs() as u8) * 38;
        painter.add(Shape::line(
            line,
            Stroke::new(1.6, accent.gamma_multiply(f32::from(alpha) / 255.0)),
        ));
    }
    painter.circle(
        centre,
        r,
        for_egui::color(p.surface_raised),
        Stroke::new(1.5, for_egui::color(p.border_strong)),
    );
}

/// The streamline of uniform flow past a cylinder of radius `r` that passes `y0` far upstream:
/// the root above `y0` of `y (x² + y² - r²) = y0 (x² + y²)`, found by bisection.
fn potential_y(dx: f32, y0: f32, r: f32) -> f32 {
    if y0.abs() < 1e-3 {
        return 0.0;
    }
    let sign = y0.signum();
    let y0 = y0.abs();
    let f = |y: f32| y * (dx * dx + y * y - r * r) - y0 * (dx * dx + y * y);
    let (mut lo, mut hi) = (y0, y0 + r);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if f(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sign * 0.5 * (lo + hi)
}

/// A de Laval nozzle with its centre line.
fn tools(painter: &egui::Painter, p: &Palette, area: Rect) {
    let ink = for_egui::color(p.text_secondary);
    let accent = for_egui::color(p.accent_default);
    let mid = area.center().y;
    let wall = |sign: f32| -> Vec<Pos2> {
        (0..=48)
            .map(|i| {
                let t = i as f32 / 48.0;
                let x = area.left() + 18.0 + (area.width() - 36.0) * t;
                // Converging to a throat at 38 %, then a gentler expansion.
                let h = if t < 0.38 {
                    1.0 - 0.58 * (t / 0.38).powf(1.4)
                } else {
                    0.42 + 0.46 * ((t - 0.38) / 0.62).powf(0.8)
                };
                Pos2::new(x, mid + sign * h * area.height() * 0.3)
            })
            .collect()
    };
    painter.add(Shape::line(wall(-1.0), Stroke::new(2.4, ink)));
    painter.add(Shape::line(wall(1.0), Stroke::new(2.4, ink)));
    painter.add(Shape::dashed_line(
        &[
            Pos2::new(area.left() + 12.0, mid),
            Pos2::new(area.right() - 12.0, mid),
        ],
        Stroke::new(1.2, accent),
        5.0,
        4.0,
    ));
    // The Mach number rises through the throat: three ticks that grow.
    for (i, t) in [0.2_f32, 0.38, 0.62, 0.86].into_iter().enumerate() {
        let x = area.left() + 18.0 + (area.width() - 36.0) * t;
        let len = 5.0 + 3.0 * i as f32;
        painter.line_segment(
            [Pos2::new(x, mid - len), Pos2::new(x, mid + len)],
            Stroke::new(1.6, accent),
        );
    }
}

/// A two-storey portal frame, its supports and its bending-moment diagram.
fn structures(painter: &egui::Painter, p: &Palette, area: Rect) {
    let ink = for_egui::color(p.text_primary);
    let accent = for_egui::color(p.accent_default);
    let w = area.width() * 0.44;
    let h = area.height() * 0.8;
    let left = area.center().x - w / 2.0;
    let top = area.top() + (area.height() - h) / 2.0;
    let at = |fx: f32, fy: f32| Pos2::new(left + w * fx, top + h * fy);
    // The moment diagram: a filled triangle along each beam, a leaning one along each column.
    let fill = accent.gamma_multiply(0.28);
    for (a, b, c) in [
        (at(0.0, 0.5), at(1.0, 0.5), at(0.0, 0.72)),
        (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 0.2)),
        (at(0.0, 1.0), at(0.0, 0.5), at(-0.2, 1.0)),
        (at(1.0, 1.0), at(1.0, 0.5), at(1.2, 1.0)),
    ] {
        painter.add(Shape::convex_polygon(
            vec![a, b, c],
            fill,
            Stroke::new(1.2, accent),
        ));
    }
    let frame = Stroke::new(2.6, ink);
    for (a, b) in [
        (at(0.0, 1.0), at(0.0, 0.0)),
        (at(1.0, 1.0), at(1.0, 0.0)),
        (at(0.0, 0.5), at(1.0, 0.5)),
        (at(0.0, 0.0), at(1.0, 0.0)),
    ] {
        painter.line_segment([a, b], frame);
    }
    for foot in [at(0.0, 1.0), at(1.0, 1.0)] {
        painter.add(Shape::convex_polygon(
            vec![foot, foot + vec2(-6.0, 9.0), foot + vec2(6.0, 9.0)],
            for_egui::color(p.surface_raised),
            Stroke::new(1.4, ink),
        ));
    }
}

/// A plate cooled from below and heated from above, with a round hole.
fn heat(painter: &egui::Painter, p: &Palette, area: Rect) {
    let plate = Rect::from_center_size(
        area.center(),
        vec2(area.width() * 0.62, area.height() * 0.8),
    );
    let (cols, rows) = (31_u32, 12_u32);
    let (cw, rh) = (plate.width() / cols as f32, plate.height() / rows as f32);
    let hole = plate.center() + vec2(plate.width() * 0.12, 0.0);
    let hole_r = plate.height() * 0.2;
    for j in 0..rows {
        for i in 0..cols {
            let x = (i as f32 + 0.5) / cols as f32;
            let y = (j as f32 + 0.5) / rows as f32;
            let cell = Rect::from_min_size(
                plate.min + vec2(i as f32 * cw, j as f32 * rh),
                vec2(cw + 0.6, rh + 0.6),
            );
            // Hot at the top, cool at the bottom, with the hole pulling the field towards it.
            let d = (cell.center() - hole).length() / (plate.height() * 0.9);
            let t = (0.18 + 0.7 * (1.0 - y) - 0.2 * (-d * d * 18.0).exp() + 0.04 * (x - 0.5))
                .clamp(0.0, 1.0);
            let [r, g, b] = fieldview::scale(t);
            painter.rect_filled(cell, 0.0, Color32::from_rgb(r, g, b));
        }
    }
    painter.circle(
        hole,
        hole_r,
        for_egui::color(p.surface_sunken),
        Stroke::new(1.5, for_egui::color(p.border_strong)),
    );
    painter.rect_stroke(
        plate,
        2.0,
        Stroke::new(1.4, for_egui::color(p.border_strong)),
        StrokeKind::Outside,
    );
}

/// A plate pulled from both ends, drawn a little longer than it began, with the stress piling up
/// at the edges of its hole.
fn stress(painter: &egui::Painter, p: &Palette, area: Rect) {
    let plate = Rect::from_center_size(
        area.center(),
        vec2(area.width() * 0.6, area.height() * 0.62),
    );
    let (cols, rows) = (31_u32, 12_u32);
    let (cw, rh) = (plate.width() / cols as f32, plate.height() / rows as f32);
    let hole = plate.center();
    let hole_r = plate.height() * 0.22;
    for j in 0..rows {
        for i in 0..cols {
            let cell = Rect::from_min_size(
                plate.min + vec2(i as f32 * cw, j as f32 * rh),
                vec2(cw + 0.6, rh + 0.6),
            );
            // The stress is highest at the sides of the hole across the pull, and fades with the
            // distance from it.
            let d = cell.center() - hole;
            let (x, y) = (d.x / hole_r, d.y / hole_r);
            let near = (-((x * x) * 0.5 + (y * y) - 1.0).max(0.0) * 1.1).exp();
            let t = (0.14 + 0.8 * near * (1.0 - (-x * x * 0.8).exp() * 0.4)).clamp(0.0, 1.0);
            let [r, g, b] = fieldview::scale(t);
            painter.rect_filled(cell, 0.0, Color32::from_rgb(r, g, b));
        }
    }
    painter.circle(
        hole,
        hole_r,
        for_egui::color(p.surface_sunken),
        Stroke::new(1.5, for_egui::color(p.border_strong)),
    );
    painter.rect_stroke(
        plate,
        2.0,
        Stroke::new(1.4, for_egui::color(p.border_strong)),
        StrokeKind::Outside,
    );
    // The pull, an arrow out of each end.
    let ink = for_egui::color(p.status_warning_fg);
    for sign in [-1.0_f32, 1.0] {
        let root = Pos2::new(
            plate.center().x + sign * plate.width() / 2.0,
            plate.center().y,
        );
        let tip = root + vec2(sign * 16.0, 0.0);
        painter.line_segment([root, tip], Stroke::new(2.0, ink));
        for k in [-1.0_f32, 1.0] {
            painter.line_segment(
                [tip, tip + vec2(-sign * 6.0, 4.5 * k)],
                Stroke::new(2.0, ink),
            );
        }
    }
}

/// A block held at its left end and loaded at its right, drawn in three quarter view with the
/// stress piling up at the root, on the top and the bottom.
fn solids(painter: &egui::Painter, p: &Palette, area: Rect) {
    let front = Rect::from_center_size(
        area.center() + vec2(-area.width() * 0.05, area.height() * 0.1),
        vec2(area.width() * 0.52, area.height() * 0.3),
    );
    let lift = vec2(area.width() * 0.13, -area.height() * 0.2);
    let (cols, rows) = (26_u32, 8_u32);
    let paint = |corner: [Pos2; 4], t: f32, shade: f32| {
        let [r, g, b] = fieldview::scale(t.clamp(0.0, 1.0));
        let lit = |c: u8| (f32::from(c) * shade) as u8;
        painter.add(egui::Shape::convex_polygon(
            corner.to_vec(),
            Color32::from_rgb(lit(r), lit(g), lit(b)),
            Stroke::NONE,
        ));
    };
    // The front face: the bending stress is largest at the root and at the top and the bottom.
    for j in 0..rows {
        for i in 0..cols {
            let (u, v) = (
                (i as f32 + 0.5) / cols as f32,
                (j as f32 + 0.5) / rows as f32,
            );
            let at = |a: u32, b: u32| {
                front.min
                    + vec2(
                        front.width() * a as f32 / cols as f32,
                        front.height() * b as f32 / rows as f32,
                    )
            };
            let t = 0.14 + 0.78 * (1.0 - u) * (2.0 * v - 1.0).abs();
            paint(
                [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)],
                t,
                1.0,
            );
        }
    }
    // The top face, in tension along the whole length and most at the root.
    for i in 0..cols {
        let u = (i as f32 + 0.5) / cols as f32;
        let at = |a: u32, k: f32| {
            front.left_top() + vec2(front.width() * a as f32 / cols as f32, 0.0) + lift * k
        };
        paint(
            [at(i, 0.0), at(i + 1, 0.0), at(i + 1, 1.0), at(i, 1.0)],
            0.2 + 0.74 * (1.0 - u),
            0.86,
        );
    }
    // The free end, hardly stressed.
    paint(
        [
            front.right_top(),
            front.right_top() + lift,
            front.right_bottom() + lift,
            front.right_bottom(),
        ],
        0.1,
        0.7,
    );
    let edge = Stroke::new(1.4, for_egui::color(p.border_strong));
    painter.rect_stroke(front, 0.0, edge, StrokeKind::Outside);
    painter.line_segment([front.left_top(), front.left_top() + lift], edge);
    painter.line_segment([front.right_top(), front.right_top() + lift], edge);
    painter.line_segment([front.right_bottom(), front.right_bottom() + lift], edge);
    painter.line_segment([front.left_top() + lift, front.right_top() + lift], edge);
    // The wall at the root and the load at the tip.
    let wall = for_egui::color(p.accent_default);
    for k in 0..6 {
        let y = front.top() + front.height() * (k as f32 + 0.5) / 6.0;
        painter.line_segment(
            [
                Pos2::new(front.left() - 2.0, y),
                Pos2::new(front.left() - 9.0, y + 6.0),
            ],
            Stroke::new(1.7, wall),
        );
    }
    let ink = for_egui::color(p.status_warning_fg);
    let root = front.right_top() + lift * 0.5 + vec2(0.0, -2.0);
    let (tail, head) = (
        root + vec2(0.0, -20.0),
        root + vec2(0.0, front.height() * 0.2),
    );
    painter.line_segment([tail, head], Stroke::new(2.0, ink));
    for k in [-1.0_f32, 1.0] {
        painter.line_segment([head, head + vec2(4.5 * k, -6.0)], Stroke::new(2.0, ink));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_streamline_past_a_cylinder_stays_finite_and_leaves_room_for_the_body() {
        let r = 10.0;
        for k in 1..=3 {
            let y0 = k as f32 * 12.0;
            for i in -40..=40 {
                let y = potential_y(i as f32 * 4.0, y0, r);
                assert!(y.is_finite());
                assert!(
                    y >= y0 - 1e-3 && y <= y0 + r,
                    "the line leaves its channel: {y}"
                );
            }
        }
        assert_eq!(potential_y(0.0, 0.0, r), 0.0);
    }
}
