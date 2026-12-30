//! Conjugate gradients preconditioned by an algebraic multigrid, for symmetric matrices such as
//! the pressure's.
//!
//! An incomplete factorisation carries a correction one row of cells at a time, so the iterations
//! grow with the cells along the domain. Multigrid removes the smooth part of the error on
//! coarser and coarser systems, and the iterations hardly grow. The coarse systems come from the
//! matrix alone, so any mesh will do.
//!
//! Written from the published method: aggregates of up to four cells, made by pairing each one
//! twice with its strongest neighbour, one Gauss–Seidel sweep down and one up, and on each coarse
//! level up to two steps of a flexible conjugate gradient (the K-cycle), which make plain
//! aggregation independent of the mesh size. The larger levels are cut into ranges of rows that
//! threads take in turn: a sweep takes what other ranges hold as it was before it. Cells pair
//! inside much longer ranges, because one whose strongest neighbour is out of reach stays alone
//! and the coarse levels keep too many rows. The cuts depend on the size of the level, never on
//! the threads.
//!
//! Y. Notay, "An aggregation-based algebraic multigrid method", Electronic Transactions on
//! Numerical Analysis 37 (2010) 123–146.

use crate::error::{FvError, Result};
use crate::ldu::LduMatrix;
use crate::par;
use crate::solve::{Controls, Performance, difference, pcg_dic};
use crate::team::{Member, Shared, dot, read, sum_mag, together, write};

/// A system this small is solved directly.
const DIRECT: usize = 48;
/// The largest one solved directly when the coarsening stops early.
const DIRECT_LIMIT: usize = 512;
/// A level that keeps more than this share of its rows is not worth its cost.
const STALL: f64 = 0.8;
/// A neighbour joins a cell only if it pulls on it at least this much of what the strongest does.
const STRONG: f64 = 0.25;
/// A coarse level takes a second step unless the first left less than this share of its residual.
const ENOUGH: f64 = 0.25;
/// Sweeps that stand for the last level when it is too large to solve directly.
const LAST_SWEEPS: usize = 8;
/// A level with fewer rows than this is one range.
const WHOLE: usize = 1024;
/// Rows in each range of a larger one: an eighth of it, between these.
const SMALLEST: usize = 256;
const RANGE: usize = 1024;
/// Rows in each range whose cells pair with each other; a level under twice as many is one.
const PAIRING: usize = 8192;
/// No cell: what fills the places a smaller group leaves.
const NONE: u32 = u32::MAX;

/// A cell and the one that goes with it, or [`NONE`].
type Pair = (u32, u32);

/// The off-diagonal part of some rows: the columns and the values, and the lengths of the rows.
type Part = (Vec<u32>, Vec<f64>, Vec<usize>);

/// A symmetric matrix by rows, with a positive diagonal.
#[derive(Debug, Clone, Default)]
struct Rows {
    diag: Vec<f64>,
    /// Where each row starts in `cols` and `values`, and the end of the last one.
    starts: Vec<usize>,
    cols: Vec<u32>,
    values: Vec<f64>,
}

impl Rows {
    /// The matrix times `sign`: the cells before each one, then the cells after it.
    fn from_ldu(m: &LduMatrix, sign: f64) -> Self {
        let (l, u) = (m.l(), m.u());
        let ranges = m.cells.blocks().iter().map(|b| b.cells.clone()).collect();
        let parts = par::tasks(ranges, |cells: std::ops::Range<usize>| {
            let (mut cols, mut values) = (Vec::new(), Vec::new());
            let mut lengths = Vec::with_capacity(cells.len());
            cols.reserve(6 * cells.len());
            values.reserve(6 * cells.len());
            for c in cells {
                let from = cols.len();
                let mut put = |f: usize, side: &[usize]| {
                    if let (Some(&to), Some(&v)) = (side.get(f), m.upper.get(f)) {
                        cols.push(to as u32);
                        values.push(sign * v);
                    }
                };
                m.cells.neighboured(c).iter().for_each(|&f| put(f, l));
                m.cells.owned(c).for_each(|f| put(f, u));
                lengths.push(cols.len() - from);
            }
            (cols, values, lengths)
        });
        Self::joined(m.diag.iter().map(|d| sign * d).collect(), parts)
    }

    /// The rows of `parts`, one after another.
    fn joined(diag: Vec<f64>, parts: Vec<Part>) -> Self {
        let mut starts = Vec::with_capacity(diag.len() + 1);
        let mut total = 0;
        starts.push(0);
        for n in parts.iter().flat_map(|(_, _, lengths)| lengths) {
            total += n;
            starts.push(total);
        }
        let (mut cols, mut values) = (vec![0u32; total], vec![0.0; total]);
        let sizes = || parts.iter().map(|(cols, _, _)| cols.len());
        let to = par::split(&mut cols, sizes()).into_iter();
        let work = to.zip(par::split(&mut values, sizes())).zip(&parts);
        par::tasks(work.collect(), |((cols, values), part)| {
            cols.copy_from_slice(&part.0);
            values.copy_from_slice(&part.1);
        });
        Self {
            diag,
            starts,
            cols,
            values,
        }
    }

    /// Rows in each range the level is cut into.
    fn cut(&self) -> usize {
        if self.len() < WHOLE {
            self.len().max(1)
        } else {
            (self.len() / 8).clamp(SMALLEST, RANGE)
        }
    }

    fn len(&self) -> usize {
        self.diag.len()
    }

    /// The neighbours of row `i` and what they pull with.
    fn row(&self, i: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        let from = self.starts.get(i).copied().unwrap_or(0);
        let to = self.starts.get(i + 1).copied().unwrap_or(from);
        let cols = self.cols.get(from..to).unwrap_or_default();
        let values = self.values.get(from..to).unwrap_or_default();
        cols.iter().zip(values).map(|(&c, &v)| (c as usize, v))
    }

    /// `y = A x`. The members' own shares; `x` has to be there and they do not wait.
    fn mul(&self, x: &Shared, y: &Shared, me: &Member<'_>) {
        me.ranges(self.len(), self.cut(), |_, range| {
            let own = x.part(range.clone()).iter().zip(y.part(range.clone()));
            let diag = self.diag.get(range.clone()).unwrap_or_default();
            for (i, (&d, (xi, yi))) in range.zip(diag.iter().zip(own)) {
                let mut sum = d * read(xi);
                for (c, v) in self.row(i) {
                    sum += v * x.at(c);
                }
                write(yi, sum);
            }
        });
    }

    /// What stands for the last level when it is too large to solve directly, from zero.
    fn sweeps(&self, b: &Shared, x: &Shared) {
        let n = self.len();
        (0..n).for_each(|i| x.set(i, 0.0));
        for _ in 0..LAST_SWEEPS {
            for i in (0..n).chain((0..n).rev()) {
                let mut sum = b.at(i);
                for (c, v) in self.row(i) {
                    sum -= v * x.at(c);
                }
                x.set(i, sum / at(&self.diag, i));
            }
        }
    }

    /// A Gauss–Seidel sweep down the rows of each range, from zero.
    fn sweep_down(&self, b: &Shared, x: &Shared, me: &Member<'_>) {
        me.ranges(self.len(), self.cut(), |_, range| {
            let first = range.start;
            for i in range {
                // What this range has done so far; the rest is still zero.
                let done = x.part(first..i);
                let mut sum = b.at(i);
                for (c, v) in self.row(i) {
                    // A cell before the range wraps to an index far past its end.
                    if let Some(xc) = done.get(c.wrapping_sub(first)) {
                        sum -= v * read(xc);
                    }
                }
                x.set(i, sum / at(&self.diag, i));
            }
        });
    }

    /// A Gauss–Seidel sweep up the rows of each range; `before` is what `x` is as it starts.
    fn sweep_up(&self, b: &Shared, x: &Shared, before: &Shared, me: &Member<'_>) {
        me.ranges(self.len(), self.cut(), |_, range| {
            let here = x.part(range.clone());
            let first = range.start;
            for i in range.rev() {
                let mut sum = b.at(i);
                for (c, v) in self.row(i) {
                    let xc = here.get(c.wrapping_sub(first));
                    sum -= v * xc.map_or_else(|| before.at(c), read);
                }
                x.set(i, sum / at(&self.diag, i));
            }
        });
    }

    /// Pairs each cell with the free neighbour of its range that pulls hardest on it: the pair of
    /// each cell, the pairs, the matrix they make, and how many each range made. `ranges` holds
    /// the length of each range.
    fn paired(&self, ranges: &[usize]) -> (Vec<u32>, Vec<Pair>, Self, Vec<usize>) {
        let mut pair = vec![NONE; self.len()];
        let mut first = 0;
        let work = par::split(&mut pair, ranges.iter().copied())
            .into_iter()
            .map(|p| {
                let from = first;
                first += p.len();
                (from, p)
            })
            .collect();
        // Numbered from zero in each range, for now.
        let made = par::tasks(work, |(from, pair): (usize, &mut [u32])| {
            let mut members: Vec<Pair> = Vec::with_capacity(pair.len() / 2 + 1);
            for i in 0..pair.len() {
                if pair.get(i) != Some(&NONE) {
                    continue;
                }
                let (mut strongest, mut best) = (0.0, None);
                let mut pull = 0.0;
                for (c, v) in self.row(from + i) {
                    strongest = f64::max(strongest, -v);
                    let c = c.wrapping_sub(from);
                    if -v > pull && pair.get(c) == Some(&NONE) {
                        (pull, best) = (-v, Some(c));
                    }
                }
                let mate = best.filter(|_| pull >= STRONG * strongest);
                let number = members.len() as u32;
                for c in std::iter::once(i).chain(mate) {
                    if let Some(p) = pair.get_mut(c) {
                        *p = number;
                    }
                }
                members.push(((from + i) as u32, mate.map_or(NONE, |c| (from + c) as u32)));
            }
            members
        });
        let counts: Vec<usize> = made.iter().map(Vec::len).collect();
        let mut first = 0;
        let numbers: Vec<usize> = counts
            .iter()
            .map(|n| {
                first += n;
                first - n
            })
            .collect();
        let total = first;
        let work = par::split(&mut pair, ranges.iter().copied());
        par::tasks(
            work.into_iter().zip(&numbers).collect(),
            |(pair, &first)| {
                for p in pair {
                    *p += first as u32;
                }
            },
        );
        let pair = pair;
        let parts = par::tasks(made.iter().zip(&numbers).collect(), |(members, &first)| {
            self.gathered(&pair, members, first, total)
        });
        let (diags, parts): (Vec<Vec<f64>>, Vec<Part>) = parts.into_iter().unzip();
        let coarse = Self::joined(diags.concat(), parts);
        (pair, made.concat(), coarse, counts)
    }

    /// The rows the pairs `members`, numbered from `first`, make: diagonals and the rest.
    fn gathered(
        &self,
        pair: &[u32],
        members: &[Pair],
        first: usize,
        total: usize,
    ) -> (Vec<f64>, Part) {
        let mut diags = Vec::with_capacity(members.len());
        let mut lengths = Vec::with_capacity(members.len());
        let (mut cols, mut values): (Vec<u32>, Vec<f64>) = (Vec::new(), Vec::new());
        cols.reserve(6 * members.len());
        values.reserve(6 * members.len());
        // Where each neighbour of the row being made is in `cols`.
        let mut place = vec![u32::MAX; total];
        for (row, &(one, other)) in members.iter().enumerate() {
            let from = cols.len();
            let mut diag = 0.0;
            for i in [one, other].into_iter().filter(|&i| i != NONE) {
                let i = i as usize;
                diag += self.diag.get(i).copied().unwrap_or(0.0);
                for (c, v) in self.row(i) {
                    let to = pair.get(c).copied().unwrap_or(0);
                    if to as usize == first + row {
                        diag += v;
                        continue;
                    }
                    let Some(at) = place.get_mut(to as usize) else {
                        continue;
                    };
                    let known = (*at != u32::MAX).then_some(*at as usize);
                    match known.filter(|&k| k >= from).and_then(|k| values.get_mut(k)) {
                        Some(x) => *x += v,
                        None => {
                            *at = cols.len() as u32;
                            cols.push(to);
                            values.push(v);
                        }
                    }
                }
            }
            diags.push(diag);
            lengths.push(cols.len() - from);
        }
        (diags, (cols, values, lengths))
    }
}

/// The factors `L D Lᵀ` of a small system, row by row.
#[derive(Debug, Clone)]
struct Direct {
    n: usize,
    /// `L` below the diagonal, `1/D` on it; a direction the system says nothing about has zero.
    factors: Vec<f64>,
}

impl Direct {
    fn new(m: &Rows) -> Self {
        let n = m.len();
        let mut a = vec![0.0; n * n];
        for i in 0..n {
            for (c, v) in m.row(i).chain(m.diag.get(i).map(|&d| (i, d))) {
                if let Some(x) = a.get_mut(i * n + c) {
                    *x += v;
                }
            }
        }
        let mut done: Vec<f64> = Vec::with_capacity(n * n);
        // `L_ik D_k` of the row being made.
        let mut scaled = vec![0.0; n];
        for (i, row) in a.chunks_exact(n.max(1)).enumerate() {
            let full = m.diag.get(i).copied().unwrap_or(0.0);
            let mut pivot = full;
            let mut made = vec![0.0; n];
            for (k, &v) in row.iter().enumerate().take(i) {
                let above = done.get(k * n..k * n + k).unwrap_or_default();
                let known: f64 = above.iter().zip(&scaled).map(|(l, s)| l * s).sum();
                let s = v - known;
                let l = s * done.get(k * n + k).copied().unwrap_or(0.0);
                pivot -= l * s;
                if let (Some(x), Some(y)) = (scaled.get_mut(k), made.get_mut(k)) {
                    (*x, *y) = (s, l);
                }
            }
            if let Some(x) = made.get_mut(i) {
                *x = if pivot > 1e-12 * full {
                    1.0 / pivot
                } else {
                    0.0
                };
            }
            done.extend(made);
        }
        Self { n, factors: done }
    }

    fn solve(&self, b: &Shared, answer: &Shared) {
        let n = self.n;
        let mut x: Vec<f64> = (0..n).map(|i| b.at(i)).collect();
        for (i, row) in self.factors.chunks_exact(n.max(1)).enumerate() {
            let known: f64 = row.iter().zip(x.iter()).take(i).map(|(l, x)| l * x).sum();
            if let Some(xi) = x.get_mut(i) {
                *xi -= known;
            }
        }
        for (i, row) in self.factors.chunks_exact(n.max(1)).enumerate() {
            if let (Some(xi), Some(d)) = (x.get_mut(i), row.get(i)) {
                *xi *= d;
            }
        }
        for (i, row) in self.factors.chunks_exact(n.max(1)).enumerate().rev() {
            let xi = x.get(i).copied().unwrap_or(0.0);
            for (x, l) in x.iter_mut().zip(row).take(i) {
                *x -= l * xi;
            }
        }
        for (i, x) in x.into_iter().enumerate() {
            answer.set(i, x);
        }
    }
}

/// One level: its system, how its cells go together into the next one, and room to work in.
#[derive(Debug, Default)]
struct Level {
    rows: Rows,
    /// The cell of the next level each cell goes to; empty on the last one.
    group: Vec<u32>,
    /// The cells each cell of the next level is made of, and [`NONE`] in the places left.
    makes: Vec<[u32; 4]>,
    direct: Option<Direct>,
    /// The residual after the first sweep, then what the second one starts from.
    left: Shared,
    /// What this level is asked and what it answers.
    asked: Shared,
    answer: Shared,
    /// The two steps of the conjugate gradient: a direction and what the matrix makes of it.
    first: (Shared, Shared),
    second: (Shared, Shared),
}

impl Level {
    fn new(rows: Rows) -> Self {
        let zeros = || Shared::zeros(rows.len());
        Self {
            group: Vec::new(),
            makes: Vec::new(),
            direct: None,
            left: zeros(),
            asked: zeros(),
            answer: zeros(),
            first: (zeros(), zeros()),
            second: (zeros(), zeros()),
            rows,
        }
    }
}

/// The levels of a matrix, the finest first.
fn levels(finest: Rows) -> Vec<Level> {
    let mut levels = vec![Level::new(finest)];
    while let Some(level) = levels.last_mut() {
        let n = level.rows.len();
        if n <= DIRECT {
            break;
        }
        let cut = if n < 2 * PAIRING { n } else { PAIRING };
        let ranges: Vec<usize> = (0..n).step_by(cut).map(|c| cut.min(n - c)).collect();
        let (pairs, twos, half, halves) = level.rows.paired(&ranges);
        let (fours, both, quarter, _) = half.paired(&halves);
        if quarter.len() as f64 > STALL * n as f64 {
            break;
        }
        level.group = par::map(n, |c| {
            let pair = pairs.get(c).copied().unwrap_or(0);
            fours.get(pair as usize).copied().unwrap_or(0)
        });
        level.makes = par::of(&both, |&(one, other)| {
            let two = |k: u32| twos.get(k as usize).copied().unwrap_or((NONE, NONE));
            let ((a, b), (c, d)) = (two(one), two(other));
            [a, b, c, d]
        });
        levels.push(Level::new(quarter));
    }
    if let Some(last) = levels.last_mut().filter(|l| l.rows.len() <= DIRECT_LIMIT) {
        last.direct = Some(Direct::new(&last.rows));
    }
    levels
}

fn at(v: &[f64], i: usize) -> f64 {
    v.get(i).copied().unwrap_or(0.0)
}

/// One cycle from the first of `levels` down and back: `z ≈ A⁻¹ r`. Every member has `z` when it
/// returns.
fn cycle(levels: &[Level], r: &Shared, z: &Shared, me: &Member<'_>) {
    let Some((level, coarser)) = levels.split_first() else {
        return;
    };
    let rows = &level.rows;
    let (n, cut) = (rows.len(), rows.cut());
    let Some(next) = coarser.first() else {
        me.one(|_| match &level.direct {
            Some(direct) => direct.solve(r, z),
            None => rows.sweeps(r, z),
        });
        return;
    };
    rows.sweep_down(r, z, me);
    me.wait();
    rows.mul(z, &level.left, me);
    me.wait();
    me.ranges(next.rows.len(), next.rows.cut(), |_, range| {
        for (g, cells) in range
            .clone()
            .zip(level.makes.get(range).unwrap_or_default())
        {
            let cells = cells.iter().filter(|&&c| c != NONE);
            let left = cells.map(|&c| r.at(c as usize) - level.left.at(c as usize));
            next.asked.set(g, left.sum());
        }
    });
    me.wait();
    if next.rows.len() < WHOLE {
        me.one(|me| steps(coarser, me));
    } else {
        steps(coarser, me);
    }
    me.ranges(n, cut, |_, range| {
        for i in range {
            let of = level
                .group
                .get(i)
                .and_then(|&g| next.answer.get(g as usize));
            let v = z.at(i) + of.unwrap_or(0.0);
            z.set(i, v);
            level.left.set(i, v);
        }
    });
    me.wait();
    rows.sweep_up(r, z, &level.left, me);
    me.wait();
}

/// The answer of the first of `levels` to what it is asked: exact on a level solved directly, or
/// one or two steps of a flexible conjugate gradient, each preconditioned by a cycle. Uses what it
/// is asked up. Every member has the answer when it returns.
fn steps(levels: &[Level], me: &Member<'_>) {
    let Some(level) = levels.first() else {
        return;
    };
    let (r, x) = (&level.asked, &level.answer);
    if let Some(direct) = &level.direct {
        me.one(|_| direct.solve(r, x));
        return;
    }
    let n = level.rows.len();
    let cut = level.rows.cut();
    let ((c, v), (d, w)) = (&level.first, &level.second);
    let [before] = me.sums(n, |k| [dot(r, r, k)]);
    cycle(levels, r, c, me);
    level.rows.mul(c, v, me);
    me.wait();
    let [rho, alpha] = me.sums(n, |k| [dot(c, v, k.clone()), dot(c, r, k)]);
    if rho <= 0.0 || rho.is_nan() {
        me.ranges(n, cut, |_, range| range.for_each(|i| x.set(i, 0.0)));
        me.wait();
        return;
    }
    let step = alpha / rho;
    me.ranges(n, cut, |_, range| {
        for i in range {
            x.set(i, step * c.at(i));
            r.set(i, r.at(i) - step * v.at(i));
        }
    });
    me.wait();
    let [after] = me.sums(n, |k| [dot(r, r, k)]);
    if after <= ENOUGH * ENOUGH * before {
        return;
    }
    cycle(levels, r, d, me);
    level.rows.mul(d, w, me);
    me.wait();
    let [gamma, beta, more] = me.sums(n, |k| {
        [dot(d, v, k.clone()), dot(d, w, k.clone()), dot(d, r, k)]
    });
    let rho2 = beta - gamma * gamma / rho;
    if rho2 > 0.0 {
        let step = more / rho2;
        let back = gamma * step / rho;
        me.ranges(n, cut, |_, range| {
            for i in range {
                x.set(i, x.at(i) + (step * d.at(i) - back * c.at(i)));
            }
        });
        me.wait();
    }
}

/// Conjugate gradients preconditioned by the multigrid, for symmetric matrices. A matrix whose
/// diagonal changes sign or vanishes, or whose faces are out of order, is left to [`pcg_dic`].
pub fn pcg_multigrid(m: &LduMatrix, x: &mut [f64], c: &Controls) -> Result<Performance> {
    let n = m.n_cells();
    if x.len() != n || m.source.len() != n {
        return Err(FvError::Shape(format!("{} unknowns for {n} rows", x.len())));
    }
    if !m.is_symmetric() {
        return Err(FvError::Shape("PCG needs a symmetric matrix".into()));
    }
    let sign = m.diag.first().copied().unwrap_or(1.0).signum();
    let ordered = m.cells.blocks().last().is_some_and(|b| b.cells.end == n);
    // Room for the columns to be numbered in 32 bits.
    if n > u32::MAX as usize / 64 || !ordered || !m.diag.iter().all(|&d| d * sign > 0.0) {
        return pcg_dic(m, x, c);
    }
    let mut ap = vec![0.0; n];
    m.amul(x, &mut ap);
    let norm = m.norm_factor(x, &ap);
    let mut r = difference(&m.source, &ap);
    if sign < 0.0 {
        par::each(&mut r, |_, r| *r = -*r);
    }
    let initial = par::sum_mag(&r) / norm;
    let mut perf = Performance {
        solver: "MGPCG",
        initial_residual: initial,
        final_residual: initial,
        iterations: 0,
        converged: false,
    };
    if c.min_iter > 0 || !c.converged(initial, initial) {
        let grids = levels(Rows::from_ldu(m, sign));
        let answer = Shared::from(x);
        let r = Shared::from(&r);
        (perf.iterations, perf.final_residual) =
            together(n, |me| iterate(&grids, &answer, &r, c, (initial, norm), me));
        answer.copy_to(x);
    }
    perf.converged = c.converged(initial, perf.final_residual);
    if !perf.final_residual.is_finite() {
        return Err(FvError::Diverged(format!("{perf}")));
    }
    Ok(perf)
}

/// The iterations from the residual `r` of the guess `x`: how many, and the residual they leave.
fn iterate(
    grids: &[Level],
    x: &Shared,
    r: &Shared,
    c: &Controls,
    (initial, norm): (f64, f64),
    me: &Member<'_>,
) -> (usize, f64) {
    let Some(finest) = grids.first() else {
        return (0, initial);
    };
    let (z, ap) = (&finest.asked, &finest.answer);
    let p = &finest.first.0;
    let (n, cut) = (finest.rows.len(), finest.rows.cut());
    let (mut rz, mut alpha) = (1.0, 0.0);
    let (mut done, mut residual) = (0, initial);
    while done < c.max_iter {
        cycle(grids, r, z, me);
        let [zap, now] = me.sums(n, |k| [dot(z, ap, k.clone()), dot(z, r, k)]);
        // The cycle is not quite the same operator twice, so the new direction is made
        // conjugate to the last one by what the matrix made of it.
        let beta = if done == 0 { 0.0 } else { -alpha * zap / rz };
        rz = now;
        me.ranges(n, cut, |_, range| {
            for i in range {
                p.set(i, z.at(i) + beta * p.at(i));
            }
        });
        me.wait();
        finest.rows.mul(p, ap, me);
        me.wait();
        let [pap, pr] = me.sums(n, |k| [dot(p, ap, k.clone()), dot(p, r, k)]);
        if (pap / norm).abs() < 1e-300 || rz == 0.0 {
            break;
        }
        alpha = pr / pap;
        me.ranges(n, cut, |_, range| {
            for i in range {
                x.set(i, x.at(i) + alpha * p.at(i));
                r.set(i, r.at(i) - alpha * ap.at(i));
            }
        });
        me.wait();
        let [left] = me.sums(n, |k| [sum_mag(r, k)]);
        residual = left / norm;
        done += 1;
        if done >= c.min_iter && c.converged(initial, residual) {
            break;
        }
    }
    (done, residual)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use vortia_mesh::Addressing;

    /// The five-point Laplacian on `n` by `n` cells whose faces pull `across` times harder along
    /// y, with fixed values around it, or none (`walls` false).
    fn plate(n: usize, across: f64, walls: bool) -> LduMatrix {
        let (mut l, mut u) = (Vec::new(), Vec::new());
        let mut m = LduMatrix {
            diag: vec![0.0; n * n],
            upper: Vec::new(),
            lower: Vec::new(),
            source: vec![0.0; n * n],
            cells: Arc::default(),
        };
        for j in 0..n {
            for i in 0..n {
                let c = j * n + i;
                for (inside, to, k) in [(i + 1 < n, c + 1, 1.0), (j + 1 < n, c + n, across)] {
                    if inside {
                        l.push(c);
                        u.push(to);
                        m.upper.push(-k);
                        m.lower.push(-k);
                        m.diag[c] += k;
                        m.diag[to] += k;
                    }
                }
                if walls {
                    let sides = [i == 0, i + 1 == n].iter().filter(|x| **x).count() as f64;
                    let ends = [j == 0, j + 1 == n].iter().filter(|x| **x).count() as f64;
                    m.diag[c] += 2.0 * (sides + across * ends);
                }
            }
        }
        m.cells = Arc::new(Addressing::new(n * n, l, u, Vec::new()));
        m
    }

    /// A field with every length in it, and the source it answers.
    fn asked(m: &mut LduMatrix) -> Vec<f64> {
        let exact: Vec<f64> = (0..m.diag.len())
            .map(|i| (i as f64 * 0.7).sin() + (i as f64 * 0.003).cos())
            .collect();
        let mut b = vec![0.0; exact.len()];
        m.amul(&exact, &mut b);
        m.source = b;
        exact
    }

    fn tight() -> Controls {
        Controls {
            tolerance: 1e-12,
            ..Controls::default()
        }
    }

    #[test]
    fn it_finds_the_exact_answer_and_the_mesh_hardly_matters() {
        let mut counts = Vec::new();
        for n in [16, 64, 192] {
            let mut m = plate(n, 1.0, true);
            let exact = asked(&mut m);
            let mut x = vec![0.0; n * n];
            let perf = pcg_multigrid(&m, &mut x, &tight()).unwrap();
            assert!(perf.converged, "{perf}");
            for (a, b) in x.iter().zip(&exact) {
                assert!((a - b).abs() < 1e-8, "{n}: {a} {b}");
            }
            counts.push(perf.iterations);
        }
        println!("{counts:?}");
        let mut m = plate(192, 1.0, true);
        asked(&mut m);
        let dic = pcg_dic(&m, &mut vec![0.0; 192 * 192], &tight()).unwrap();
        println!("DIC {}", dic.iterations);
        assert!(counts.iter().all(|&c| c <= 25), "{counts:?}");
        assert!(dic.iterations > 5 * counts[2], "{dic}");
    }

    #[test]
    fn thin_cells_do_not_make_the_mesh_matter() {
        for across in [1e-4, 1e4] {
            let count = |n: usize| {
                let mut m = plate(n, across, true);
                asked(&mut m);
                let perf = pcg_multigrid(&m, &mut vec![0.0; n * n], &tight()).unwrap();
                assert!(perf.converged, "{across}, {n}: {perf}");
                perf.iterations
            };
            let (small, large) = (count(48), count(192));
            println!("{across}: {small}, {large}");
            assert!(large <= 40 && large <= small + 8, "{small}, {large}");
        }
    }

    /// Cells whose strong neighbour is a row of the mesh away have to reach it from any range, or
    /// the coarse levels keep their size and most of the time goes there.
    #[test]
    fn the_levels_shrink_down_to_one_solved_directly() {
        for across in [1.0, 1e4] {
            let grids = levels(Rows::from_ldu(&plate(300, across, true), 1.0));
            let sizes: Vec<usize> = grids.iter().map(|l| l.rows.len()).collect();
            for (fine, coarse) in sizes.iter().zip(sizes.iter().skip(1)) {
                assert!(*fine < 200 || 2 * coarse < *fine, "{across}: {sizes:?}");
            }
            assert!(sizes.last() <= Some(&DIRECT), "{across}: {sizes:?}");
            for pair in grids.windows(2) {
                let mut cells: Vec<u32> = pair[0].makes.concat();
                cells.retain(|&c| c != NONE);
                cells.sort_unstable();
                assert!(cells.into_iter().eq(0..pair[0].rows.len() as u32));
            }
        }
    }

    #[test]
    fn a_field_known_but_for_a_constant_is_found_to_that_constant() {
        let mut m = plate(40, 1.0, false);
        let exact = asked(&mut m);
        let mut x = vec![0.0; 1600];
        let perf = pcg_multigrid(&m, &mut x, &tight()).unwrap();
        assert!(perf.converged, "{perf}");
        let shift = x[0] - exact[0];
        for (a, b) in x.iter().zip(&exact) {
            assert!((a - b - shift).abs() < 1e-7, "{a} {b} {shift}");
        }
    }

    #[test]
    fn a_negative_matrix_gives_the_same_answer() {
        let mut m = plate(24, 1.0, true);
        let exact = asked(&mut m);
        for v in [&mut m.diag, &mut m.upper, &mut m.lower, &mut m.source] {
            v.iter_mut().for_each(|x| *x = -*x);
        }
        let mut x = vec![0.0; 576];
        assert!(pcg_multigrid(&m, &mut x, &tight()).unwrap().converged);
        assert!(x.iter().zip(&exact).all(|(a, b)| (a - b).abs() < 1e-8));
    }

    #[test]
    fn cells_without_neighbours_and_small_systems_are_solved() {
        for n in [1, 5, 2000] {
            let m = LduMatrix {
                diag: (0..n).map(|i| 1.0 + i as f64).collect(),
                source: vec![2.0; n],
                cells: Arc::new(Addressing::new(n, Vec::new(), Vec::new(), Vec::new())),
                ..plate(0, 1.0, true)
            };
            let mut x = vec![0.0; n];
            assert!(pcg_multigrid(&m, &mut x, &tight()).unwrap().converged);
            assert!((x[n - 1] - 2.0 / n as f64).abs() < 1e-10);
        }
    }

    #[test]
    fn what_it_cannot_solve_is_an_error_or_left_to_the_other() {
        let mut m = plate(12, 1.0, true);
        asked(&mut m);
        assert!(pcg_multigrid(&m, &mut [0.0; 3], &tight()).is_err());
        let mut lopsided = m.clone();
        lopsided.lower[0] = -3.0;
        assert!(pcg_multigrid(&lopsided, &mut vec![0.0; 144], &tight()).is_err());
        let mut mixed = m.clone();
        mixed.diag[7] = -4.0;
        let few = Controls {
            max_iter: 3,
            ..tight()
        };
        assert_eq!(
            pcg_multigrid(&mixed, &mut vec![0.0; 144], &few)
                .unwrap()
                .solver,
            pcg_dic(&mixed, &mut vec![0.0; 144], &few).unwrap().solver
        );
        m.source[5] = f64::NAN;
        assert!(pcg_multigrid(&m, &mut vec![0.0; 144], &tight()).is_err());
    }
}
