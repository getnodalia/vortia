//! Charts as SVG that read in black and white: every series has its own dash pattern and marker,
//! so a photocopy or a greyscale print keeps them apart.

use std::fmt::Write as _;

/// One curve.
pub struct Series {
    pub label: String,
    pub points: Vec<(f64, f64)>,
}

/// A chart: axes, ticks, a legend and up to four distinguishable series.
pub struct Chart {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub log_y: bool,
    pub series: Vec<Series>,
}

const W: f64 = 760.0;
const H: f64 = 480.0;
const LEFT: f64 = 92.0;
const RIGHT: f64 = 30.0;
const TOP: f64 = 52.0;
const BOTTOM: f64 = 64.0;

/// Dash patterns, one per series.
const DASH: [&str; 4] = ["", "9 5", "2 4", "9 4 2 4"];

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Round tick values covering `lo..=hi`.
fn ticks(lo: f64, hi: f64) -> Vec<f64> {
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0) {
        return vec![lo];
    }
    let raw = span / 5.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw)
        .unwrap_or(10.0 * mag);
    let mut out = Vec::new();
    let mut v = (lo / step).ceil() * step;
    while v <= hi + step * 1e-9 && out.len() < 64 {
        out.push(v);
        v += step;
    }
    out
}

fn number(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1.0e5 || v.abs() < 1.0e-3) {
        format!("{v:.1e}")
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn marker(out: &mut String, kind: usize, x: f64, y: f64) {
    let r = 4.0;
    let _ = match kind % 4 {
        0 => write!(
            out,
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{r}\" fill=\"#fff\" stroke=\"#000\" stroke-width=\"1.5\"/>"
        ),
        1 => write!(
            out,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{}\" height=\"{}\" fill=\"#000\"/>",
            x - r,
            y - r,
            2.0 * r,
            2.0 * r
        ),
        2 => write!(
            out,
            "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"#fff\" stroke=\"#000\" stroke-width=\"1.5\"/>",
            x,
            y - r - 1.0,
            x - r - 1.0,
            y + r,
            x + r + 1.0,
            y + r
        ),
        _ => write!(
            out,
            "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"#000\"/>",
            x,
            y - r - 2.0,
            x + r + 2.0,
            y,
            x,
            y + r + 2.0,
            x - r - 2.0,
            y
        ),
    };
}

impl Chart {
    /// The chart as an SVG document. Points that are not finite (or not positive on a log axis)
    /// are left out; an empty chart says so instead of drawing nothing.
    pub fn svg(&self) -> String {
        let usable =
            |(x, y): &(f64, f64)| x.is_finite() && y.is_finite() && (!self.log_y || *y > 0.0);
        let map_y = |y: f64| if self.log_y { y.log10() } else { y };
        let pts: Vec<(usize, Vec<(f64, f64)>)> = self
            .series
            .iter()
            .enumerate()
            .map(|(i, s)| (i, s.points.iter().copied().filter(usable).collect()))
            .collect();
        let all = pts.iter().flat_map(|(_, p)| p.iter());
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for &(x, y) in all {
            let y = map_y(y);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{W}\" height=\"{H}\" viewBox=\"0 0 {W} {H}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"14\">\n<rect width=\"{W}\" height=\"{H}\" fill=\"#fff\"/>\n<text x=\"{}\" y=\"30\" font-size=\"17\" font-weight=\"bold\" text-anchor=\"middle\">{}</text>\n",
            W / 2.0,
            escape(&self.title)
        );
        if x0 > x1 || y0 > y1 {
            let _ = writeln!(
                out,
                "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\">no data to plot</text>\n</svg>",
                W / 2.0,
                H / 2.0
            );
            return out;
        }
        if x1 - x0 < 1e-300 {
            x0 -= 0.5;
            x1 += 0.5;
        }
        if y1 - y0 < 1e-300 {
            y0 -= 0.5;
            y1 += 0.5;
        }
        let pad = (y1 - y0) * 0.05;
        let (y0, y1) = (y0 - pad, y1 + pad);
        let px = |x: f64| LEFT + (x - x0) / (x1 - x0) * (W - LEFT - RIGHT);
        let py = |y: f64| H - BOTTOM - (map_y(y) - y0) / (y1 - y0) * (H - TOP - BOTTOM);
        let _ = writeln!(
            out,
            "<rect x=\"{LEFT}\" y=\"{TOP}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#000\"/>",
            W - LEFT - RIGHT,
            H - TOP - BOTTOM
        );
        for t in ticks(x0, x1) {
            let x = px(t);
            let _ = writeln!(
                out,
                "<line x1=\"{x:.1}\" y1=\"{}\" x2=\"{x:.1}\" y2=\"{}\" stroke=\"#000\"/><line x1=\"{x:.1}\" y1=\"{TOP}\" x2=\"{x:.1}\" y2=\"{}\" stroke=\"#ccc\"/><text x=\"{x:.1}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
                H - BOTTOM,
                H - BOTTOM + 5.0,
                H - BOTTOM,
                H - BOTTOM + 21.0,
                number(t)
            );
        }
        let y_ticks: Vec<f64> = if self.log_y {
            (y0.ceil() as i32..=y1.floor() as i32)
                .map(|e| 10f64.powi(e))
                .collect()
        } else {
            ticks(y0, y1)
        };
        for t in y_ticks {
            let y = py(t);
            let _ = writeln!(
                out,
                "<line x1=\"{}\" y1=\"{y:.1}\" x2=\"{LEFT}\" y2=\"{y:.1}\" stroke=\"#000\"/><line x1=\"{LEFT}\" y1=\"{y:.1}\" x2=\"{}\" y2=\"{y:.1}\" stroke=\"#ccc\"/><text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
                LEFT - 5.0,
                W - RIGHT,
                LEFT - 9.0,
                y + 5.0,
                number(t)
            );
        }
        let _ = writeln!(
            out,
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
            LEFT + (W - LEFT - RIGHT) / 2.0,
            H - 14.0,
            escape(&self.x_label)
        );
        let _ = writeln!(
            out,
            "<text transform=\"translate(18 {}) rotate(-90)\" text-anchor=\"middle\">{}</text>",
            TOP + (H - TOP - BOTTOM) / 2.0,
            escape(&self.y_label)
        );
        for (i, p) in &pts {
            let dash = DASH.get(i % 4).copied().unwrap_or("");
            let d: Vec<String> = p
                .iter()
                .map(|&(x, y)| format!("{:.1},{:.1}", px(x), py(y)))
                .collect();
            let attr = if dash.is_empty() {
                String::new()
            } else {
                format!(" stroke-dasharray=\"{dash}\"")
            };
            let _ = writeln!(
                out,
                "<polyline points=\"{}\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.8\"{attr}/>",
                d.join(" ")
            );
            // A marker every so often, so the series is identifiable where dashes are short.
            let every = (p.len() / 8).max(1);
            for &(x, y) in p.iter().step_by(every) {
                marker(&mut out, *i, px(x), py(y));
            }
        }
        // Legend, inside the frame at the top right, on white.
        let rows = self.series.len() as f64;
        let (lx, ly) = (W - RIGHT - 270.0, TOP + 10.0);
        let _ = writeln!(
            out,
            "<rect x=\"{lx}\" y=\"{ly}\" width=\"262\" height=\"{}\" fill=\"#fff\" stroke=\"#000\"/>",
            12.0 + 22.0 * rows
        );
        for (i, s) in self.series.iter().enumerate() {
            let y = ly + 20.0 + 22.0 * i as f64;
            let dash = DASH.get(i % 4).copied().unwrap_or("");
            let attr = if dash.is_empty() {
                String::new()
            } else {
                format!(" stroke-dasharray=\"{dash}\"")
            };
            let _ = writeln!(
                out,
                "<line x1=\"{}\" y1=\"{y}\" x2=\"{}\" y2=\"{y}\" stroke=\"#000\" stroke-width=\"1.8\"{attr}/>",
                lx + 8.0,
                lx + 50.0
            );
            marker(&mut out, i, lx + 29.0, y);
            let _ = writeln!(
                out,
                "<text x=\"{}\" y=\"{}\">{}</text>",
                lx + 58.0,
                y + 5.0,
                escape(&s.label)
            );
        }
        out.push_str("</svg>\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(log_y: bool, points: Vec<(f64, f64)>) -> Chart {
        Chart {
            title: "t <&>".into(),
            x_label: "x".into(),
            y_label: "y".into(),
            log_y,
            series: vec![
                Series {
                    label: "a".into(),
                    points: points.clone(),
                },
                Series {
                    label: "b".into(),
                    points,
                },
            ],
        }
    }

    #[test]
    fn series_are_told_apart_without_colour() {
        let svg = chart(false, vec![(0.0, 1.0), (1.0, 2.0), (2.0, 1.5)]).svg();
        assert!(
            svg.contains("stroke-dasharray"),
            "the second series is dashed"
        );
        assert!(
            svg.contains("<circle") && svg.contains("<rect"),
            "and has its own marker"
        );
        for (i, _) in svg.match_indices('#') {
            let code = svg.get(i..i + 4).unwrap_or("");
            assert!(
                ["#000", "#fff", "#ccc"].contains(&code),
                "only black, white and grey: {code}"
            );
        }
        assert!(svg.contains("t &lt;&amp;&gt;"), "text is escaped");
    }

    #[test]
    fn hostile_numbers_are_left_out_not_drawn() {
        let svg = chart(
            true,
            vec![
                (0.0, f64::NAN),
                (1.0, 0.0),
                (2.0, -1.0),
                (3.0, f64::INFINITY),
            ],
        )
        .svg();
        assert!(svg.contains("no data to plot"));
        let flat = chart(false, vec![(1.0, 5.0), (1.0, 5.0)]).svg();
        assert!(flat.contains("<polyline"), "a flat series still draws");
    }
}
