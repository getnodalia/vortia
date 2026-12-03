// SPDX-License-Identifier: GPL-3.0-or-later
//! A small sparse symmetric linear solver: triplets, compressed rows and conjugate gradients
//! with a Jacobi preconditioner.

use crate::Error;

/// Entries of a sparse matrix as they are produced, duplicates allowed (they add up).
#[derive(Clone, Debug, Default)]
pub struct Triplets {
    pub n: usize,
    entries: Vec<(usize, usize, f64)>,
}

impl Triplets {
    pub fn new(n: usize) -> Self {
        Self {
            n,
            entries: Vec::new(),
        }
    }

    pub fn add(&mut self, i: usize, j: usize, v: f64) {
        if i < self.n && j < self.n && v != 0.0 {
            self.entries.push((i, j, v));
        }
    }

    pub fn to_csr(mut self) -> Csr {
        self.entries
            .sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut row_ptr = vec![0usize; self.n + 1];
        let mut col: Vec<usize> = Vec::with_capacity(self.entries.len());
        let mut val: Vec<f64> = Vec::with_capacity(self.entries.len());
        let mut last: Option<(usize, usize)> = None;
        for &(i, j, v) in &self.entries {
            if last == Some((i, j)) {
                if let Some(slot) = val.last_mut() {
                    *slot += v;
                }
                continue;
            }
            last = Some((i, j));
            col.push(j);
            val.push(v);
            if let Some(count) = row_ptr.get_mut(i + 1) {
                *count += 1;
            }
        }
        for i in 0..self.n {
            let before = row_ptr.get(i).copied().unwrap_or(0);
            if let Some(slot) = row_ptr.get_mut(i + 1) {
                *slot += before;
            }
        }
        Csr {
            n: self.n,
            row_ptr,
            col,
            val,
        }
    }
}

/// A square matrix in compressed rows.
#[derive(Clone, Debug, Default)]
pub struct Csr {
    pub n: usize,
    row_ptr: Vec<usize>,
    col: Vec<usize>,
    val: Vec<f64>,
}

impl Csr {
    fn row(&self, i: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        let (a, b) = (
            self.row_ptr.get(i).copied().unwrap_or(0),
            self.row_ptr.get(i + 1).copied().unwrap_or(0),
        );
        let cols = self.col.get(a..b).unwrap_or(&[]);
        let vals = self.val.get(a..b).unwrap_or(&[]);
        cols.iter().copied().zip(vals.iter().copied())
    }

    /// `y = A x`.
    pub fn mul(&self, x: &[f64]) -> Vec<f64> {
        (0..self.n)
            .map(|i| {
                self.row(i)
                    .map(|(j, v)| v * x.get(j).copied().unwrap_or(0.0))
                    .sum()
            })
            .collect()
    }

    pub fn diagonal(&self) -> Vec<f64> {
        (0..self.n)
            .map(|i| {
                self.row(i)
                    .filter(|&(j, _)| j == i)
                    .map(|(_, v)| v)
                    .sum::<f64>()
            })
            .collect()
    }

    /// The matrix `a·self + b·other` (same size), entry by entry.
    pub fn combine(&self, a: f64, other: &Csr, b: f64) -> Csr {
        let mut t = Triplets::new(self.n);
        for i in 0..self.n {
            for (j, v) in self.row(i) {
                t.add(i, j, a * v);
            }
            for (j, v) in other.row(i) {
                t.add(i, j, b * v);
            }
        }
        t.to_csr()
    }

    /// The system with some unknowns fixed: `fixed[i] = Some(value)` removes row and column `i`
    /// and moves its share to the right-hand side. Returns the reduced matrix and right-hand
    /// side and the map from reduced to full numbering.
    pub fn reduce(&self, b: &[f64], fixed: &[Option<f64>]) -> (Csr, Vec<f64>, Vec<usize>) {
        let free: Vec<usize> = (0..self.n)
            .filter(|&i| fixed.get(i).copied().flatten().is_none())
            .collect();
        let mut number = vec![usize::MAX; self.n];
        for (k, &i) in free.iter().enumerate() {
            if let Some(slot) = number.get_mut(i) {
                *slot = k;
            }
        }
        let mut t = Triplets::new(free.len());
        let mut rhs = Vec::with_capacity(free.len());
        for (k, &i) in free.iter().enumerate() {
            let mut r = b.get(i).copied().unwrap_or(0.0);
            for (j, v) in self.row(i) {
                match fixed.get(j).copied().flatten() {
                    Some(value) => r -= v * value,
                    None => {
                        if let Some(&c) = number.get(j) {
                            t.add(k, c, v);
                        }
                    }
                }
            }
            rhs.push(r);
        }
        (t.to_csr(), rhs, free)
    }
}

/// How a conjugate-gradient solve ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Convergence {
    pub iterations: usize,
    /// The residual norm over the right-hand side's norm.
    pub residual: f64,
}

/// Solves `A x = b` for a symmetric positive-definite `A` by preconditioned conjugate
/// gradients, starting at `x0` (zeros if none).
pub fn solve(
    a: &Csr,
    b: &[f64],
    x0: Option<&[f64]>,
    tolerance: f64,
    max_iterations: usize,
) -> Result<(Vec<f64>, Convergence), Error> {
    let n = a.n;
    if n == 0 {
        return Ok((
            Vec::new(),
            Convergence {
                iterations: 0,
                residual: 0.0,
            },
        ));
    }
    let diagonal = a.diagonal();
    if diagonal.iter().any(|&d| !(d.is_finite() && d > 0.0)) {
        return Err(Error::Singular(
            "The system is not positive definite: some part of the body is not held by any \
             condition, or a number is not finite"
                .into(),
        ));
    }
    let norm = |v: &[f64]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let b_norm = norm(b);
    let mut x: Vec<f64> = match x0 {
        Some(v) if v.len() == n => v.to_vec(),
        _ => vec![0.0; n],
    };
    if b_norm == 0.0 && x.iter().all(|&v| v == 0.0) {
        return Ok((
            x,
            Convergence {
                iterations: 0,
                residual: 0.0,
            },
        ));
    }
    let scale = if b_norm > 0.0 { b_norm } else { 1.0 };
    let ax = a.mul(&x);
    let mut r: Vec<f64> = b.iter().zip(&ax).map(|(bi, ai)| bi - ai).collect();
    let mut z: Vec<f64> = r.iter().zip(&diagonal).map(|(ri, d)| ri / d).collect();
    let mut p = z.clone();
    let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
    for iteration in 0..=max_iterations {
        let residual = norm(&r) / scale;
        if !residual.is_finite() {
            return Err(Error::Singular("The solution is not finite".into()));
        }
        if residual <= tolerance {
            return Ok((
                x,
                Convergence {
                    iterations: iteration,
                    residual,
                },
            ));
        }
        if iteration == max_iterations {
            return Err(Error::NotConverged(format!(
                "The solver stopped after {max_iterations} iterations with a residual of {residual:.2e}"
            )));
        }
        let ap = a.mul(&p);
        let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
        if !(pap.is_finite() && pap > 0.0) {
            return Err(Error::Singular(
                "The system is not positive definite".into(),
            ));
        }
        let alpha = rz / pap;
        for i in 0..n {
            if let (Some(xi), Some(pi)) = (x.get_mut(i), p.get(i)) {
                *xi += alpha * pi;
            }
            if let (Some(ri), Some(api)) = (r.get_mut(i), ap.get(i)) {
                *ri -= alpha * api;
            }
        }
        z = r.iter().zip(&diagonal).map(|(ri, d)| ri / d).collect();
        let rz_new: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let beta = rz_new / rz;
        rz = rz_new;
        for i in 0..n {
            if let (Some(pi), Some(zi)) = (p.get_mut(i), z.get(i)) {
                *pi = zi + beta * *pi;
            }
        }
    }
    Err(Error::NotConverged("The solver did not start".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_a_small_system_and_adds_duplicates() {
        let mut t = Triplets::new(3);
        // [[4,1,0],[1,3,1],[0,1,2]], with the (0,0) entry split in two.
        t.add(0, 0, 3.0);
        t.add(0, 0, 1.0);
        t.add(0, 1, 1.0);
        t.add(1, 0, 1.0);
        t.add(1, 1, 3.0);
        t.add(1, 2, 1.0);
        t.add(2, 1, 1.0);
        t.add(2, 2, 2.0);
        let a = t.to_csr();
        let x_true = [1.0, -2.0, 3.0];
        let b = a.mul(&x_true);
        let (x, c) = solve(&a, &b, None, 1e-12, 100).expect("solves");
        for (got, want) in x.iter().zip(x_true) {
            assert!((got - want).abs() < 1e-9, "{x:?}");
        }
        assert!(c.residual <= 1e-12);
    }

    #[test]
    fn a_matrix_with_a_zero_diagonal_is_refused() {
        let mut t = Triplets::new(2);
        t.add(0, 0, 1.0);
        let a = t.to_csr();
        assert!(matches!(
            solve(&a, &[1.0, 1.0], None, 1e-10, 10),
            Err(Error::Singular(_))
        ));
    }

    #[test]
    fn fixing_an_unknown_moves_it_to_the_right_hand_side() {
        let mut t = Triplets::new(2);
        t.add(0, 0, 2.0);
        t.add(0, 1, -1.0);
        t.add(1, 0, -1.0);
        t.add(1, 1, 2.0);
        let a = t.to_csr();
        let (r, rhs, free) = a.reduce(&[0.0, 0.0], &[Some(10.0), None]);
        assert_eq!(free, vec![1]);
        assert_eq!(r.n, 1);
        assert_eq!(rhs, vec![10.0]);
    }
}
