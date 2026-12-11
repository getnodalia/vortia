//! Charts as SVG that read the same in black and white: black strokes on white, the series told
//! apart by dash pattern and marker shape (never by colour), a legend that repeats both, and
//! text no smaller than 11 px. Used by `vortia study` for residual histories and profiles.

use std::fmt::Write as _;

/// How a series is marked, besides its dash pattern.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Circle,
    Square,
    Triangle,
    Diamond,
    None,
}

pub struct Series {
    pub label: String,
    pub points: Vec<(f64, f64)>,
    /// An SVG `stroke-dasharray`, empty for a solid line.
    pub dash: &'static str,
    pub marker: Marker,
}

pub struct Chart {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub log_y: bool,
    pub series: Vec<Series>,
}

/// Dash and marker styles that stay distinguishable in grey scale and when printed small.
pub const STYLES: [(&str, Marker); 4] = [
    ("", Marker::Circle),
    ("8 4", Marker::Square),
    ("2 3", Marker::Triangle),
    ("10 3 2 3", Marker::Diamond),
];

const W: f64 = 760.0;
const H: f64 = 480.0;
const LEFT: f64 = 78.0;
const RIGHT: f64 = 24.0;
const TOP: f64 = 46.0;
const BOTTOM: f64 = 62.0;

/// Round tick positions covering `lo..=hi`.
fn ticks(lo: f64, hi: f64) -> (Vec<f64>, f64, f64) {
    let span = (hi - lo).max(f64::MIN_POSITIVE);
    let raw = span / 6.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|m| m * mag)
        .find(|s| *s >= raw)
        .unwrap_or(10.0 * mag);
    let start = (lo / step).floor() * step;
    let mut out = Vec::new();
    let mut t = start;
    // Up to the first tick at or past `hi`, so the axis covers every point.
    while out.len() < 40 {
        out.push(t);
        if t >= hi - step * 1e-9 {
            break;
        }
        t += step;
    }
    let first = out.first().copied().unwrap_or(lo);
    let last = out.last().copied().unwrap_or(hi);
    (out, first, last)
}

fn number(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e5 || v.abs() < 1e-3) {
        format!("{v:.1e}")
    } else {
        let s = format!("{v:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn marker(out: &mut String, kind: Marker, x: f64, y: f64) {
    let r = 4.0;
    match kind {
        Marker::Circle => {
            let _ = write!(
                out,
                "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{r}\" fill=\"#fff\" stroke=\"#000\" stroke-width=\"1.5\"/>"
            );
        }
        Marker::Square => {
            let _ = write!(
                out,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{}\" height=\"{}\" fill=\"#000\" stroke=\"#000\"/>",
                x - r,
                y - r,
                2.0 * r,
                2.0 * r
            );
        }
        Marker::Triangle => {
            let _ = write!(
                out,
                "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"#fff\" stroke=\"#000\" stroke-width=\"1.5\"/>",
                x,
                y - r - 1.0,
                x - r - 1.0,
                y + r,
                x + r + 1.0,
                y + r
            );
        }
        Marker::Diamond => {
            let _ = write!(
                out,
                "<polygon points=\"{:.1},{:.1} {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}\" fill=\"#000\" stroke=\"#000\"/>",
                x,
                y - r - 1.0,
                x + r + 1.0,
                y,
                x,
                y + r + 1.0,
                x - r - 1.0,
                y
            );
        }
        Marker::None => {}
    }
}

impl Chart {
    /// The chart as an SVG document. Points that are not finite (and non-positive ones on a log
    /// axis) are left out; a chart with nothing to draw says so instead of drawing axes.
    pub fn svg(&self) -> String {
        let tr = |v: f64| if self.log_y { v.log10() } else { v };
        let usable =
            |p: &(f64, f64)| p.0.is_finite() && p.1.is_finite() && (!self.log_y || p.1 > 0.0);
        let all: Vec<(f64, f64)> = self
            .series
            .iter()
            .flat_map(|s| s.points.iter().copied().filter(usable))
            .collect();
        let mut out = String::new();
        let _ = write!(
            out,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {W} {H}\" width=\"{W}\" height=\"{H}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"12\">\n<rect width=\"{W}\" height=\"{H}\" fill=\"#fff\"/>\n<title>{}</title>\n",
            escape(&self.title)
        );
        let _ = writeln!(
            out,
            "<text x=\"{}\" y=\"26\" font-size=\"15\" font-weight=\"bold\" text-anchor=\"middle\">{}</text>",
            W / 2.0,
            escape(&self.title)
        );
        if all.is_empty() {
            let _ = writeln!(
                out,
                "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\">no data to plot</text>\n</svg>",
                W / 2.0,
                H / 2.0
            );
            return out;
        }
        let (mut x0, mut x1) = (f64::MAX, f64::MIN);
        let (mut y0, mut y1) = (f64::MAX, f64::MIN);
        for p in &all {
            x0 = x0.min(p.0);
            x1 = x1.max(p.0);
            y0 = y0.min(tr(p.1));
            y1 = y1.max(tr(p.1));
        }
        if x1 <= x0 {
            x1 = x0 + 1.0;
        }
        if y1 <= y0 {
            y1 = y0 + 1.0;
        }
        let (xt, xa, xb) = ticks(x0, x1);
        let (yt, ya, yb) = if self.log_y {
            let lo = y0.floor();
            let hi = y1.ceil().max(lo + 1.0);
            ((lo as i64..=hi as i64).map(|e| e as f64).collect(), lo, hi)
        } else {
            ticks(y0, y1)
        };
        let (pw, ph) = (W - LEFT - RIGHT, H - TOP - BOTTOM);
        let sx = |x: f64| LEFT + (x - xa) / (xb - xa).max(f64::MIN_POSITIVE) * pw;
        let sy = |y: f64| TOP + ph - (tr(y) - ya) / (yb - ya).max(f64::MIN_POSITIVE) * ph;
        let _ = writeln!(
            out,
            "<rect x=\"{LEFT}\" y=\"{TOP}\" width=\"{pw}\" height=\"{ph}\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.2\"/>"
        );
        for t in &xt {
            let x = sx(*t);
            let _ = writeln!(
                out,
                "<line x1=\"{x:.1}\" y1=\"{TOP}\" x2=\"{x:.1}\" y2=\"{:.1}\" stroke=\"#bbb\" stroke-width=\"0.6\"/>\n<text x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>",
                TOP + ph,
                TOP + ph + 17.0,
                number(*t)
            );
        }
        for t in &yt {
            let y = TOP + ph - (t - ya) / (yb - ya).max(f64::MIN_POSITIVE) * ph;
            let label = if self.log_y {
                format!("1e{}", *t as i64)
            } else {
                number(*t)
            };
            let _ = writeln!(
                out,
                "<line x1=\"{LEFT}\" y1=\"{y:.1}\" x2=\"{:.1}\" y2=\"{y:.1}\" stroke=\"#bbb\" stroke-width=\"0.6\"/>\n<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
                LEFT + pw,
                LEFT - 8.0,
                y + 4.0,
                label
            );
        }
        let _ = writeln!(
            out,
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" font-size=\"13\">{}</text>\n<text transform=\"translate(18 {:.1}) rotate(-90)\" text-anchor=\"middle\" font-size=\"13\">{}</text>",
            LEFT + pw / 2.0,
            H - 14.0,
            escape(&self.x_label),
            TOP + ph / 2.0,
            escape(&self.y_label)
        );
        for s in &self.series {
            let pts: Vec<(f64, f64)> = s.points.iter().copied().filter(usable).collect();
            if pts.is_empty() {
                continue;
            }
            let path: Vec<String> = pts
                .iter()
                .map(|p| format!("{:.1},{:.1}", sx(p.0), sy(p.1)))
                .collect();
            let dash = if s.dash.is_empty() {
                String::new()
            } else {
                format!(" stroke-dasharray=\"{}\"", s.dash)
            };
            let _ = writeln!(
                out,
                "<polyline points=\"{}\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.6\"{dash}/>",
                path.join(" ")
            );
            // Markers on about eight of the points, so they mark the series without hiding it.
            let every = (pts.len() / 8).max(1);
            for p in pts.iter().step_by(every) {
                marker(&mut out, s.marker, sx(p.0), sy(p.1));
            }
        }
        // The legend repeats each series' dash and marker, in a box over the plot.
        let rows = self.series.len() as f64;
        let widest = self
            .series
            .iter()
            .map(|s| s.label.chars().count())
            .max()
            .unwrap_or(0) as f64;
        let (lw, lh) = (60.0 + widest * 6.6, 10.0 + rows * 19.0);
        let lx = LEFT + pw - lw - 8.0;
        let ly = TOP + 8.0;
        let _ = writeln!(
            out,
            "<rect x=\"{lx:.1}\" y=\"{ly:.1}\" width=\"{lw:.1}\" height=\"{lh:.1}\" fill=\"#fff\" stroke=\"#000\" stroke-width=\"0.8\"/>"
        );
        for (i, s) in self.series.iter().enumerate() {
            let y = ly + 16.0 + i as f64 * 19.0;
            let dash = if s.dash.is_empty() {
                String::new()
            } else {
                format!(" stroke-dasharray=\"{}\"", s.dash)
            };
            let _ = writeln!(
                out,
                "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"#000\" stroke-width=\"1.6\"{dash}/>",
                lx + 8.0,
                y - 4.0,
                lx + 42.0,
                y - 4.0
            );
            marker(&mut out, s.marker, lx + 25.0, y - 4.0);
            let _ = writeln!(
                out,
                "<text x=\"{:.1}\" y=\"{:.1}\">{}</text>",
                lx + 50.0,
                y,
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

    fn chart(log_y: bool) -> Chart {
        Chart {
            title: "t".into(),
            x_label: "x".into(),
            y_label: "y".into(),
            log_y,
            series: vec![
                Series {
                    label: "a".into(),
                    points: vec![(0.0, 1.0), (1.0, 10.0), (2.0, 100.0)],
                    dash: "",
                    marker: Marker::Circle,
                },
                Series {
                    label: "b".into(),
                    points: vec![(0.0, 2.0), (1.0, f64::NAN), (2.0, 50.0)],
                    dash: "8 4",
                    marker: Marker::Square,
                },
            ],
        }
    }

    #[test]
    fn a_chart_uses_only_black_white_and_grey() {
        for log in [false, true] {
            let svg = chart(log).svg();
            for hex in svg.split('#').skip(1) {
                let code: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
                assert!(
                    ["fff", "000", "bbb"].contains(&code.as_str()),
                    "colour #{code}"
                );
            }
            assert!(svg.contains("stroke-dasharray"));
            assert!(svg.ends_with("</svg>\n"));
        }
    }

    #[test]
    fn nothing_to_plot_is_said() {
        let mut c = chart(true);
        c.series[0].points = vec![(0.0, -1.0)];
        c.series[1].points = vec![];
        assert!(c.svg().contains("no data to plot"));
    }
}
