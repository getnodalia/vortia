// SPDX-License-Identifier: MIT OR Apache-2.0
//! An airfoil profile from a list of coordinates: the `.dat` files airfoil collections hand out,
//! in either order they use.
//!
//! *Selig*'s lists the points from the trailing edge over the upper surface to the leading edge
//! and back along the lower one. *Lednicer*'s gives how many points each surface has and then each
//! surface from the leading edge. The profile is put on the unit chord: the leading edge, the
//! point farthest from the trailing edge, at the origin and the trailing edge at (1, 0).

use std::path::Path;

use crate::airfoil::{SURFACE_POINTS, Surfaces};
use crate::error::{CaseError, Result};

/// The largest file read, in bytes, and the most points a surface may have.
const LARGEST_FILE: u64 = 1 << 20;
const MOST_POINTS: usize = 5000;
/// The fewest points that say what a surface looks like.
const FEWEST_POINTS: usize = 6;
/// The thickest trailing edge that is closed, as a fraction of the chord.
const OPEN_EDGE: f64 = 0.03;
/// Pieces the curve through the points is cut into to find where it passes each station.
const PIECES: usize = 4000;

/// The RAE 2822, the supercritical profile of the transonic wind-tunnel tests in AGARD AR-138.
/// The coordinates are published figures, as listed in the UIUC airfoil coordinates database.
const RAE_2822: &str = include_str!("../data/rae2822.dat");

type Point = (f64, f64);

/// A profile given by its points, on the unit chord.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    /// From the leading edge to the trailing edge.
    upper: Vec<Point>,
    lower: Vec<Point>,
    /// How far apart the two surfaces ended, as a fraction of the chord, before they were joined.
    pub open_edge: f64,
}

impl Profile {
    /// The RAE 2822.
    pub fn rae_2822() -> Result<Self> {
        Self::parse(RAE_2822, "RAE 2822")
    }

    /// Reads a file of coordinates.
    pub fn read(path: &Path) -> Result<Self> {
        let shown = path.display();
        let failed =
            |e: std::io::Error| CaseError::Invalid(format!("could not read '{shown}': {e}"));
        let size = std::fs::metadata(path).map_err(failed)?.len();
        if size > LARGEST_FILE {
            return Err(CaseError::Invalid(format!(
                "'{shown}' is too large for a list of airfoil coordinates"
            )));
        }
        let bytes = std::fs::read(path).map_err(failed)?;
        let name = path
            .file_stem()
            .map_or("airfoil".into(), |s| s.to_string_lossy());
        Self::parse(&String::from_utf8_lossy(&bytes), &name)
    }

    /// Reads the text of such a file. `name` is what the profile is called when the text does not
    /// say.
    pub fn parse(text: &str, name: &str) -> Result<Self> {
        let pair = |line: &str| -> Option<Point> {
            let mut words = line
                .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
                .filter(|w| !w.is_empty());
            let (x, y) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
            words.next().is_none().then_some((x, y))
        };
        let mut lines = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .peekable();
        let title = lines.next_if(|l| pair(l).is_none());
        let mut points = Vec::new();
        for line in lines {
            let Some((x, y)) = pair(line).filter(|(x, y)| x.is_finite() && y.is_finite()) else {
                // Comments and the numbers some lists end with say nothing of the shape.
                if points.is_empty() || line.starts_with(['#', '!', '%']) {
                    continue;
                }
                return Err(CaseError::Invalid(format!(
                    "'{}' is not a pair of airfoil coordinates",
                    line.chars().take(40).collect::<String>()
                )));
            };
            points.push((x, y));
            if points.len() > 2 * MOST_POINTS {
                return Err(CaseError::Invalid(format!(
                    "an airfoil may have {MOST_POINTS} points on a surface at most"
                )));
            }
        }
        let name = title
            .map(|t| t.trim_start_matches(['#', '!', '%']).trim())
            .filter(|t| !t.is_empty())
            .unwrap_or(name);
        let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
        let (upper, lower) = surfaces(points)?;
        Self::on_unit_chord(name, upper, lower)
    }

    /// Moves, turns and scales the two surfaces onto the unit chord and joins them behind.
    fn on_unit_chord(name: String, upper: Vec<Point>, lower: Vec<Point>) -> Result<Self> {
        let few = || {
            CaseError::Invalid(format!(
                "an airfoil needs at least {FEWEST_POINTS} points on each surface"
            ))
        };
        let (&(ux, uy), &(lx, ly)) = (upper.last().ok_or_else(few)?, lower.last().ok_or_else(few)?);
        let back = (0.5 * (ux + lx), 0.5 * (uy + ly));
        // The whole outline, from the upper trailing edge round the nose; its farthest point
        // from the trailing edge is the leading edge.
        let mut outline: Vec<Point> = upper.iter().rev().chain(&lower).copied().collect();
        outline.dedup_by(|a, b| distance(*a, *b) == 0.0);
        let nose = outline
            .iter()
            .enumerate()
            .max_by(|a, b| distance(*a.1, back).total_cmp(&distance(*b.1, back)))
            .map_or(0, |(i, _)| i);
        let front = outline.get(nose).copied().unwrap_or_default();
        let chord = distance(front, back);
        if !(chord > 0.0 && chord.is_finite()) {
            return Err(CaseError::Invalid("the airfoil has no length".into()));
        }
        let (c, s) = ((back.0 - front.0) / chord, (back.1 - front.1) / chord);
        for p in &mut outline {
            let (x, y) = ((p.0 - front.0) / chord, (p.1 - front.1) / chord);
            *p = (c * x + s * y, c * y - s * x);
        }
        let mut lower = outline.split_off(nose);
        let mut upper = outline;
        upper.push((0.0, 0.0));
        upper.reverse();
        if upper.len() < FEWEST_POINTS || lower.len() < FEWEST_POINTS {
            return Err(few());
        }
        // Each surface gives up its share of the gap, in proportion to how far back it is.
        let end = |side: &[Point]| side.last().map_or(0.0, |p| p.1);
        let open_edge = end(&upper) - end(&lower);
        if !(-1.0e-9..=OPEN_EDGE).contains(&open_edge) {
            return Err(CaseError::Invalid(format!(
                "the airfoil's trailing edge is {:.1} % of the chord thick; up to {:.0} % is closed",
                100.0 * open_edge,
                100.0 * OPEN_EDGE
            )));
        }
        for side in [&mut upper, &mut lower] {
            let (x, y) = side.last().copied().unwrap_or((1.0, 0.0));
            for p in side.iter_mut() {
                p.1 -= y * p.0 / x;
                p.0 /= x;
            }
        }
        let profile = Self {
            name,
            upper,
            lower,
            open_edge,
        };
        let (upper, lower) = profile.surfaces();
        let crossed = upper
            .iter()
            .zip(&lower)
            .skip(1)
            .take(SURFACE_POINTS - 1)
            .any(|(u, l)| u.1 <= l.1);
        if crossed {
            return Err(CaseError::Invalid(
                "the airfoil's upper surface is not above its lower one all along the chord".into(),
            ));
        }
        Ok(profile)
    }

    /// Both surfaces sampled where a NACA profile's are, along a smooth curve through the points
    /// that goes round the nose without a corner.
    pub(crate) fn surfaces(&self) -> Surfaces {
        let outline: Vec<Point> = self
            .upper
            .iter()
            .rev()
            .chain(self.lower.iter().skip(1))
            .copied()
            .collect();
        let curve = Curve::through(&outline);
        let nose = curve.length_to(self.upper.len() - 1);
        (
            sample(|s| curve.at(nose - s * nose)),
            sample(|s| curve.at(nose + s * (curve.length() - nose))),
        )
    }

    /// The largest thickness, as a fraction of the chord.
    pub fn thickness(&self) -> f64 {
        let (upper, lower) = self.surfaces();
        let pairs = upper.iter().zip(&lower);
        pairs.map(|(u, l)| u.1 - l.1).fold(0.0, f64::max)
    }
}

/// The two surfaces of a list, each from the leading edge to the trailing edge.
fn surfaces(points: Vec<Point>) -> Result<(Vec<Point>, Vec<Point>)> {
    let counts = points.first().copied().unwrap_or_default();
    let whole =
        |v: f64| (v > 1.5 && v.fract() == 0.0 && v <= MOST_POINTS as f64).then_some(v as usize);
    let (mut first, mut second) = match (whole(counts.0), whole(counts.1)) {
        // Lednicer's: how many points each surface has, then each from the nose.
        (Some(a), Some(b)) if points.len() == a + b + 1 => {
            let mut upper: Vec<Point> = points.into_iter().skip(1).collect();
            let lower = upper.split_off(a);
            (upper, lower)
        }
        // Selig's: one outline, which turns back where it is farthest from its ends.
        _ => {
            let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
                return Err(CaseError::Invalid(
                    "the file has no airfoil coordinates".into(),
                ));
            };
            let back = (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1));
            let nose = (0..points.len())
                .max_by(|&i, &j| {
                    let d = |k: usize| points.get(k).map_or(0.0, |&p| distance(p, back));
                    d(i).total_cmp(&d(j))
                })
                .unwrap_or(0);
            let mut upper = points;
            let lower = upper.get(nose..).unwrap_or_default().to_vec();
            upper.truncate(nose + 1);
            upper.reverse();
            (upper, lower)
        }
    };
    // Some lists go round the other way.
    let mean = |side: &[Point]| side.iter().map(|p| p.1).sum::<f64>() / side.len().max(1) as f64;
    if mean(&first) < mean(&second) {
        std::mem::swap(&mut first, &mut second);
    }
    Ok((first, second))
}

fn distance(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The points of one surface at the cosine-spaced stations of the chord, `curve` going from the
/// leading edge at 0 to the trailing edge at 1.
fn sample(curve: impl Fn(f64) -> Point) -> Vec<Point> {
    let mut out = Vec::with_capacity(SURFACE_POINTS + 1);
    out.push((0.0, 0.0));
    let (mut piece, mut before) = (1, curve(0.0));
    for i in 1..SURFACE_POINTS {
        let beta = std::f64::consts::PI * i as f64 / SURFACE_POINTS as f64;
        let x = 0.5 * (1.0 - beta.cos());
        let mut after = curve(piece as f64 / PIECES as f64);
        while after.0 < x && piece < PIECES {
            before = after;
            piece += 1;
            after = curve(piece as f64 / PIECES as f64);
        }
        let share = if after.0 > before.0 {
            ((x - before.0) / (after.0 - before.0)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        out.push(curve((piece as f64 - 1.0 + share) / PIECES as f64));
    }
    out.push((1.0, 0.0));
    out
}

/// A natural cubic spline through points, against the length of the straight lines between them.
struct Curve {
    lengths: Vec<f64>,
    points: Vec<Point>,
    /// The second derivative at each point.
    bend: Vec<Point>,
}

impl Curve {
    fn through(points: &[Point]) -> Self {
        let mut lengths = vec![0.0];
        let mut total = 0.0;
        for w in points.windows(2) {
            if let [a, b] = w {
                total += distance(*a, *b);
                lengths.push(total);
            }
        }
        // Thomas' algorithm on the tridiagonal system of the second derivatives, zero at the ends.
        let mut forward: Vec<(f64, Point)> = vec![(0.0, (0.0, 0.0))];
        for (s, p) in lengths.windows(3).zip(points.windows(3)) {
            let (&[s0, s1, s2], &[a, b, c]) = (s, p) else {
                continue;
            };
            let (h0, h1) = (s1 - s0, s2 - s1);
            let (ratio, before) = forward.last().copied().unwrap_or_default();
            let pivot = 2.0 * (h0 + h1) - h0 * ratio;
            let right = |a: f64, b: f64, c: f64, before: f64| {
                (6.0 * ((c - b) / h1 - (b - a) / h0) - h0 * before) / pivot
            };
            forward.push((
                h1 / pivot,
                (
                    right(a.0, b.0, c.0, before.0),
                    right(a.1, b.1, c.1, before.1),
                ),
            ));
        }
        let mut bend = vec![(0.0, 0.0)];
        for (ratio, (x, y)) in forward.into_iter().skip(1).rev() {
            let next = bend.last().copied().unwrap_or_default();
            bend.push((x - ratio * next.0, y - ratio * next.1));
        }
        bend.push((0.0, 0.0));
        bend.reverse();
        bend.truncate(points.len());
        Self {
            lengths,
            points: points.to_vec(),
            bend,
        }
    }

    fn length(&self) -> f64 {
        self.lengths.last().copied().unwrap_or(0.0)
    }

    fn length_to(&self, point: usize) -> f64 {
        self.lengths.get(point).copied().unwrap_or(0.0)
    }

    fn at(&self, s: f64) -> Point {
        let k = self
            .lengths
            .partition_point(|&l| l <= s)
            .clamp(1, self.lengths.len().max(2) - 1);
        let (Some(&s0), Some(&s1), Some(&a), Some(&b), Some(&u), Some(&v)) = (
            self.lengths.get(k - 1),
            self.lengths.get(k),
            self.points.get(k - 1),
            self.points.get(k),
            self.bend.get(k - 1),
            self.bend.get(k),
        ) else {
            return (0.0, 0.0);
        };
        let h = s1 - s0;
        let (p, q) = ((s1 - s) / h, (s - s0) / h);
        let value = |a: f64, b: f64, u: f64, v: f64| {
            p * a + q * b + ((p.powi(3) - p) * u + (q.powi(3) - q) * v) * h * h / 6.0
        };
        (value(a.0, b.0, u.0, v.0), value(a.1, b.1, u.1, v.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Airfoil;

    fn naca(digits: u32) -> Surfaces {
        let foil = Airfoil {
            naca: digits,
            ..Airfoil::default()
        };
        foil.surfaces().unwrap()
    }

    /// Every `step`-th sample of a NACA profile, as a list from the trailing edge over the top.
    fn selig(digits: u32, step: usize) -> String {
        let (upper, lower) = naca(digits);
        let mut text = format!("NACA {digits:04}\n");
        for (x, y) in upper
            .iter()
            .step_by(step)
            .rev()
            .chain(lower.iter().step_by(step).skip(1))
        {
            text += &format!("{x:.8} {y:.8}\n");
        }
        text
    }

    fn farthest(a: &Surfaces, b: &Surfaces) -> f64 {
        let gap = |a: &[Point], b: &[Point]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| distance(*a, *b))
                .fold(0.0, f64::max)
        };
        gap(&a.0, &b.0).max(gap(&a.1, &b.1))
    }

    #[test]
    fn forty_points_of_a_naca_profile_give_the_profile_back() {
        for digits in [12, 24] {
            let read = Profile::parse(&selig(digits, 4), "file").unwrap();
            assert_eq!(read.name, format!("NACA {digits:04}"));
            let off = farthest(&read.surfaces(), &naca(digits));
            assert!(off < 6.0e-5, "{digits}: {off:e}");
        }
        assert!((Profile::parse(&selig(12, 4), "").unwrap().thickness() - 0.12).abs() < 1e-4);
    }

    #[test]
    fn both_orders_and_both_directions_give_the_same_profile() {
        let (upper, lower) = naca(2412);
        let text = |sides: [&Vec<Point>; 2]| {
            let mut t = String::from("Lednicer's\n41. 41.\n\n");
            for side in sides {
                for (x, y) in side.iter().step_by(4) {
                    t += &format!(" {x:.8}  {y:.8}\n");
                }
                t.push('\n');
            }
            t
        };
        let selig = Profile::parse(&selig(2412, 4), "").unwrap().surfaces();
        for sides in [[&upper, &lower], [&lower, &upper]] {
            let lednicer = Profile::parse(&text(sides), "").unwrap().surfaces();
            assert!(farthest(&selig, &lednicer) < 1.0e-6);
        }
    }

    #[test]
    fn a_profile_in_millimetres_and_at_an_angle_is_put_on_the_unit_chord() {
        let (s, c) = 0.1_f64.sin_cos();
        let turned: String = selig(12, 4)
            .lines()
            .skip(1)
            .map(|l| {
                let v: Vec<f64> = l.split(' ').map(|w| w.parse().unwrap()).collect();
                let (x, y) = (300.0 * v[0], 300.0 * v[1]);
                format!("{},{}\n", 50.0 + c * x - s * y, 7.0 + s * x + c * y)
            })
            .collect();
        let read = Profile::parse(&turned, "part").unwrap();
        assert_eq!(read.name, "part");
        assert!(farthest(&read.surfaces(), &naca(12)) < 6.0e-5);
    }

    #[test]
    fn an_open_trailing_edge_is_closed_and_a_thick_one_refused() {
        let open = |gap: f64| {
            let (upper, lower) = naca(12);
            let up = upper
                .iter()
                .step_by(4)
                .rev()
                .map(|(x, y)| (x, y + 0.5 * gap * x));
            let low = lower
                .iter()
                .step_by(4)
                .skip(1)
                .map(|(x, y)| (x, y - 0.5 * gap * x));
            let text: String = up.chain(low).map(|(x, y)| format!("{x} {y}\n")).collect();
            Profile::parse(&text, "open")
        };
        let read = open(0.01).unwrap();
        assert!((read.open_edge - 0.01).abs() < 1e-9);
        assert!(farthest(&read.surfaces(), &naca(12)) < 5.0e-5);
        assert!(
            open(0.05)
                .unwrap_err()
                .to_string()
                .contains("trailing edge")
        );
    }

    #[test]
    fn what_is_not_a_profile_is_refused() {
        for text in [
            "",
            "name only",
            "a\n0 0\n",
            "a\n1 0\n0 0\n1 0\n",
            "a\n0 0\n0 0\n0 0\n0 0\n0 0\n0 0\n0 0\n",
            "a\n1 0\n0.5 nan\n0 0\n",
            "a\n1 0\n0.8 0.1\n0.6 0.1\nhello there\n",
        ] {
            assert!(Profile::parse(text, "x").is_err(), "{text:?}");
        }
    }

    #[test]
    fn the_rae_2822_has_its_published_thickness() {
        let rae = Profile::rae_2822().unwrap();
        assert!(
            (rae.thickness() - 0.121).abs() < 5.0e-4,
            "{}",
            rae.thickness()
        );
    }
}
