//! A field in colour over the plane of an axisymmetric case, mirrored about the axis, as an SVG
//! that needs nothing else to open: the colours are a picture inside it, the axes and the scale
//! are lines and text.

use std::fmt::Write as _;
use std::io::Write as _;

use flate2::{Compression, Crc, write::ZlibEncoder};
use vortia_core::Vec3;

use crate::case::Case;
use crate::curves::decades;
use crate::error::{PostError, Result};
use crate::report::escape;

/// Viridis (CC0), which reads in grey scale and for the common colour-vision deficiencies.
const VIRIDIS: [[u8; 3]; 7] = [
    [0x44, 0x01, 0x54],
    [0x41, 0x44, 0x87],
    [0x2a, 0x78, 0x8e],
    [0x22, 0xa8, 0x84],
    [0x7a, 0xd1, 0x51],
    [0xbd, 0xdf, 0x26],
    [0xfd, 0xe7, 0x25],
];
/// The entries of the palette that are colours; the last one is what no cell covers.
const COLOURS: u16 = 255;
const NOTHING: u8 = 255;

/// The part of the plane a map shows, from the axis outwards (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub from: f64,
    pub to: f64,
    pub radius: f64,
}

/// What a map says around the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct MapText {
    pub title: String,
    pub along: String,
    pub across: String,
    /// The colours go by powers of ten, for a quantity that changes by many times.
    pub logarithmic: bool,
}

/// Longest sides of the picture, in dots.
const WIDE: f64 = 1200.0;
const HIGH: f64 = 900.0;

fn colour(k: u8) -> [u8; 3] {
    let t = f64::from(k) / f64::from(COLOURS - 1) * (VIRIDIS.len() - 1) as f64;
    let i = (t.floor() as usize).min(VIRIDIS.len() - 2);
    let w = t - i as f64;
    let (Some(a), Some(b)) = (VIRIDIS.get(i), VIRIDIS.get(i + 1)) else {
        return [0; 3];
    };
    let mut out = [0; 3];
    for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
        *o = (f64::from(*a) + w * (f64::from(*b) - f64::from(*a))).round() as u8;
    }
    out
}

impl Case {
    /// The map of `values`, one a cell, over `window`.
    pub fn map_svg(&self, values: &[f64], window: Window, text: &MapText) -> Result<String> {
        let (length, radius) = (window.to - window.from, window.radius);
        if !(length > 0.0 && length.is_finite() && radius > 0.0 && radius.is_finite()) {
            return Err(PostError::Invalid(
                "a map needs a window with a size".into(),
            ));
        }
        if values.len() != self.mesh.n_cells() {
            return Err(PostError::Invalid(format!(
                "the map has {} values for {} cells",
                values.len(),
                self.mesh.n_cells()
            )));
        }
        let dot = (length / WIDE).max(2.0 * radius / HIGH);
        let columns = ((length / dot).round() as usize).clamp(1, WIDE as usize);
        // Half of the picture; the other half is its reflection.
        let rows = ((radius / dot).round() as usize).clamp(1, HIGH as usize / 2);

        // The cell under the middle of each dot, by the middle plane of the wedge.
        let mut under: Vec<Option<usize>> = vec![None; columns * rows];
        let middle = Vec3::new(0.0, 0.0, 1.0);
        for polygon in self.slice(Vec3::default(), middle)? {
            let points: Vec<(f64, f64)> = polygon
                .points
                .iter()
                .map(|p| ((p.x - window.from) / dot - 0.5, p.y / dot - 0.5))
                .collect();
            let low = points.iter().fold(f64::INFINITY, |m, p| m.min(p.1));
            let high = points.iter().fold(f64::NEG_INFINITY, |m, p| m.max(p.1));
            let mut row = low.max(0.0).ceil();
            while row <= high && row < rows as f64 {
                if let Some((from, to)) = crossing(&points, row) {
                    let mut column = from.max(0.0).ceil();
                    while column <= to && column < columns as f64 {
                        let at = row as usize * columns + column as usize;
                        if let Some(slot) = under.get_mut(at) {
                            *slot = Some(polygon.cell);
                        }
                        column += 1.0;
                    }
                }
                row += 1.0;
            }
        }

        let level = |c: usize| {
            values
                .get(c)
                .map(|v| if text.logarithmic { v.log10() } else { *v })
                .filter(|v| v.is_finite())
        };
        let shown = under.iter().flatten().filter_map(|&c| level(c));
        let (low, high) = shown.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
            (a.min(v), b.max(v))
        });
        if low > high {
            return Err(PostError::Invalid(
                "the window of the map is outside the domain".into(),
            ));
        }
        let span = (high - low).max(f64::MIN_POSITIVE);
        let index = |cell: &Option<usize>| {
            cell.and_then(level).map_or(NOTHING, |v| {
                (((v - low) / span) * f64::from(COLOURS - 1))
                    .round()
                    .clamp(0.0, f64::from(COLOURS - 1)) as u8
            })
        };
        let half: Vec<Vec<u8>> = under
            .chunks(columns)
            .map(|row| row.iter().map(index).collect())
            .collect();
        let lines: Vec<&[u8]> = half
            .iter()
            .rev()
            .chain(half.iter())
            .map(Vec::as_slice)
            .collect();
        let picture = png(columns, &lines)?;
        Ok(drawing(
            &picture,
            window,
            (low, high),
            (columns, 2 * rows),
            text,
        ))
    }
}

/// Where the horizontal line at `y` enters and leaves a convex polygon.
fn crossing(points: &[(f64, f64)], y: f64) -> Option<(f64, f64)> {
    let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        if (a.1 - y) * (b.1 - y) > 0.0 {
            continue;
        }
        let ends = if a.1 == b.1 {
            [a.0, b.0]
        } else {
            [a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1); 2]
        };
        for x in ends {
            from = from.min(x);
            to = to.max(x);
        }
    }
    (from <= to).then_some((from, to))
}

/// A PNG of palette entries, the last of them transparent.
fn png(width: usize, lines: &[&[u8]]) -> Result<Vec<u8>> {
    let failed = |e: std::io::Error| PostError::Invalid(format!("could not write the map: {e}"));
    let size = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        let mut crc = Crc::new();
        crc.update(name);
        crc.update(data);
        out.extend(size(data.len()));
        out.extend(name);
        out.extend(data);
        out.extend(crc.sum().to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend(size(width));
    head.extend(size(lines.len()));
    // Eight bits an entry, a palette, and the only compression, filter and order there are.
    head.extend([8, 3, 0, 0, 0]);
    chunk(b"IHDR", &head);
    let mut palette: Vec<u8> = (0..NOTHING).flat_map(colour).collect();
    palette.extend([255, 255, 255]);
    chunk(b"PLTE", &palette);
    let mut clear = vec![255; usize::from(COLOURS)];
    clear.push(0);
    chunk(b"tRNS", &clear);
    let mut squeezed = ZlibEncoder::new(Vec::new(), Compression::default());
    for line in lines {
        squeezed.write_all(&[0]).map_err(failed)?;
        squeezed.write_all(line).map_err(failed)?;
    }
    chunk(b"IDAT", &squeezed.finish().map_err(failed)?);
    chunk(b"IEND", &[]);
    Ok(out)
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let bits = (0..3).fold(0u32, |sum, i| {
            sum << 8 | u32::from(three.get(i).copied().unwrap_or(0))
        });
        for k in 0..4 {
            let letter = LETTERS
                .get((bits >> (18 - 6 * k) & 63) as usize)
                .copied()
                .unwrap_or(b'A');
            out.push(if k <= three.len() {
                char::from(letter)
            } else {
                '='
            });
        }
    }
    out
}

/// Round values inside `low..=high`, about `count` of them.
pub(crate) fn ticks(low: f64, high: f64, count: f64) -> Vec<f64> {
    let raw = (high - low) / count;
    if !(raw.is_finite() && raw > 0.0) {
        return vec![low];
    }
    let size = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .iter()
        .map(|m| m * size)
        .find(|s| *s >= raw * (1.0 - 1.0e-9))
        .unwrap_or(raw);
    let first = (low / step - 1.0e-9).ceil();
    (0..64)
        .map(|k| (first + f64::from(k)) * step)
        .take_while(|v| *v <= high + 1.0e-9 * step)
        .collect()
}

pub(crate) fn number(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1.0e7 || v.abs() < 1.0e-3) {
        return format!("{v:.2e}");
    }
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

fn drawing(
    picture: &[u8],
    window: Window,
    range: (f64, f64),
    dots: (usize, usize),
    text: &MapText,
) -> String {
    let (left, top, bar) = (86.0, 58.0, 150.0);
    let (w, h) = (dots.0 as f64 * 0.75, dots.1 as f64 * 0.75);
    let (width, height) = (left + w + bar, top + h + 66.0);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width:.0}\" height=\"{height:.0}\" viewBox=\"0 0 {width:.0} {height:.0}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"14\" fill=\"#1d2733\">\n\
         <rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>\n\
         <text x=\"{left}\" y=\"32\" font-size=\"18\" font-weight=\"bold\">{}</text>\n\
         <image x=\"{left}\" y=\"{top}\" width=\"{w}\" height=\"{h}\" href=\"data:image/png;base64,{}\"/>\n",
        escape(&text.title),
        base64(picture)
    );
    let line = |out: &mut String, x1: f64, y1: f64, x2: f64, y2: f64| {
        let _ = writeln!(
            out,
            "<line x1=\"{x1:.1}\" y1=\"{y1:.1}\" x2=\"{x2:.1}\" y2=\"{y2:.1}\" stroke=\"#5b6672\"/>"
        );
    };
    let word = |out: &mut String, x: f64, y: f64, anchor: &str, what: &str| {
        let _ = writeln!(
            out,
            "<text x=\"{x:.1}\" y=\"{y:.1}\" text-anchor=\"{anchor}\">{}</text>",
            escape(what)
        );
    };
    let bottom = top + h;
    line(&mut out, left, bottom, left + w, bottom);
    line(&mut out, left, top, left, bottom);
    for t in ticks(window.from, window.to, 8.0) {
        let x = left + (t - window.from) / (window.to - window.from) * w;
        line(&mut out, x, bottom, x, bottom + 6.0);
        word(&mut out, x, bottom + 22.0, "middle", &number(t));
    }
    for t in ticks(-window.radius, window.radius, 6.0) {
        let y = top + (window.radius - t) / (2.0 * window.radius) * h;
        line(&mut out, left - 6.0, y, left, y);
        word(&mut out, left - 10.0, y + 5.0, "end", &number(t.abs()));
    }
    word(
        &mut out,
        left + w / 2.0,
        height - 16.0,
        "middle",
        &text.along,
    );
    let _ = writeln!(
        out,
        "<text transform=\"translate(22 {:.1}) rotate(-90)\" text-anchor=\"middle\">{}</text>",
        top + h / 2.0,
        escape(&text.across)
    );

    // The scale, from the lowest value at the bottom to the highest.
    out.push_str("<defs><linearGradient id=\"scale\" x1=\"0\" y1=\"1\" x2=\"0\" y2=\"0\">");
    let last = (VIRIDIS.len() - 1) as f64;
    for (i, [r, g, b]) in VIRIDIS.iter().enumerate() {
        let _ = write!(
            out,
            "<stop offset=\"{:.4}\" stop-color=\"rgb({r},{g},{b})\"/>",
            i as f64 / last
        );
    }
    let x = left + w + 28.0;
    let _ = writeln!(
        out,
        "</linearGradient></defs>\n<rect x=\"{x:.1}\" y=\"{top}\" width=\"18\" height=\"{h}\" fill=\"url(#scale)\"/>"
    );
    let (low, high) = range;
    if high > low {
        let levels = if text.logarithmic {
            decades(low, high)
        } else {
            ticks(low, high, 8.0)
                .into_iter()
                .map(|t| (t, number(t)))
                .collect()
        };
        for (at, what) in levels {
            let y = bottom - (at - low) / (high - low) * h;
            line(&mut out, x + 18.0, y, x + 23.0, y);
            word(&mut out, x + 28.0, y + 5.0, "start", &what);
        }
    }
    out.push_str("</svg>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letters_are_those_of_base64() {
        for (data, text) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(data.as_bytes()), text);
        }
    }

    #[test]
    fn a_line_crosses_a_triangle_where_it_should() {
        let triangle = [(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)];
        assert_eq!(crossing(&triangle, 1.0), Some((0.0, 3.0)));
        assert_eq!(crossing(&triangle, 0.0), Some((0.0, 4.0)));
        assert_eq!(crossing(&triangle, 5.0), None);
    }

    #[test]
    fn a_scale_has_round_numbers() {
        assert_eq!(
            ticks(0.0, 1.0, 5.0),
            vec![0.0, 0.2, 0.4, 0.6000000000000001, 0.8, 1.0]
        );
        assert_eq!(ticks(3.0, 3.0, 5.0), vec![3.0]);
        assert_eq!(number(0.6000000000000001), "0.6");
    }
}
