//! `symGaussSeidel` on blocks of cells, one block per task.
//!
//! A Gauss–Seidel sweep is a chain: each row needs the one before it, so the
//! exact sweep OpenFOAM runs cannot be split over threads without changing it.
//! This is the parallel variant, and it is a different smoother: the cells are
//! cut into `n_blocks` contiguous ranges, each range does an exact symmetric
//! sweep of its own rows, and what couples one range to another is taken from
//! the values the sweep started with (block Jacobi over Gauss–Seidel blocks,
//! the way OpenFOAM's decomposed runs lag the processor interfaces).
//!
//! The ranges depend on the matrix alone, never on how many threads run them,
//! so a solve gives the same bits on one thread and on sixteen. It does not
//! give the same iterations as the single-block smoother, so a system small
//! enough to be quick on one thread keeps that one ([`automatic_blocks`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::error::{FvError, Result};
use crate::ldu::LduMatrix;
use crate::par::{self, sum_mag};
use crate::solve::{Controls, Performance, difference, smooth_sym_gauss_seidel};

/// Most blocks a solve is cut into.
pub const MAX_BLOCKS: usize = 1024;

/// A system with fewer rows than this is swept whole.
const WHOLE: usize = 16_384;

/// Rows in each block of a larger one, and the fewest blocks it is cut into, so that a few
/// threads share them evenly.
const BLOCK_ROWS: usize = 4096;
const FEWEST: usize = 8;

/// The blocks a system of `n` rows is cut into when its dictionary names none: one, which is
/// OpenFOAM's smoother exactly, unless it is large enough for threads to matter.
pub fn automatic_blocks(n: usize) -> usize {
    if n < WHOLE {
        1
    } else {
        n.div_ceil(BLOCK_ROWS).clamp(FEWEST, MAX_BLOCKS)
    }
}

/// The cap the app sets from its Preferences; 0 means none was set.
static LIMIT: AtomicUsize = AtomicUsize::new(0);

/// Caps the threads of the solves that start from now on; 0 takes the cap away.
///
/// The blocks a matrix is cut into never depend on the threads that run them, so this changes
/// the time a solve takes and nothing in its numbers.
pub fn set_thread_limit(threads: usize) {
    LIMIT.store(threads.min(256), Ordering::Relaxed);
}

/// How many threads the machine offers or `VORTIA_THREADS` names, before any cap.
pub fn available_threads() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    *COUNT.get_or_init(|| {
        std::env::var("VORTIA_THREADS")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&n| n > 0)
            .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
            .unwrap_or(1)
            .min(256)
    })
}

/// How many threads a solve may use: what [`available_threads`] says, or less when the app
/// set a cap with [`set_thread_limit`].
pub fn thread_count() -> usize {
    match LIMIT.load(Ordering::Relaxed) {
        0 => available_threads(),
        cap => cap.min(available_threads()),
    }
}

/// A face between two cells of one block, seen from its owner.
#[derive(Clone, Copy)]
struct Link {
    /// The neighbour, counted from the block's first cell.
    other: u32,
    upper: f64,
    lower: f64,
}

/// A face that leaves a block, seen from the side inside it.
#[derive(Clone, Copy)]
struct Cross {
    /// The cell, counted from the block's first.
    cell: u32,
    coefficient: f64,
    /// The cell in the other block, and its value when the sweep starts.
    other: usize,
    value: f64,
}

/// A range of cells and what its sweeps work on.
struct Block {
    start: usize,
    cross: Vec<Cross>,
    /// The faces each cell owns inside the block, cell after cell, and how many each owns.
    links: Vec<Link>,
    owned: Vec<u32>,
    /// One over the diagonal.
    inverse: Vec<f64>,
    /// The right-hand side of the block's own sweeps, then what they leave of it.
    rest: Vec<f64>,
}

impl Block {
    fn new(m: &LduMatrix, start: usize, end: usize) -> Option<Self> {
        let n = u32::try_from(end.checked_sub(start)?).ok()?;
        let mut cross = Vec::new();
        let mut links = Vec::with_capacity(m.cells.owned(end).start - m.cells.owned(start).start);
        let mut owned = Vec::with_capacity(end - start);
        for (cell, c) in (0..n).zip(start..) {
            let mut leaves = |coefficient: f64, other: usize| {
                cross.push(Cross {
                    cell,
                    coefficient,
                    other,
                    value: 0.0,
                });
            };
            for &f in m.cells.neighboured(c) {
                let l = *m.l().get(f)?;
                if l < start {
                    leaves(*m.lower.get(f)?, l);
                }
            }
            let mut count = 0;
            for f in m.cells.owned(c) {
                let (u, upper, lower) = (*m.u().get(f)?, *m.upper.get(f)?, *m.lower.get(f)?);
                if u < end {
                    let other = u32::try_from(u - start).ok()?;
                    links.push(Link {
                        other,
                        upper,
                        lower,
                    });
                    count += 1;
                } else {
                    leaves(upper, u);
                }
            }
            owned.push(count);
        }
        Some(Self {
            start,
            cross,
            links,
            owned,
            inverse: m.diag.get(start..end)?.iter().map(|d| 1.0 / d).collect(),
            rest: vec![0.0; end - start],
        })
    }

    /// Takes the values the other blocks have now, and gives the sum of the magnitudes of
    /// `source − A x` over the block's rows if its last sweep ended at `x`.
    fn hear(&mut self, x: &[f64]) -> f64 {
        for k in &mut self.cross {
            let now = x.get(k.other).copied().unwrap_or(0.0);
            if let Some(r) = self.rest.get_mut(k.cell as usize) {
                *r -= k.coefficient * (now - k.value);
            }
            k.value = now;
        }
        sum_mag(&self.rest)
    }

    /// A forward and a backward sweep over the block's own cells, whose values are `x`, with
    /// those of the others as they were last heard.
    fn sweep(&mut self, source: &[f64], x: &mut [f64]) {
        let rest = &mut self.rest;
        for (b, &s) in rest.iter_mut().zip(source) {
            *b = s;
        }
        for k in &self.cross {
            if let Some(b) = rest.get_mut(k.cell as usize) {
                *b -= k.coefficient * k.value;
            }
        }
        let value = |x: &[f64], row: &[Link], b: f64, inverse: f64| {
            let mut v = b;
            for k in row {
                v -= k.upper * x.get(k.other as usize).copied().unwrap_or(0.0);
            }
            v * inverse
        };
        let push = |rest: &mut [f64], row: &[Link], by: f64| {
            for k in row {
                if let Some(b) = rest.get_mut(k.other as usize) {
                    *b -= k.lower * by;
                }
            }
        };
        let mut left = self.links.as_slice();
        for (c, (&count, &inverse)) in self.owned.iter().zip(&self.inverse).enumerate() {
            let (row, next) = left.split_at(left.len().min(count as usize));
            left = next;
            let v = value(x, row, rest.get(c).copied().unwrap_or(0.0), inverse);
            push(rest, row, v);
            if let Some(x) = x.get_mut(c) {
                *x = v;
            }
        }
        // The backward sweep starts from what the forward one left in the right-hand side and
        // solves each row exactly, so all that is left of a row is what the later moves of the
        // cells before it bring.
        let mut left = self.links.as_slice();
        for (c, (&count, &inverse)) in self.owned.iter().zip(&self.inverse).enumerate().rev() {
            let (before, row) = left.split_at(left.len().saturating_sub(count as usize));
            left = before;
            let Some(b) = rest.get_mut(c) else { continue };
            let v = value(x, row, *b, inverse);
            *b = 0.0;
            if let Some(x) = x.get_mut(c) {
                push(rest, row, v - *x);
                *x = v;
            }
        }
    }
}

struct Plan {
    blocks: Vec<Block>,
}

impl Plan {
    /// `None` for a matrix the blocks cannot be cut from: faces that are not
    /// in upper-triangular order, or coefficients missing.
    fn new(m: &LduMatrix, n_blocks: usize) -> Option<Self> {
        let n = m.n_cells();
        let nf = m.l().len();
        let whole = m.cells.blocks().last().is_some_and(|b| b.cells.end == n);
        if !whole || m.upper.len() != nf || m.lower.len() != nf || m.source.len() != n {
            return None;
        }
        let count = n_blocks.clamp(1, MAX_BLOCKS).min(n.max(1));
        let bound = |k: usize| n.saturating_mul(k) / count;
        let blocks = par::tasks((0..count).collect(), |k| {
            Block::new(m, bound(k), bound(k + 1))
        });
        Some(Self {
            blocks: blocks.into_iter().collect::<Option<_>>()?,
        })
    }

    /// [`Block::hear`] for every block, and the sum of what they give.
    fn hear(&mut self, x: &[f64]) -> f64 {
        let left = par::tasks(self.blocks.iter_mut().collect(), |b| b.hear(x));
        left.iter().sum()
    }

    /// [`Block::sweep`] for every block.
    fn sweep(&mut self, m: &LduMatrix, x: &mut [f64]) {
        let parts = par::split(x, self.blocks.iter().map(|b| b.rest.len()));
        let work = self.blocks.iter_mut().zip(parts).collect();
        par::tasks(work, |(block, x)| {
            block.sweep(m.source.get(block.start..).unwrap_or_default(), x);
        });
    }
}

/// `smoothSolver` with `symGaussSeidel` on `n_blocks` blocks of cells.
///
/// With one block (or a matrix the blocks cannot be cut from) this is
/// [`smooth_sym_gauss_seidel`] itself.
pub fn smooth_sym_gauss_seidel_blocks(
    m: &LduMatrix,
    x: &mut [f64],
    c: &Controls,
    n_sweeps: usize,
    n_blocks: usize,
) -> Result<Performance> {
    let n = m.n_cells();
    let plan = if n_blocks > 1 && x.len() == n {
        Plan::new(m, n_blocks)
    } else {
        None
    };
    let Some(mut plan) = plan else {
        return smooth_sym_gauss_seidel(m, x, c, n_sweeps);
    };
    if m.diag.iter().any(|&d| d == 0.0 || !d.is_finite()) {
        return Err(FvError::Singular("symGaussSeidel: a zero diagonal".into()));
    }
    let n_sweeps = n_sweeps.max(1);
    let mut ax = vec![0.0; n];
    m.amul(x, &mut ax);
    let norm = m.norm_factor(x, &ax);
    let initial = sum_mag(&difference(&m.source, &ax)) / norm;
    let mut perf = Performance {
        solver: "smoothSolver",
        initial_residual: initial,
        final_residual: initial,
        iterations: 0,
        converged: false,
    };
    if c.min_iter > 0 || !c.converged(perf.initial_residual, perf.final_residual) {
        plan.hear(x);
        loop {
            let mut left = 0.0;
            for _ in 0..n_sweeps {
                plan.sweep(m, x);
                left = plan.hear(x);
            }
            perf.final_residual = left / norm;
            perf.iterations += n_sweeps;
            let done = c.converged(perf.initial_residual, perf.final_residual);
            if !((perf.iterations < c.max_iter && !done) || perf.iterations < c.min_iter) {
                break;
            }
        }
    }
    perf.converged = c.converged(perf.initial_residual, perf.final_residual);
    if !perf.final_residual.is_finite() {
        return Err(FvError::Diverged(format!("{perf}")));
    }
    Ok(perf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use vortia_mesh::Addressing;

    fn cells(n: usize, l: Vec<usize>, u: Vec<usize>) -> Arc<Addressing> {
        Arc::new(Addressing::new(n, l, u, Vec::new()))
    }

    /// A `w × h` grid of cells, faces in the order a mesh numbers them
    /// (owners ascending), with a convection-like asymmetry and a diagonal
    /// that dominates.
    fn grid(w: usize, h: usize) -> LduMatrix {
        let n = w * h;
        let (mut l, mut u) = (Vec::new(), Vec::new());
        for c in 0..n {
            let (i, j) = (c % w, c / w);
            if i + 1 < w {
                l.push(c);
                u.push(c + 1);
            }
            if j + 1 < h {
                l.push(c);
                u.push(c + w);
            }
        }
        let nf = l.len();
        let upper: Vec<f64> = (0..nf).map(|f| -1.0 - 0.1 * ((f * 7 % 5) as f64)).collect();
        let lower: Vec<f64> = (0..nf)
            .map(|f| -1.0 + 0.05 * ((f * 3 % 7) as f64))
            .collect();
        let mut diag = vec![0.5; n];
        for f in 0..nf {
            diag[l[f]] -= lower[f];
            diag[u[f]] -= upper[f];
        }
        let source: Vec<f64> = (0..n)
            .map(|c| 1.0 + ((c * 13 % 11) as f64) / 10.0)
            .collect();
        LduMatrix {
            diag,
            upper,
            lower,
            source,
            cells: cells(n, l, u),
        }
    }

    fn tight() -> Controls {
        Controls {
            tolerance: 1e-12,
            rel_tol: 0.0,
            max_iter: 5000,
            min_iter: 0,
        }
    }

    fn start(n: usize) -> Vec<f64> {
        (0..n).map(|c| ((c * 5 % 13) as f64) / 7.0).collect()
    }

    /// The smoother in a pool of `threads`.
    fn smooth_blocks(
        m: &LduMatrix,
        x: &mut [f64],
        c: &Controls,
        n_sweeps: usize,
        n_blocks: usize,
        threads: usize,
    ) -> Result<Performance> {
        par::with_threads(threads, || {
            smooth_sym_gauss_seidel_blocks(m, x, c, n_sweeps, n_blocks)
        })
    }

    #[test]
    fn only_a_large_system_is_cut_without_being_asked() {
        assert_eq!(automatic_blocks(0), 1);
        assert_eq!(automatic_blocks(WHOLE - 1), 1);
        assert_eq!(automatic_blocks(WHOLE), FEWEST);
        assert_eq!(automatic_blocks(40 * BLOCK_ROWS), 40);
        assert_eq!(automatic_blocks(usize::MAX), MAX_BLOCKS);
    }

    #[test]
    fn the_cap_lowers_the_threads_and_zero_takes_it_away() {
        let all = available_threads();
        set_thread_limit(1);
        assert_eq!(thread_count(), 1);
        set_thread_limit(100_000);
        assert_eq!(thread_count(), all);
        set_thread_limit(0);
        assert_eq!(thread_count(), all);
    }

    #[test]
    fn the_answer_does_not_depend_on_the_number_of_threads() {
        let m = grid(40, 30);
        let run = |threads| {
            let mut x = start(m.n_cells());
            let perf = smooth_blocks(&m, &mut x, &tight(), 1, 7, threads).unwrap();
            (x.iter().map(|v| v.to_bits()).collect::<Vec<_>>(), perf)
        };
        let (x1, p1) = run(1);
        assert!(p1.converged, "{p1}");
        for threads in [2, 3, 7, 16] {
            let (xt, pt) = run(threads);
            assert_eq!(xt, x1, "{threads} threads");
            assert_eq!(pt, p1, "{threads} threads");
        }
    }

    /// The residual comes out of the backward sweep instead of a pass of its own: it must be the
    /// one the answer leaves.
    #[test]
    fn the_residual_a_sweep_reports_is_that_of_its_answer() {
        let m = grid(40, 30);
        for (n_sweeps, max_iter) in [(1, 1), (1, 4), (3, 3)] {
            let c = Controls {
                max_iter,
                ..tight()
            };
            let mut x = start(m.n_cells());
            let mut ax = vec![0.0; m.n_cells()];
            m.amul(&x, &mut ax);
            let norm = m.norm_factor(&x, &ax);
            let perf = smooth_blocks(&m, &mut x, &c, n_sweeps, 7, 2).unwrap();
            assert_eq!(perf.iterations, max_iter);
            m.amul(&x, &mut ax);
            let left = sum_mag(&difference(&m.source, &ax)) / norm;
            assert!(
                (perf.final_residual - left).abs() < 1e-12 * perf.initial_residual,
                "{} for {left}",
                perf.final_residual
            );
        }
    }

    #[test]
    fn blocks_converge_to_the_solution_the_single_sweep_finds() {
        let m = grid(40, 30);
        let mut serial = start(m.n_cells());
        let ps = smooth_sym_gauss_seidel(&m, &mut serial, &tight(), 1).unwrap();
        let mut blocked = start(m.n_cells());
        let pb = smooth_blocks(&m, &mut blocked, &tight(), 1, 6, 3).unwrap();
        assert!(ps.converged && pb.converged, "{ps} / {pb}");
        let worst = serial
            .iter()
            .zip(&blocked)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-9, "solutions differ by {worst}");
        assert_eq!(ps.initial_residual, pb.initial_residual);
    }

    #[test]
    fn one_block_is_the_single_sweep_exactly() {
        let m = grid(20, 20);
        let mut a = start(m.n_cells());
        let mut b = a.clone();
        let pa = smooth_sym_gauss_seidel(&m, &mut a, &Controls::default(), 2).unwrap();
        let pb = smooth_blocks(&m, &mut b, &Controls::default(), 2, 1, 4).unwrap();
        assert_eq!(a, b);
        assert_eq!(pa, pb);
    }

    #[test]
    fn more_blocks_than_cells_or_a_hostile_matrix_does_not_panic() {
        let m = grid(3, 2);
        let mut x = start(m.n_cells());
        let p = smooth_blocks(&m, &mut x, &tight(), 1, 5000, 8).unwrap();
        assert!(p.converged);

        // Faces out of order, a neighbour out of range, a face pointing back:
        // the blocks are not cut, and the single sweep answers (or errors).
        for bad in [
            LduMatrix {
                cells: cells(3, vec![1, 0], vec![2, 1]),
                upper: vec![-1.0; 2],
                lower: vec![-1.0; 2],
                diag: vec![3.0; 3],
                source: vec![1.0; 3],
            },
            LduMatrix {
                cells: cells(3, vec![0, 1], vec![1, 9]),
                upper: vec![-1.0; 2],
                lower: vec![-1.0; 2],
                diag: vec![3.0; 3],
                source: vec![1.0; 3],
            },
            LduMatrix {
                cells: cells(3, vec![1], vec![0]),
                upper: vec![-1.0],
                lower: vec![-1.0],
                diag: vec![3.0; 3],
                source: vec![1.0; 3],
            },
        ] {
            let mut x = vec![0.0; 3];
            let _ = smooth_blocks(&bad, &mut x, &tight(), 1, 2, 2);
        }
        // A wrong-sized solution is the single sweep's error, not a panic.
        let mut short = vec![0.0; 2];
        assert!(smooth_blocks(&m, &mut short, &tight(), 1, 2, 2).is_err());
    }

    #[test]
    fn a_zero_diagonal_is_an_error() {
        let mut m = grid(6, 6);
        m.diag[10] = 0.0;
        let mut x = start(m.n_cells());
        assert!(smooth_blocks(&m, &mut x, &tight(), 1, 3, 2).is_err());
    }
}
