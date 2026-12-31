//! Sparse matrices in lower-diagonal-upper form, addressed by the mesh's faces.
//!
//! Derived from OpenFOAM's `lduMatrix` (OpenFOAM, Copyright (C) 2011-2017
//! OpenFOAM Foundation and OpenCFD Ltd., GPL-3.0-or-later). Row `c` is cell
//! `c`; internal face `f` couples its owner `l = owner[f]` and neighbour
//! `u = neighbour[f]`, so `upper[f]` sits at `(l, u)` and `lower[f]` at
//! `(u, l)`. Because faces are in upper-triangular order, sweeping them
//! forward visits the matrix row by row, which is what the preconditioners and
//! smoothers rely on.

use std::sync::Arc;

use vortia_mesh::{Addressing, PolyMesh};

use crate::par::{self, Side, leave, no_edges};

/// A matrix and the right-hand side of `A x = source`.
#[derive(Debug, Clone, PartialEq)]
pub struct LduMatrix {
    pub diag: Vec<f64>,
    pub upper: Vec<f64>,
    pub lower: Vec<f64>,
    pub source: Vec<f64>,
    /// The two cells of each internal face.
    pub cells: Arc<Addressing>,
}

fn at(v: &[f64], i: usize) -> f64 {
    v.get(i).copied().unwrap_or(0.0)
}

/// The piece `range` of `v`.
fn part<'a>(v: &'a [f64], range: &std::ops::Range<usize>) -> &'a [f64] {
    v.get(range.clone()).unwrap_or_default()
}

impl LduMatrix {
    /// An all-zero matrix with the shape of `mesh`.
    pub fn new(mesh: &PolyMesh) -> Self {
        let n = mesh.n_cells();
        let nf = mesh.n_internal_faces();
        Self {
            diag: vec![0.0; n],
            upper: vec![0.0; nf],
            lower: vec![0.0; nf],
            source: vec![0.0; n],
            cells: Arc::clone(mesh.addressing()),
        }
    }

    pub fn n_cells(&self) -> usize {
        self.diag.len()
    }

    /// Owner of each internal face.
    pub fn l(&self) -> &[usize] {
        self.cells.owner()
    }

    /// Neighbour of each internal face.
    pub fn u(&self) -> &[usize] {
        self.cells.neighbour()
    }

    /// Whether `lower` equals `upper`, i.e. the matrix is symmetric.
    pub fn is_symmetric(&self) -> bool {
        self.lower == self.upper
    }

    /// `y = A x`.
    pub fn amul(&self, x: &[f64], y: &mut [f64]) {
        if self.rows(x, y, 1.0, |c| at(&self.diag, c) * at(x, c)) {
            return;
        }
        par::scatter(
            &self.cells,
            y,
            |c, y| *y = at(&self.diag, c) * at(x, c),
            |f, l, u| (at(&self.upper, f) * at(x, u), at(&self.lower, f) * at(x, l)),
            |y, &(up, lo), side| match side {
                Side::Owner => *y += up,
                Side::Neighbour => *y += lo,
            },
            no_edges(),
            leave,
        );
    }

    /// `start` of each row plus `sign` times its off-diagonal terms, row after row: the same
    /// numbers as a loop over the faces, for a matrix whose faces are in order. `false` for any
    /// other.
    fn rows(
        &self,
        x: &[f64],
        y: &mut [f64],
        sign: f64,
        start: impl Fn(usize) -> f64 + Sync + Send,
    ) -> bool {
        let nf = self.u().len();
        if self.upper.len() != nf || self.lower.len() != nf || x.len() != y.len() {
            return false;
        }
        par::blocks(&self.cells, y, |b, y| {
            let first = b.cells.start;
            for (c, y) in b.cells.clone().zip(y.iter_mut()) {
                *y = start(c);
            }
            for &f in &b.incoming {
                let (Some(&l), Some(&u)) = (self.l().get(f), self.u().get(f)) else {
                    continue;
                };
                if let Some(y) = y.get_mut(u - first) {
                    *y += sign * (at(&self.lower, f) * at(x, l));
                }
            }
            let neighbours = self.u().get(b.faces.clone()).unwrap_or_default();
            let coefficients = part(&self.upper, &b.faces)
                .iter()
                .zip(part(&self.lower, &b.faces));
            let mut faces = neighbours.iter().zip(coefficients);
            let starts = self.cells.starts(&b.cells);
            for ((i, w), &xc) in starts.windows(2).enumerate().zip(part(x, &b.cells)) {
                let &[from, to] = w else { continue };
                let mut own = y.get(i).copied().unwrap_or(0.0);
                for (&u, (&up, &lo)) in faces.by_ref().take(to - from) {
                    own += sign * (up * at(x, u));
                    if let Some(y) = y.get_mut(u - first) {
                        *y += sign * (lo * xc);
                    }
                }
                if let Some(y) = y.get_mut(i) {
                    *y = own;
                }
            }
        })
    }

    /// `source − A x`, accumulated in the order OpenFOAM's
    /// `lduMatrix::residual` uses, so iteration counts agree.
    pub fn residual(&self, x: &[f64]) -> Vec<f64> {
        let mut r = vec![0.0; self.source.len().min(x.len())];
        self.residual_into(x, &mut r);
        r
    }

    /// [`residual`](Self::residual) into a vector already in hand.
    pub fn residual_into(&self, x: &[f64], r: &mut [f64]) {
        if self.rows(x, r, -1.0, |c| {
            at(&self.source, c) - at(&self.diag, c) * at(x, c)
        }) {
            return;
        }
        par::scatter(
            &self.cells,
            r,
            |c, r| *r = at(&self.source, c) - at(&self.diag, c) * at(x, c),
            |f, l, u| (at(&self.upper, f) * at(x, u), at(&self.lower, f) * at(x, l)),
            |r, &(up, lo), side| match side {
                Side::Owner => *r -= up,
                Side::Neighbour => *r -= lo,
            },
            no_edges(),
            leave,
        );
    }

    /// Row sums.
    pub fn sum_a(&self) -> Vec<f64> {
        let mut s = self.diag.clone();
        par::scatter(
            &self.cells,
            &mut s,
            leave,
            |f, _, _| (at(&self.upper, f), at(&self.lower, f)),
            |s, &(up, lo), side| match side {
                Side::Owner => *s += up,
                Side::Neighbour => *s += lo,
            },
            no_edges(),
            leave,
        );
        s
    }

    /// The magnitudes of the off-diagonal coefficients of each row, added up.
    pub fn sum_mag_off_diagonal(&self) -> Vec<f64> {
        let mut s = vec![0.0; self.n_cells()];
        par::scatter(
            &self.cells,
            &mut s,
            leave,
            |f, _, _| (at(&self.upper, f).abs(), at(&self.lower, f).abs()),
            |s, &(up, lo), side| match side {
                Side::Owner => *s += up,
                Side::Neighbour => *s += lo,
            },
            no_edges(),
            leave,
        );
        s
    }

    /// The scale OpenFOAM divides residuals by, so they read the same
    /// whatever the size and units of the problem:
    /// `Σ |A x − A x̄| + |b − A x̄| + 1e-20`, with `x̄` the mean of `x`.
    pub fn norm_factor(&self, x: &[f64], ax: &[f64]) -> f64 {
        let mean = if x.is_empty() {
            0.0
        } else {
            par::sum(x.len(), |r| part(x, &r).iter().sum()) / x.len() as f64
        };
        let sum_a = self.sum_a();
        let total = par::sum(ax.len(), |r| {
            let mut total = 0.0;
            let rows = part(ax, &r).iter().zip(part(&self.source, &r));
            for ((&axc, &b), &sa) in rows.zip(part(&sum_a, &r)) {
                let a_mean = sa * mean;
                total += (axc - a_mean).abs() + (b - a_mean).abs();
            }
            total
        });
        total + 1.0e-20
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The products go row by row over ranges of cells: every bit is that of one loop over the
    /// faces, on any number of threads.
    #[test]
    fn a_product_is_the_loop_over_the_faces_bit_for_bit() {
        let (w, n) = (70, 7000);
        let (mut l, mut u) = (Vec::new(), Vec::new());
        for c in 0..n {
            for (there, other) in [(c % w + 1 < w, c + 1), (c + w < n, c + w)] {
                if there {
                    l.push(c);
                    u.push(other);
                }
            }
        }
        let number = |i: usize, k: usize| ((i * k % 101) as f64 - 40.0) / 7.0;
        let nf = l.len();
        let m = LduMatrix {
            diag: (0..n).map(|c| number(c, 13)).collect(),
            upper: (0..nf).map(|f| number(f, 17)).collect(),
            lower: (0..nf).map(|f| number(f, 29)).collect(),
            source: (0..n).map(|c| number(c, 31)).collect(),
            cells: Arc::new(Addressing::new(n, l, u, Vec::new())),
        };
        let x: Vec<f64> = (0..n).map(|c| number(c, 37)).collect();
        let mut product: Vec<f64> = (0..n).map(|c| m.diag[c] * x[c]).collect();
        let mut left: Vec<f64> = (0..n).map(|c| m.source[c] - m.diag[c] * x[c]).collect();
        for (f, (&l, &u)) in m.l().iter().zip(m.u()).enumerate() {
            product[l] += m.upper[f] * x[u];
            product[u] += m.lower[f] * x[l];
            left[u] -= m.lower[f] * x[l];
            left[l] -= m.upper[f] * x[u];
        }
        for threads in [1, 3] {
            par::with_threads(threads, || {
                let mut y = vec![f64::NAN; n];
                m.amul(&x, &mut y);
                assert_eq!(y, product);
                assert_eq!(m.residual(&x), left);
            });
        }
    }
}
