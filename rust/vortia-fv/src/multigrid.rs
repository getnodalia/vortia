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
//! aggregation independent of the mesh size. Y. Notay, "An aggregation-based algebraic multigrid
//! method", Electronic Transactions on Numerical Analysis 37 (2010) 123–146.

use crate::error::{FvError, Result};
use crate::ldu::LduMatrix;
use crate::solve::{Controls, Performance, dot, pcg_dic, sum_mag};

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
    /// The matrix times `sign`.
    fn from_ldu(m: &LduMatrix, sign: f64) -> Self {
        let n = m.n_cells();
        let mut starts = vec![0usize; n + 1];
        for &c in m.l.iter().chain(&m.u) {
            if let Some(s) = starts.get_mut(c + 1) {
                *s += 1;
            }
        }
        let mut total = 0;
        for s in &mut starts {
            total += *s;
            *s = total;
        }
        let mut next = starts.clone();
        let (mut cols, mut values) = (vec![0u32; total], vec![0.0; total]);
        let mut put = |row: usize, col: usize, v: f64| {
            let Some(at) = next.get_mut(row) else { return };
            if let (Some(c), Some(x)) = (cols.get_mut(*at), values.get_mut(*at)) {
                (*c, *x) = (col as u32, sign * v);
            }
            *at += 1;
        };
        // The cells before each one, then the cells after it.
        for ((&l, &u), &v) in m.l.iter().zip(&m.u).zip(&m.upper) {
            put(u, l, v);
        }
        for ((&l, &u), &v) in m.l.iter().zip(&m.u).zip(&m.upper) {
            put(l, u, v);
        }
        Self {
            diag: m.diag.iter().map(|d| sign * d).collect(),
            starts,
            cols,
            values,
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

    /// `y = A x`.
    fn mul(&self, x: &[f64], y: &mut [f64]) {
        for (i, ((y, &d), &xi)) in y.iter_mut().zip(&self.diag).zip(x).enumerate() {
            let mut sum = d * xi;
            for (c, v) in self.row(i) {
                sum += v * x.get(c).copied().unwrap_or(0.0);
            }
            *y = sum;
        }
    }

    /// One Gauss–Seidel sweep over `rows`.
    fn sweep(&self, rows: impl Iterator<Item = usize>, b: &[f64], x: &mut [f64]) {
        for i in rows {
            let (Some(&bi), Some(&d)) = (b.get(i), self.diag.get(i)) else {
                continue;
            };
            let mut sum = bi;
            for (c, v) in self.row(i) {
                sum -= v * x.get(c).copied().unwrap_or(0.0);
            }
            if let Some(xi) = x.get_mut(i) {
                *xi = sum / d;
            }
        }
    }

    /// Pairs each cell with the free neighbour that pulls hardest on it: the pair of each cell,
    /// and the matrix the pairs make.
    fn paired(&self) -> (Vec<u32>, Self) {
        const FREE: u32 = u32::MAX;
        let mut pair = vec![FREE; self.len()];
        let mut members: Vec<(usize, Option<usize>)> = Vec::with_capacity(self.len() / 2 + 1);
        for i in 0..self.len() {
            if pair.get(i) != Some(&FREE) {
                continue;
            }
            let (mut strongest, mut best) = (0.0, None);
            let mut pull = 0.0;
            for (c, v) in self.row(i) {
                strongest = f64::max(strongest, -v);
                if -v > pull && pair.get(c) == Some(&FREE) {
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
            members.push((i, mate));
        }
        let mut coarse = Self {
            diag: Vec::with_capacity(members.len()),
            starts: Vec::with_capacity(members.len() + 1),
            cols: Vec::with_capacity(self.cols.len() / 2),
            values: Vec::with_capacity(self.values.len() / 2),
        };
        coarse.starts.push(0);
        // Where each neighbour of the row being made is in `cols`.
        let mut place = vec![usize::MAX; members.len()];
        for (row, &(first, second)) in members.iter().enumerate() {
            let from = coarse.cols.len();
            let mut diag = 0.0;
            for i in std::iter::once(first).chain(second) {
                diag += self.diag.get(i).copied().unwrap_or(0.0);
                for (c, v) in self.row(i) {
                    let to = pair.get(c).copied().unwrap_or(0);
                    if to as usize == row {
                        diag += v;
                        continue;
                    }
                    let Some(at) = place.get_mut(to as usize) else {
                        continue;
                    };
                    if *at != usize::MAX && *at >= from {
                        if let Some(x) = coarse.values.get_mut(*at) {
                            *x += v;
                        }
                    } else {
                        *at = coarse.cols.len();
                        coarse.cols.push(to);
                        coarse.values.push(v);
                    }
                }
            }
            coarse.diag.push(diag);
            coarse.starts.push(coarse.cols.len());
        }
        (pair, coarse)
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

    fn solve(&self, b: &[f64], x: &mut [f64]) {
        let n = self.n;
        x.copy_from_slice(b);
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
    }
}

/// One level: its system, how its cells go together into the next one, and room to work in.
#[derive(Debug, Clone, Default)]
struct Level {
    rows: Rows,
    /// The cell of the next level each cell goes to; empty on the last one.
    group: Vec<u32>,
    direct: Option<Direct>,
    /// The residual after the first sweep.
    left: Vec<f64>,
    /// What this level is asked and what it answers, as the next level of the one above.
    asked: Vec<f64>,
    answer: Vec<f64>,
    /// The two steps of the conjugate gradient: a direction and what the matrix makes of it.
    first: (Vec<f64>, Vec<f64>),
    second: (Vec<f64>, Vec<f64>),
}

impl Level {
    fn new(rows: Rows) -> Self {
        let zeros = || vec![0.0; rows.len()];
        Self {
            group: Vec::new(),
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
#[derive(Debug, Clone)]
struct Multigrid {
    levels: Vec<Level>,
}

impl Multigrid {
    fn new(finest: Rows) -> Self {
        let mut levels = vec![Level::new(finest)];
        while let Some(level) = levels.last_mut() {
            let n = level.rows.len();
            if n <= DIRECT {
                break;
            }
            let (pairs, half) = level.rows.paired();
            let (fours, quarter) = half.paired();
            if quarter.len() as f64 > STALL * n as f64 {
                break;
            }
            level.group = pairs
                .iter()
                .map(|&p| fours.get(p as usize).copied().unwrap_or(0))
                .collect();
            levels.push(Level::new(quarter));
        }
        if let Some(last) = levels.last_mut().filter(|l| l.rows.len() <= DIRECT_LIMIT) {
            last.direct = Some(Direct::new(&last.rows));
        }
        Self { levels }
    }

    /// `z ≈ A⁻¹ r`, by one cycle.
    fn precondition(&mut self, r: &[f64], z: &mut [f64]) {
        cycle(&mut self.levels, r, z);
    }
}

/// One cycle from the first of `levels` down and back.
fn cycle(levels: &mut [Level], r: &[f64], z: &mut [f64]) {
    let Some((level, coarser)) = levels.split_first_mut() else {
        return;
    };
    if let Some(direct) = &level.direct {
        direct.solve(r, z);
        return;
    }
    let rows = &level.rows;
    let n = rows.len();
    z.fill(0.0);
    let Some(next) = coarser.first_mut() else {
        for _ in 0..LAST_SWEEPS {
            rows.sweep(0..n, r, z);
            rows.sweep((0..n).rev(), r, z);
        }
        return;
    };
    rows.sweep(0..n, r, z);
    rows.mul(z, &mut level.left);
    let mut asked = std::mem::take(&mut next.asked);
    let mut answer = std::mem::take(&mut next.answer);
    asked.fill(0.0);
    for ((&g, &r), &az) in level.group.iter().zip(r).zip(&level.left) {
        if let Some(x) = asked.get_mut(g as usize) {
            *x += r - az;
        }
    }
    steps(coarser, &mut asked, &mut answer);
    for (z, &g) in z.iter_mut().zip(&level.group) {
        *z += answer.get(g as usize).copied().unwrap_or(0.0);
    }
    if let Some(next) = coarser.first_mut() {
        (next.asked, next.answer) = (asked, answer);
    }
    level.rows.sweep((0..n).rev(), r, z);
}

/// The answer of the first of `levels` to `r`: exact on a level solved directly, or one or two
/// steps of a flexible conjugate gradient, each preconditioned by a cycle. Uses `r` up.
fn steps(levels: &mut [Level], r: &mut [f64], x: &mut [f64]) {
    let Some(level) = levels.first_mut() else {
        return;
    };
    if let Some(direct) = &level.direct {
        direct.solve(r, x);
        return;
    }
    let (mut c, mut v) = std::mem::take(&mut level.first);
    let (mut d, mut w) = std::mem::take(&mut level.second);
    let before = dot(r, r);
    cycle(levels, r, &mut c);
    if let Some(level) = levels.first() {
        level.rows.mul(&c, &mut v);
    }
    let (rho, alpha) = (dot(&c, &v), dot(&c, r));
    x.fill(0.0);
    if rho > 0.0 {
        let step = alpha / rho;
        for ((x, &c), (r, &v)) in x.iter_mut().zip(&c).zip(r.iter_mut().zip(&v)) {
            *x = step * c;
            *r -= step * v;
        }
        if dot(r, r) > ENOUGH * ENOUGH * before {
            cycle(levels, r, &mut d);
            if let Some(level) = levels.first() {
                level.rows.mul(&d, &mut w);
            }
            let (gamma, beta, more) = (dot(&d, &v), dot(&d, &w), dot(&d, r));
            let rho2 = beta - gamma * gamma / rho;
            if rho2 > 0.0 {
                let step = more / rho2;
                let back = gamma * step / rho;
                for ((x, &c), &d) in x.iter_mut().zip(&c).zip(&d) {
                    *x += step * d - back * c;
                }
            }
        }
    }
    if let Some(level) = levels.first_mut() {
        level.first = (c, v);
        level.second = (d, w);
    }
}

/// Conjugate gradients preconditioned by the multigrid, for symmetric matrices. A matrix whose
/// diagonal changes sign or vanishes is left to [`pcg_dic`].
pub fn pcg_multigrid(m: &LduMatrix, x: &mut [f64], c: &Controls) -> Result<Performance> {
    let n = m.n_cells();
    if x.len() != n || m.source.len() != n {
        return Err(FvError::Shape(format!("{} unknowns for {n} rows", x.len())));
    }
    if !m.is_symmetric() {
        return Err(FvError::Shape("PCG needs a symmetric matrix".into()));
    }
    let sign = m.diag.first().copied().unwrap_or(1.0).signum();
    if u32::try_from(n).is_err() || !m.diag.iter().all(|&d| d * sign > 0.0) {
        return pcg_dic(m, x, c);
    }
    let mut ap = vec![0.0; n];
    m.amul(x, &mut ap);
    let norm = m.norm_factor(x, &ap);
    let mut r: Vec<f64> = m
        .source
        .iter()
        .zip(&ap)
        .map(|(b, a)| sign * (b - a))
        .collect();
    let initial = sum_mag(&r) / norm;
    let mut perf = Performance {
        solver: "MGPCG",
        initial_residual: initial,
        final_residual: initial,
        iterations: 0,
        converged: false,
    };
    if c.min_iter > 0 || !c.converged(initial, initial) {
        let mut grids = Multigrid::new(Rows::from_ldu(m, sign));
        let mut z = vec![0.0; n];
        let mut p = vec![0.0; n];
        let (mut rz, mut alpha) = (1.0, 0.0);
        while perf.iterations < c.max_iter {
            grids.precondition(&r, &mut z);
            // The cycle is not quite the same operator twice, so the new direction is made
            // conjugate to the last one by what the matrix made of it.
            let beta = if perf.iterations == 0 {
                0.0
            } else {
                -alpha * dot(&z, &ap) / rz
            };
            for (p, &z) in p.iter_mut().zip(&z) {
                *p = z + beta * *p;
            }
            rz = dot(&z, &r);
            if let Some(finest) = grids.levels.first() {
                finest.rows.mul(&p, &mut ap);
            }
            let pap = dot(&p, &ap);
            if (pap / norm).abs() < 1e-300 || rz == 0.0 {
                break;
            }
            alpha = dot(&p, &r) / pap;
            for ((x, &p), (r, &a)) in x.iter_mut().zip(&p).zip(r.iter_mut().zip(&ap)) {
                *x += alpha * p;
                *r -= alpha * a;
            }
            perf.final_residual = sum_mag(&r) / norm;
            perf.iterations += 1;
            if perf.iterations >= c.min_iter && c.converged(initial, perf.final_residual) {
                break;
            }
        }
    }
    perf.converged = c.converged(initial, perf.final_residual);
    if !perf.final_residual.is_finite() {
        return Err(FvError::Diverged(format!("{perf}")));
    }
    Ok(perf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The five-point Laplacian on `n` by `n` cells whose faces pull `across` times harder along
    /// y, with fixed values around it, or none (`walls` false).
    fn plate(n: usize, across: f64, walls: bool) -> LduMatrix {
        let mut m = LduMatrix {
            diag: vec![0.0; n * n],
            upper: Vec::new(),
            lower: Vec::new(),
            source: vec![0.0; n * n],
            l: Vec::new(),
            u: Vec::new(),
        };
        for j in 0..n {
            for i in 0..n {
                let c = j * n + i;
                for (inside, to, k) in [(i + 1 < n, c + 1, 1.0), (j + 1 < n, c + n, across)] {
                    if inside {
                        m.l.push(c);
                        m.u.push(to);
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
