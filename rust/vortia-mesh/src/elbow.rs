// SPDX-License-Identifier: GPL-3.0-or-later
//! The inside of a mixing elbow as a surface: a pipe that turns a right angle, with a thinner
//! pipe that joins it on the outside of the bend. Only the half with z ≥ 0 is made: the plane
//! z = 0 is one of symmetry.
//!
//! The bend's centre is the origin. The main pipe comes in along +x below it, turns, and goes out
//! along +y to its right; the side pipe comes up along +y. The surface is closed and has a named
//! piece for each opening, for the symmetry plane and for the wall of each pipe, so
//! [`crate::bodymesh::mesh_inside`] meshes it as it is.

use std::f64::consts::{FRAC_PI_2, PI};

use crate::error::{MeshError, Result};
use crate::stl::{Builder, Stl};

/// The pieces of the surface, in the order of its parts.
pub const ELBOW_PARTS: [&str; 6] = [
    "cold-inlet",
    "hot-inlet",
    "outlet",
    "symmetry",
    "wall",
    "wall-side",
];

/// The sizes of a mixing elbow, in one unit of length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixingElbow {
    /// The inner diameter of the main pipe and of the side pipe.
    pub diameter: f64,
    pub side_diameter: f64,
    /// The radius of the bend, at the middle of the main pipe.
    pub bend: f64,
    /// The straight run before the bend and after it.
    pub inlet: f64,
    pub outlet: f64,
    /// How far the axis of the side pipe is from the bend's centre along x.
    pub side_offset: f64,
    /// How far below the bend's centre the side pipe begins.
    pub side_start: f64,
}

impl Default for MixingElbow {
    /// The elbow of Ansys Fluent's first tutorial, in metres: pipes of 4 and 1 inches. The side
    /// pipe's sides meet the outside of the bend, of 8 inches, at 39.93° and 50.07° below the
    /// horizontal, and it begins 3 inches under the lower of the two points, as in the Gambit
    /// guide's drawing of the same elbow; it reaches the y = -9.1346 the tutorial's grid has.
    fn default() -> Self {
        let inch = 0.0254;
        Self {
            diameter: 4.0 * inch,
            side_diameter: inch,
            bend: 6.0 * inch,
            inlet: 8.0 * inch,
            outlet: 8.0 * inch,
            side_offset: 5.635 * inch,
            side_start: 9.1346 * inch,
        }
    }
}

type P = [f64; 3];

fn invalid<T>(message: &str) -> Result<T> {
    Err(MeshError::Invalid(message.into()))
}

/// The steps round half of a pipe, and those round the mouth of the side pipe.
const ROUND: usize = 60;
const BOX_ROUND: usize = 14;
const BOX_ALONG: usize = 20;
const RINGS: usize = 8;

impl MixingElbow {
    /// Sets one size by its name: `diameter`, `side-diameter`, `bend`, `inlet-length`,
    /// `outlet-length`, `side-offset` or `side-start`. False when it is not one of them.
    pub fn set(&mut self, name: &str, value: f64) -> bool {
        let size = match name {
            "diameter" => &mut self.diameter,
            "side-diameter" => &mut self.side_diameter,
            "bend" => &mut self.bend,
            "inlet-length" => &mut self.inlet,
            "outlet-length" => &mut self.outlet,
            "side-offset" => &mut self.side_offset,
            "side-start" => &mut self.side_start,
            _ => return false,
        };
        *size = value;
        true
    }

    fn check(&self) -> Result<()> {
        let all = [
            self.diameter,
            self.side_diameter,
            self.bend,
            self.inlet,
            self.outlet,
            self.side_offset,
            self.side_start,
        ];
        if all.iter().any(|v| !v.is_finite() || *v <= 0.0) {
            return invalid("every size of the elbow has to be above zero");
        }
        if self.bend <= 0.5 * self.diameter {
            return invalid("the bend is so tight that the pipe would cut itself");
        }
        if self.side_diameter >= 0.75 * self.diameter {
            return invalid("the side pipe has to be thinner than 0.75 of the main one");
        }
        let outer = self.bend + 0.5 * self.diameter;
        let (_, first) = self.mouth(PI)?;
        let (_, last) = self.mouth(0.0)?;
        if first < 0.06 || last > FRAC_PI_2 - 0.06 {
            return invalid("the side pipe has to join the main one within its bend");
        }
        if self.side_start <= 1.02 * outer {
            return invalid("the side pipe begins inside the main one: start it further down");
        }
        Ok(())
    }

    /// The point of the bend's wall at `turn` (0 where the bend begins, π/2 where it ends) and
    /// `round` (0 on the outside of the bend, π on the inside).
    fn on_bend(&self, turn: f64, round: f64) -> P {
        let r = 0.5 * self.diameter;
        let out = self.bend + r * round.cos();
        let z = if round <= 0.0 || round >= PI {
            0.0
        } else {
            r * round.sin()
        };
        let (x, y) = if turn <= 0.0 {
            (0.0, -out)
        } else if turn >= FRAC_PI_2 {
            (out, 0.0)
        } else {
            (out * turn.sin(), -out * turn.cos())
        };
        [x, y, z]
    }

    /// Where the side pipe's wall at `psi` (0 on its +x side, π on its -x side) meets the main
    /// pipe: the height, and the bend's turn there.
    fn mouth(&self, psi: f64) -> Result<(f64, f64)> {
        let [x, z] = self.side(psi);
        let r = 0.5 * self.diameter;
        let out = self.bend + (r * r - z * z).max(0.0).sqrt();
        if x <= 0.0 || x >= out {
            return invalid("the side pipe has to join the main one within its bend");
        }
        let y = -(out * out - x * x).sqrt();
        Ok((y, (x / out).asin()))
    }

    /// The side pipe's wall at `psi`, seen along its axis.
    fn side(&self, psi: f64) -> [f64; 2] {
        let r = 0.5 * self.side_diameter;
        if psi <= 0.0 {
            [self.side_offset + r, 0.0]
        } else if psi >= PI {
            [self.side_offset - r, 0.0]
        } else {
            [self.side_offset + r * psi.cos(), r * psi.sin()]
        }
    }

    /// The closed surface, with the pieces of [`ELBOW_PARTS`].
    pub fn surface(&self) -> Result<Stl> {
        self.check()?;
        let r = 0.5 * self.diameter;
        let round = |j: usize| {
            if j >= ROUND {
                PI
            } else {
                PI * j as f64 / ROUND as f64
            }
        };

        // The window of the bend that has the mouth in it, a few steps larger than the mouth.
        let step = PI / ROUND as f64;
        let (_, first) = self.mouth(PI)?;
        let (_, last) = self.mouth(0.0)?;
        let margin = 0.45 * (last - first) + 0.02;
        let (from, to) = ((first - margin).max(0.5 * first), {
            let end = last + margin;
            end.min(0.5 * (last + FRAC_PI_2))
        });
        let high = (0.5 * self.side_diameter / r).asin();
        let top = (((1.6 * high) / step).ceil() as usize).clamp(3, ROUND - 4);

        // The stations along the bend: even steps before, in and after the window.
        let even = |a: f64, b: f64, n: usize| {
            (0..=n).map(move |i| {
                if i == n {
                    b
                } else {
                    a + (b - a) * i as f64 / n as f64
                }
            })
        };
        let runs = |span: f64| ((span / 0.06).ceil() as usize).max(1);
        let before: Vec<f64> = even(0.0, from, runs(from)).collect();
        let window: Vec<f64> = even(from, to, BOX_ALONG).collect();
        let after: Vec<f64> = even(to, FRAC_PI_2, runs(FRAC_PI_2 - to)).collect();

        // The rows round the pipe, finer beside the window.
        let rows: Vec<f64> = (0..BOX_ROUND)
            .map(|k| round(top) * k as f64 / BOX_ROUND as f64)
            .chain((top..=ROUND).map(round))
            .collect();

        let mut b = Builder::default();
        let quad = |b: &mut Builder, p: [P; 4]| -> Result<()> {
            for t in [[p[0], p[1], p[2]], [p[0], p[2], p[3]]] {
                if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                    b.triangle(t)?;
                }
            }
            Ok(())
        };
        let at_inlet = |p: P| [-self.inlet, p[1], p[2]];
        let at_outlet = |p: P| [p[0], self.outlet, p[2]];
        let at_start = |psi: f64| {
            let [x, z] = self.side(psi);
            [x, -self.side_start, z]
        };
        let at_mouth = |psi: f64| -> Result<P> {
            let [x, z] = self.side(psi);
            Ok([x, self.mouth(psi)?.0, z])
        };

        // The rim of the window seen from the mouth: up its far side, back along its top and down
        // its near side, as the mouth is run with psi from 0 to π.
        let mut rim: Vec<(f64, f64)> = Vec::new();
        for k in 0..BOX_ROUND {
            rim.push((to, round(top) * k as f64 / BOX_ROUND as f64));
        }
        for &t in window.iter().rev() {
            rim.push((t, round(top)));
        }
        for k in (0..BOX_ROUND).rev() {
            rim.push((from, round(top) * k as f64 / BOX_ROUND as f64));
        }
        let steps = rim.len() - 1;
        let psi = |k: usize| {
            if k >= steps {
                PI
            } else {
                PI * k as f64 / steps as f64
            }
        };

        // The openings: fans from the outside of the bend.
        let half_disc = |b: &mut Builder, points: &[P]| -> Result<()> {
            let Some((&centre, rest)) = points.split_first() else {
                return Ok(());
            };
            for pair in rest.windows(2) {
                if let [p, q] = pair {
                    b.triangle([centre, *p, *q])?;
                }
            }
            Ok(())
        };
        b.part("cold-inlet");
        let ring: Vec<P> = rows
            .iter()
            .map(|&u| at_inlet(self.on_bend(0.0, u)))
            .collect();
        half_disc(&mut b, &ring)?;
        b.part("hot-inlet");
        let ring: Vec<P> = (0..=steps).map(|k| at_start(psi(k))).collect();
        half_disc(&mut b, &ring)?;
        b.part("outlet");
        let ring: Vec<P> = rows
            .iter()
            .map(|&u| at_outlet(self.on_bend(FRAC_PI_2, u)))
            .collect();
        half_disc(&mut b, &ring)?;

        // The symmetry plane: strips across the main pipe, and one down the side pipe.
        b.part("symmetry");
        let (inner, outer) = (|t: f64| self.on_bend(t, PI), |t: f64| self.on_bend(t, 0.0));
        quad(
            &mut b,
            [
                at_inlet(inner(0.0)),
                inner(0.0),
                outer(0.0),
                at_inlet(outer(0.0)),
            ],
        )?;
        for pair in before.windows(2).chain(after.windows(2)) {
            if let [s, t] = pair {
                quad(&mut b, [inner(*s), inner(*t), outer(*t), outer(*s)])?;
            }
        }
        quad(
            &mut b,
            [
                inner(FRAC_PI_2),
                at_outlet(inner(FRAC_PI_2)),
                at_outlet(outer(FRAC_PI_2)),
                outer(FRAC_PI_2),
            ],
        )?;
        // In the window the outer chain runs along the rings to the mouth, across it, and on.
        let mut chain: Vec<(f64, P)> = Vec::new();
        for m in 0..=RINGS {
            chain.push(self.ring_point(steps, m, &rim, psi(steps))?);
        }
        for m in (0..=RINGS).rev() {
            chain.push(self.ring_point(0, m, &rim, psi(0))?);
        }
        let (mut i, mut j) = (0, 0);
        while i + 1 < window.len() || j + 1 < chain.len() {
            let (s, c) = (
                window.get(i).copied().unwrap_or(to),
                chain.get(j).copied().unwrap_or_default(),
            );
            let next = chain.get(j + 1).copied();
            match (window.get(i + 1).copied(), next) {
                (Some(t), Some((u, _))) if t <= u => {
                    b.triangle([inner(s), inner(t), c.1])?;
                    i += 1;
                }
                (_, Some((_, q))) => {
                    b.triangle([inner(s), q, c.1])?;
                    j += 1;
                }
                (Some(t), None) => {
                    b.triangle([inner(s), inner(t), c.1])?;
                    i += 1;
                }
                (None, None) => break,
            }
        }
        quad(
            &mut b,
            [at_start(PI), at_mouth(PI)?, at_mouth(0.0)?, at_start(0.0)],
        )?;

        // The main pipe's wall. Round the window its rows are the window's own steps.
        b.part("wall");
        for (k, pair) in rows.windows(2).enumerate() {
            let [u, v] = pair else { continue };
            for (end, far) in [(0.0, &at_inlet as &dyn Fn(P) -> P), (FRAC_PI_2, &at_outlet)] {
                let (p, q) = (self.on_bend(end, *u), self.on_bend(end, *v));
                quad(&mut b, [far(p), p, q, far(q)])?;
            }
            for run in [&before, &after] {
                for s in run.windows(2) {
                    if let [s, t] = s {
                        quad(
                            &mut b,
                            [
                                self.on_bend(*s, *u),
                                self.on_bend(*t, *u),
                                self.on_bend(*t, *v),
                                self.on_bend(*s, *v),
                            ],
                        )?;
                    }
                }
            }
            if k >= BOX_ROUND {
                for s in window.windows(2) {
                    if let [s, t] = s {
                        quad(
                            &mut b,
                            [
                                self.on_bend(*s, *u),
                                self.on_bend(*t, *u),
                                self.on_bend(*t, *v),
                                self.on_bend(*s, *v),
                            ],
                        )?;
                    }
                }
            }
        }
        // The window itself, in rings from its rim to the mouth, and the side pipe from there.
        for k in 0..steps {
            for m in 0..RINGS {
                quad(
                    &mut b,
                    [
                        self.ring_point(k, m, &rim, psi(k))?.1,
                        self.ring_point(k, m + 1, &rim, psi(k))?.1,
                        self.ring_point(k + 1, m + 1, &rim, psi(k + 1))?.1,
                        self.ring_point(k + 1, m, &rim, psi(k + 1))?.1,
                    ],
                )?;
            }
        }
        b.part("wall-side");
        for k in 0..steps {
            quad(
                &mut b,
                [
                    at_start(psi(k)),
                    at_start(psi(k + 1)),
                    at_mouth(psi(k + 1))?,
                    at_mouth(psi(k))?,
                ],
            )?;
        }
        Ok(b.finish().facing_out())
    }

    /// The point of the window at step `k` round the mouth and ring `m` (0 on the window's rim,
    /// `RINGS` on the mouth), with the bend's turn there.
    fn ring_point(&self, k: usize, m: usize, rim: &[(f64, f64)], psi: f64) -> Result<(f64, P)> {
        let (t0, r0) = rim.get(k).copied().unwrap_or_default();
        let [x, z] = self.side(psi);
        let (y, t1) = self.mouth(psi)?;
        if m == 0 {
            return Ok((t0, self.on_bend(t0, r0)));
        }
        if m >= RINGS {
            return Ok((t1, [x, y, z]));
        }
        let r1 = (z / (0.5 * self.diameter)).asin();
        let s = m as f64 / RINGS as f64;
        let (t, r) = (t0 + s * (t1 - t0), r0 + s * (r1 - r0));
        Ok((t, self.on_bend(t, r)))
    }
}

#[cfg(test)]
mod tests;
