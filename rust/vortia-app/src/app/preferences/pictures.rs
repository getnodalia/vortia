//! The drawings on the cards of the Preferences and the live preview of the View page, on the
//! suite's sheet of 120 by 64 units.

use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke, StrokeKind, pos2, vec2};
use nodalia_theme::engineering::preferences::pictures::Sheet;

use crate::prefs::ColourScale;

fn tint(colours: ColourScale, reverse: bool, t: f32) -> Color32 {
    let [r, g, b] = crate::fieldview::directed(colours, reverse, t);
    Color32::from_rgb(r, g, b)
}

/// A nozzle's flow in `rect`: the walls close towards the throat and the values rise along the way.
fn flow(
    painter: &Painter,
    rect: Rect,
    colours: ColourScale,
    reverse: bool,
    edges: bool,
    ink: Color32,
) {
    const COLS: usize = 24;
    const ROWS: usize = 8;
    let half = |u: f32| rect.height() * (0.46 - 0.22 * (-((u - 0.55) / 0.2).powi(2)).exp());
    let point = |i: usize, j: usize| -> Pos2 {
        let u = i as f32 / COLS as f32;
        let v = j as f32 / ROWS as f32 * 2.0 - 1.0;
        pos2(
            rect.left() + u * rect.width(),
            rect.center().y + v * half(u),
        )
    };
    for i in 0..COLS {
        for j in 0..ROWS {
            let u = (i as f32 + 0.5) / COLS as f32;
            let v = ((j as f32 + 0.5) / ROWS as f32 * 2.0 - 1.0).abs();
            let speed =
                (u * 0.75 + (-((u - 0.55) / 0.22).powi(2)).exp() * 0.45) * (1.0 - 0.45 * v * v);
            let cell = vec![
                point(i, j),
                point(i + 1, j),
                point(i + 1, j + 1),
                point(i, j + 1),
            ];
            let stroke = if edges {
                Stroke::new(0.6, ink)
            } else {
                Stroke::NONE
            };
            painter.add(eframe::egui::Shape::convex_polygon(
                cell,
                tint(colours, reverse, speed.clamp(0.0, 1.0)),
                stroke,
            ));
        }
    }
}

/// A colour scale as a card: the flow and its bar.
pub(super) fn scale(colours: ColourScale) -> impl Fn(&Sheet) {
    move |s| {
        let area = Rect::from_two_pos(s.at(10.0, 8.0), s.at(110.0, 46.0));
        flow(s.painter(), area, colours, false, false, s.faint());
        for i in 0..50 {
            s.rect(
                10.0 + i as f32 * 2.0,
                51.0,
                2.4,
                6.0,
                0.0,
                tint(colours, false, i as f32 / 49.0),
            );
        }
    }
}

/// A mesh with its cell edges drawn, or without.
pub(super) fn cell_edges(on: bool) -> impl Fn(&Sheet) {
    move |s| {
        let area = Rect::from_two_pos(s.at(10.0, 8.0), s.at(110.0, 56.0));
        flow(s.painter(), area, ColourScale::Viridis, false, on, s.ink());
    }
}

/// A mouse whose wheel rolls forward, and the view it changes: closer, or farther.
pub(super) fn wheel(closer: bool) -> impl Fn(&Sheet) {
    move |s| {
        s.rect(20.0, 10.0, 28.0, 44.0, 14.0, s.soft());
        s.rect(32.0, 18.0, 4.0, 12.0, 2.0, s.accent());
        s.path(&[(58.0, 42.0), (58.0, 24.0)], 2.0, s.accent());
        s.shape(&[(53.0, 25.0), (63.0, 25.0), (58.0, 17.0)], s.accent());
        let r = if closer { 17.0 } else { 7.0 };
        s.frame(90.0 - r, 32.0 - r, 2.0 * r, 2.0 * r, 2.0, 2.0, s.ink());
        if !closer {
            s.frame(73.0, 15.0, 34.0, 34.0, 2.0, 0.8, s.faint());
        }
    }
}

/// A run that plays once and stops, or starts over.
pub(super) fn playback(looping: bool) -> impl Fn(&Sheet) {
    move |s| {
        s.rect(18.0, 42.0, 84.0, 4.0, 2.0, s.soft());
        s.rect(
            18.0,
            42.0,
            if looping { 52.0 } else { 84.0 },
            4.0,
            2.0,
            s.accent(),
        );
        s.dot(if looping { 70.0 } else { 102.0 }, 44.0, 6.0, s.accent());
        if looping {
            s.ring(60.0, 20.0, 12.0, 3.0, s.ink());
            s.shape(&[(68.0, 6.0), (78.0, 13.0), (68.0, 20.0)], s.ink());
        } else {
            s.shape(&[(52.0, 10.0), (72.0, 20.0), (52.0, 30.0)], s.ink());
            s.rect(76.0, 10.0, 4.0, 20.0, 1.0, s.ink());
        }
    }
}

/// The app opening on the last case, or on Home.
pub(super) fn start(last: bool) -> impl Fn(&Sheet) {
    move |s| {
        s.rect(16.0, 10.0, 88.0, 44.0, 5.0, s.soft());
        if last {
            let area = Rect::from_two_pos(s.at(24.0, 18.0), s.at(96.0, 46.0));
            flow(
                s.painter(),
                area,
                ColourScale::Viridis,
                false,
                false,
                s.ink(),
            );
        } else {
            for (i, x) in [24.0, 50.0, 76.0].into_iter().enumerate() {
                s.rect(
                    x,
                    20.0,
                    20.0,
                    24.0,
                    3.0,
                    if i == 0 { s.accent() } else { s.faint() },
                );
            }
        }
    }
}

/// The cores of the machine, with the ones a run uses lit.
pub(super) fn cores(
    painter: &Painter,
    rect: Rect,
    total: usize,
    used: usize,
    on: Color32,
    off: Color32,
) {
    let total = total.clamp(1, 64);
    let used = if used == 0 { total } else { used.min(total) };
    let columns = total.min(16);
    let rows = total.div_ceil(columns);
    let cell = vec2(
        rect.width() / columns as f32,
        (rect.height() / rows as f32).min(26.0),
    );
    let top = rect.center().y - cell.y * rows as f32 / 2.0;
    for n in 0..total {
        let at = pos2(
            rect.left() + (n % columns) as f32 * cell.x,
            top + (n / columns) as f32 * cell.y,
        );
        let core = Rect::from_min_size(at, cell).shrink(3.0);
        painter.rect_filled(core, 4.0, if n < used { on } else { off });
    }
}

/// What the View page sets, on a flow: the colours, their direction, the cell edges and the
/// digits of the scale's labels.
pub(super) fn view_preview(
    painter: &Painter,
    rect: Rect,
    (colours, reverse, edges, digits): (ColourScale, bool, bool, u8),
    ink: Color32,
) {
    let inner = rect.shrink(8.0);
    let labels = 24.0;
    let bar = 10.0;
    let field = Rect::from_min_max(
        inner.min,
        pos2(
            inner.right(),
            (inner.bottom() - labels - bar - 6.0).max(inner.top() + 1.0),
        ),
    );
    flow(
        painter,
        field,
        colours,
        reverse,
        edges,
        ink.gamma_multiply(0.55),
    );
    let top = field.bottom() + 6.0;
    let strip = Rect::from_min_size(pos2(inner.left(), top), vec2(inner.width(), bar));
    let steps = 64;
    let width = strip.width() / steps as f32;
    for n in 0..steps {
        painter.rect_filled(
            Rect::from_min_size(
                pos2(strip.left() + n as f32 * width, strip.top()),
                vec2(width + 0.5, bar),
            ),
            0.0,
            tint(colours, reverse, n as f32 / (steps - 1) as f32),
        );
    }
    painter.rect_stroke(
        strip,
        2.0,
        Stroke::new(1.0, ink.gamma_multiply(0.4)),
        StrokeKind::Outside,
    );
    let font = eframe::egui::FontId::proportional(12.0);
    for (at, align, value) in [
        (strip.left(), eframe::egui::Align2::LEFT_TOP, 0.000_012_5),
        (
            strip.center().x,
            eframe::egui::Align2::CENTER_TOP,
            300.567_9,
        ),
        (strip.right(), eframe::egui::Align2::RIGHT_TOP, 101_325.0),
    ] {
        painter.text(
            pos2(at, strip.bottom() + 4.0),
            align,
            crate::fieldview::label_with(digits, value),
            font.clone(),
            ink,
        );
    }
}
