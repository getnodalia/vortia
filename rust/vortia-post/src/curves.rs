//! A chart of a few curves as an SVG that needs nothing else to open. Curves are told apart by
//! colour and also by their dashes and markers, so a print in black and white keeps them apart.

use std::fmt::Write as _;

use crate::map::{number, ticks};
use crate::report::escape;

/// How a curve is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stroke {
    /// The result the chart is about: a full line.
    Full,
    /// A theory next to it: dashes.
    Dashed,
    /// Somebody else's values, a few points: markers joined by a thin line.
    Marked,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    pub label: String,
    pub stroke: Stroke,
    pub points: Vec<(f64, f64)>,
}

/// Two axes and the curves between them.
#[derive(Debug, Clone, PartialEq)]
pub struct CurveChart {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    /// The vertical axis goes by powers of ten; values that are not positive are left out.
    pub log_y: bool,
    pub curves: Vec<Curve>,
}

const WIDTH: f64 = 760.0;
const LEFT: f64 = 96.0;
const RIGHT: f64 = 24.0;
const HEIGHT: f64 = 360.0;
/// Colours that stay apart for the common colour-vision deficiencies (Okabe and Ito).
const COLOURS: [&str; 6] = [
    "#0072b2", "#d55e00", "#009e73", "#cc79a7", "#7a6200", "#56b4e9",
];
const DASHED: &str = "#5b6672";

fn marker(out: &mut String, kind: usize, x: f64, y: f64, colour: &str) {
    let _ = match kind % 3 {
        0 => write!(
            out,
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"4\" fill=\"#fff\" stroke=\"{colour}\" stroke-width=\"2\"/>"
        ),
        1 => write!(
            out,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"8\" height=\"8\" fill=\"{colour}\"/>",
            x - 4.0,
            y - 4.0
        ),
        _ => write!(
            out,
            "<path d=\"M{x:.1} {:.1}l5 9h-10z\" fill=\"#fff\" stroke=\"{colour}\" stroke-width=\"2\"/>",
            y - 5.5
        ),
    };
}

impl CurveChart {
    pub fn svg(&self) -> String {
        let level = |y: f64| if self.log_y { y.log10() } else { y };
        let drawn: Vec<Vec<(f64, f64)>> = self
            .curves
            .iter()
            .map(|c| {
                c.points
                    .iter()
                    .map(|&(x, y)| (x, level(y)))
                    .filter(|(x, y)| x.is_finite() && y.is_finite())
                    .collect()
            })
            .collect();
        let top = 58.0 + 24.0 * self.curves.len() as f64;
        let bottom = top + HEIGHT;
        let height = bottom + 62.0;
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"14\" fill=\"#1d2733\">\n\
             <rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>\n\
             <text x=\"{LEFT}\" y=\"32\" font-size=\"18\" font-weight=\"bold\">{}</text>\n",
            escape(&self.title)
        );
        let limits = |pick: fn(&(f64, f64)) -> f64| {
            let (low, high) = drawn
                .iter()
                .flatten()
                .map(pick)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                    (a.min(v), b.max(v))
                });
            // A flat curve still needs a height to be drawn in.
            let room = if high > low {
                0.04 * (high - low)
            } else {
                0.05 * low.abs().max(1.0e-12)
            };
            (low, high, room)
        };
        let (x0, x1, x_room) = limits(|p| p.0);
        let (y0, y1, y_room) = limits(|p| p.1);
        if x0 > x1 {
            let _ = writeln!(
                out,
                "<text x=\"{LEFT}\" y=\"{:.1}\">—</text>\n</svg>",
                top + 20.0
            );
            return out;
        }
        let (x0, x1) = (x0 - x_room, x1 + x_room);
        let (y0, y1) = (y0 - y_room, y1 + y_room);
        let across = |x: f64| LEFT + (x - x0) / (x1 - x0) * (WIDTH - LEFT - RIGHT);
        let up = |y: f64| bottom - (y - y0) / (y1 - y0) * HEIGHT;

        for t in ticks(x0, x1, 7.0) {
            let x = across(t);
            let _ = writeln!(
                out,
                "<path d=\"M{x:.1} {top}V{bottom}\" stroke=\"#e3e8ed\"/><text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>",
                bottom + 20.0,
                escape(&number(t))
            );
        }
        for (at, what) in self.levels(y0, y1) {
            let y = up(at);
            let _ = writeln!(
                out,
                "<path d=\"M{LEFT} {y:.1}H{:.1}\" stroke=\"#e3e8ed\"/><text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
                WIDTH - RIGHT,
                LEFT - 8.0,
                y + 5.0,
                escape(&what)
            );
        }
        let _ = writeln!(
            out,
            "<path d=\"M{LEFT} {top}V{bottom}H{:.1}\" fill=\"none\" stroke=\"#5b6672\"/>\n\
             <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>\n\
             <text transform=\"translate(20 {:.1}) rotate(-90)\" text-anchor=\"middle\">{}</text>",
            WIDTH - RIGHT,
            0.5 * (LEFT + WIDTH - RIGHT),
            bottom + 46.0,
            escape(&self.x_label),
            0.5 * (top + bottom),
            escape(&self.y_label)
        );
        for (i, (curve, points)) in self.curves.iter().zip(&drawn).enumerate() {
            let colour = match curve.stroke {
                Stroke::Dashed => DASHED,
                _ => COLOURS.get(i % COLOURS.len()).copied().unwrap_or(DASHED),
            };
            let style = match curve.stroke {
                Stroke::Full => "stroke-width=\"2.4\"",
                Stroke::Dashed => "stroke-width=\"2\" stroke-dasharray=\"8 5\"",
                Stroke::Marked => "stroke-width=\"1.2\"",
            };
            let path: String = points
                .iter()
                .map(|&(x, y)| format!("{:.1},{:.1} ", across(x), up(y)))
                .collect();
            let row = 54.0 + 24.0 * i as f64;
            let _ = writeln!(
                out,
                "<polyline points=\"{}\" fill=\"none\" stroke=\"{colour}\" stroke-linejoin=\"round\" {style}/>\n\
                 <path d=\"M{LEFT} {row}h38\" stroke=\"{colour}\" {style}/><text x=\"{}\" y=\"{}\">{}</text>",
                path.trim_end(),
                LEFT + 48.0,
                row + 5.0,
                escape(&curve.label)
            );
            if curve.stroke == Stroke::Marked {
                marker(&mut out, i, LEFT + 19.0, row, colour);
                let every = points.len().div_ceil(40).max(1);
                for &(x, y) in points.iter().step_by(every) {
                    marker(&mut out, i, across(x), up(y), colour);
                }
            }
        }
        out.push_str("</svg>\n");
        out
    }

    /// Where the horizontal lines go and what they say.
    fn levels(&self, low: f64, high: f64) -> Vec<(f64, String)> {
        if !self.log_y {
            return ticks(low, high, 6.0)
                .into_iter()
                .map(|t| (t, number(t)))
                .collect();
        }
        decades(low, high)
    }
}

/// 1, 2 and 5 in each power of ten between two logarithms; only the powers when they are many.
pub(crate) fn decades(low: f64, high: f64) -> Vec<(f64, String)> {
    let steps: &[f64] = if high - low > 4.0 {
        &[1.0]
    } else {
        &[1.0, 2.0, 5.0]
    };
    let first = low.floor().clamp(-300.0, 300.0) as i32;
    let last = high.ceil().clamp(-300.0, 300.0) as i32;
    (first..=last)
        .flat_map(|e| steps.iter().map(move |s| s * 10f64.powi(e)))
        .map(|v| (v.log10(), number(v)))
        .filter(|(at, _)| (low..=high).contains(at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(log_y: bool, points: Vec<(f64, f64)>) -> String {
        CurveChart {
            title: "p < 1 & \"T\"".into(),
            x_label: "x".into(),
            y_label: "y".into(),
            log_y,
            curves: vec![Curve {
                label: "a".into(),
                stroke: Stroke::Marked,
                points,
            }],
        }
        .svg()
    }

    #[test]
    fn values_that_cannot_be_drawn_are_left_out() {
        let svg = chart(
            true,
            vec![(0.0, -1.0), (1.0, 10.0), (2.0, 1000.0), (f64::NAN, 5.0)],
        );
        assert!(!svg.contains("NaN") && !svg.contains("inf"));
        assert!(svg.contains(">100<"), "{svg}");
        assert!(svg.contains("p &lt; 1 &amp; &quot;T&quot;"));
        let empty = chart(false, Vec::new());
        assert!(empty.ends_with("</svg>\n") && !empty.contains("polyline"));
        let flat = chart(false, vec![(1.0, 5.0)]);
        assert!(flat.contains("polyline") && !flat.contains("NaN"));
    }

    #[test]
    fn a_scale_by_powers_of_ten_says_the_values() {
        let said: Vec<String> = decades(3.9, 5.1).into_iter().map(|d| d.1).collect();
        assert_eq!(said, ["10000", "20000", "50000", "100000"]);
    }
}
