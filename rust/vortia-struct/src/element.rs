// SPDX-License-Identifier: GPL-3.0-or-later
//! The member element: Euler–Bernoulli beam-column with six local degrees of freedom
//! `[u1, v1, θ1, u2, v2, θ2]` (axial, transverse, rotation at the start and at the end).
//!
//! The loops here run over those six fixed positions of arrays of known size, and the model has
//! been validated before an element is built, so indexing is on data this module owns.
#![allow(clippy::indexing_slicing)]

use crate::model::{Kind, LoadKind};
use crate::{Error, Result};

/// A 6×6 matrix.
pub type Mat6 = [[f64; 6]; 6];
/// A vector of the six local degrees of freedom.
pub type Vec6 = [f64; 6];

/// The local stiffness matrix of a member of length `l` with axial stiffness `ea` and bending
/// stiffness `ei`. A truss bar has no bending terms.
pub fn local_stiffness(ea: f64, ei: f64, l: f64, kind: Kind) -> Mat6 {
    let mut k = [[0.0; 6]; 6];
    let a = ea / l;
    k[0][0] = a;
    k[0][3] = -a;
    k[3][0] = -a;
    k[3][3] = a;
    if kind == Kind::Frame {
        let c = ei / (l * l * l);
        let b = [
            [12.0, 6.0 * l, -12.0, 6.0 * l],
            [6.0 * l, 4.0 * l * l, -6.0 * l, 2.0 * l * l],
            [-12.0, -6.0 * l, 12.0, -6.0 * l],
            [6.0 * l, 2.0 * l * l, -6.0 * l, 4.0 * l * l],
        ];
        let at = [1usize, 2, 4, 5];
        for (i, &gi) in at.iter().enumerate() {
            for (j, &gj) in at.iter().enumerate() {
                k[gi][gj] = c * b[i][j];
            }
        }
    }
    k
}

/// The geometric stiffness of a member of length `l` carrying the axial force `n` (tension
/// positive): the change of its transverse stiffness when the axial force acts on the deformed
/// shape. A frame member gets the consistent matrix of the Hermite shape functions
/// (`N/30L` times the familiar 36, 3L, 4L², −L² pattern); a truss bar only the string stiffness
/// `N/L` between its transverse displacements. Compression (`n < 0`) softens the member.
pub fn geometric_stiffness(n: f64, l: f64, kind: Kind) -> Mat6 {
    let mut k = [[0.0; 6]; 6];
    if kind == Kind::Frame {
        let c = n / (30.0 * l);
        let b = [
            [36.0, 3.0 * l, -36.0, 3.0 * l],
            [3.0 * l, 4.0 * l * l, -3.0 * l, -l * l],
            [-36.0, -3.0 * l, 36.0, -3.0 * l],
            [3.0 * l, -l * l, -3.0 * l, 4.0 * l * l],
        ];
        let at = [1usize, 2, 4, 5];
        for (i, &gi) in at.iter().enumerate() {
            for (j, &gj) in at.iter().enumerate() {
                k[gi][gj] = c * b[i][j];
            }
        }
    } else {
        let c = n / l;
        k[1][1] = c;
        k[4][4] = c;
        k[1][4] = -c;
        k[4][1] = -c;
    }
    k
}

/// The Hermite shape functions `[N1, N2, N3, N4]` at `x` along a member of length `l`
/// (deflection at the start, rotation at the start, deflection at the end, rotation at the end).
pub fn shape(l: f64, x: f64) -> [f64; 4] {
    let s = x / l;
    [
        1.0 - 3.0 * s * s + 2.0 * s * s * s,
        l * (s - 2.0 * s * s + s * s * s),
        3.0 * s * s - 2.0 * s * s * s,
        l * (-s * s + s * s * s),
    ]
}

/// The slopes of the shape functions at `x`.
pub fn shape_slope(l: f64, x: f64) -> [f64; 4] {
    let s = x / l;
    [
        (-6.0 * s + 6.0 * s * s) / l,
        1.0 - 4.0 * s + 3.0 * s * s,
        (6.0 * s - 6.0 * s * s) / l,
        -2.0 * s + 3.0 * s * s,
    ]
}

/// Four-point Gauss–Legendre nodes and weights on `[-1, 1]` (exact up to degree 7).
const GAUSS: [(f64, f64); 4] = [
    (-0.861_136_311_594_052_6, 0.347_854_845_137_453_86),
    (-0.339_981_043_584_856_3, 0.652_145_154_862_546_1),
    (0.339_981_043_584_856_3, 0.652_145_154_862_546_1),
    (0.861_136_311_594_052_6, 0.347_854_845_137_453_86),
];

/// The nodal loads equivalent to a member load: the forces that, applied at the six degrees of
/// freedom of a member with free ends, do the same work. The fixed-end forces are their
/// negatives.
pub fn equivalent_loads(l: f64, load: LoadKind) -> Vec6 {
    let mut f = [0.0; 6];
    let at = [1usize, 2, 4, 5];
    match load {
        LoadKind::Distributed { w1, w2, from, to } => {
            let half = 0.5 * (to - from);
            let mid = 0.5 * (to + from);
            for (xi, wt) in GAUSS {
                let x = mid + half * xi;
                let q = w1 + (w2 - w1) * (x - from) / (to - from);
                let n = shape(l, x);
                for (k, &g) in at.iter().enumerate() {
                    f[g] += wt * half * q * n[k];
                }
            }
        }
        LoadKind::Point { p, a } => {
            let n = shape(l, a);
            for (k, &g) in at.iter().enumerate() {
                f[g] += p * n[k];
            }
        }
        LoadKind::Moment { m, a } => {
            let n = shape_slope(l, a);
            for (k, &g) in at.iter().enumerate() {
                f[g] += m * n[k];
            }
        }
        LoadKind::AxialUniform { q } => {
            f[0] = 0.5 * q * l;
            f[3] = 0.5 * q * l;
        }
        LoadKind::AxialPoint { p, a } => {
            f[0] = p * (1.0 - a / l);
            f[3] = p * a / l;
        }
    }
    f
}

/// A member's stiffness and equivalent loads with its released rotations condensed away.
#[derive(Debug, Clone)]
pub struct Condensed {
    /// The matrix to assemble (zero rows and columns at the released degrees of freedom).
    pub k_eff: Mat6,
    /// The load vector to assemble.
    pub f_eff: Vec6,
    /// The uncondensed matrix, to recover the end forces.
    pub k_full: Mat6,
    /// The uncondensed load vector.
    pub f_full: Vec6,
    /// Condensed degrees of freedom (2 and/or 5), with the matrices to recover them.
    released: Vec<usize>,
    /// `Krr⁻¹ Krf`, one row per released dof, six columns (zero at the released columns).
    x: Vec<[f64; 6]>,
    /// `Krr⁻¹ fr`.
    y: Vec<f64>,
}

/// Solves a small dense system `a x = b` (size at most 2 here) by Gaussian elimination.
fn solve_small(mut a: Vec<Vec<f64>>, mut b: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
    let n = a.len();
    for c in 0..n {
        let mut p = c;
        for r in c + 1..n {
            if a[r][c].abs() > a[p][c].abs() {
                p = r;
            }
        }
        if a[p][c].abs() < 1e-300 {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let m = a[r][c] / a[c][c];
            let pivot_row = a[c].clone();
            for (k, v) in pivot_row.iter().enumerate().skip(c) {
                a[r][k] -= m * v;
            }
            let row = b[c].clone();
            for (k, v) in row.iter().enumerate() {
                b[r][k] -= m * v;
            }
        }
    }
    for c in (0..n).rev() {
        for k in 0..b[c].len() {
            let mut s = b[c][k];
            for j in c + 1..n {
                s -= a[c][j] * b[j][k];
            }
            b[c][k] = s / a[c][c];
        }
    }
    Some(b)
}

/// Condenses the released rotations out of a member's stiffness and loads.
pub fn condense(
    k: Mat6,
    f: Vec6,
    release_start: bool,
    release_end: bool,
    name: &str,
) -> Result<Condensed> {
    let mut released = Vec::new();
    if release_start {
        released.push(2);
    }
    if release_end {
        released.push(5);
    }
    if released.is_empty() {
        return Ok(Condensed {
            k_eff: k,
            f_eff: f,
            k_full: k,
            f_full: f,
            released,
            x: Vec::new(),
            y: Vec::new(),
        });
    }
    let r = released.len();
    let krr: Vec<Vec<f64>> = released
        .iter()
        .map(|&i| released.iter().map(|&j| k[i][j]).collect())
        .collect();
    // Right-hand sides: the six columns of Krf and then fr as a seventh.
    let rhs: Vec<Vec<f64>> = released
        .iter()
        .map(|&i| {
            let mut row: Vec<f64> = (0..6)
                .map(|j| if released.contains(&j) { 0.0 } else { k[i][j] })
                .collect();
            row.push(f[i]);
            row
        })
        .collect();
    let solved = solve_small(krr, rhs).ok_or_else(|| {
        Error::Mechanism(format!(
            "The hinges of member {name} leave it without bending stiffness"
        ))
    })?;
    let mut x = Vec::new();
    let mut y = Vec::new();
    for row in &solved {
        let mut xr = [0.0; 6];
        for (j, v) in row.iter().take(6).enumerate() {
            xr[j] = *v;
        }
        x.push(xr);
        y.push(row.get(6).copied().unwrap_or(0.0));
    }
    let mut k_eff = [[0.0; 6]; 6];
    let mut f_eff = [0.0; 6];
    for i in 0..6 {
        if released.contains(&i) {
            continue;
        }
        for j in 0..6 {
            if released.contains(&j) {
                continue;
            }
            let mut v = k[i][j];
            for a in 0..r {
                v -= k[i][released[a]] * x[a][j];
            }
            k_eff[i][j] = v;
        }
        let mut v = f[i];
        for a in 0..r {
            v -= k[i][released[a]] * y[a];
        }
        f_eff[i] = v;
    }
    Ok(Condensed {
        k_eff,
        f_eff,
        k_full: k,
        f_full: f,
        released,
        x,
        y,
    })
}

impl Condensed {
    /// The local displacements with the released rotations recovered from the others.
    pub fn complete(&self, mut u: Vec6) -> Vec6 {
        for (a, &i) in self.released.iter().enumerate() {
            let mut v = self.y[a];
            for (x, uj) in self.x[a].iter().zip(u.iter()) {
                v -= x * uj;
            }
            u[i] = v;
        }
        u
    }

    /// The forces the member's ends exert on the member, in local axes.
    pub fn end_forces(&self, u: Vec6) -> Vec6 {
        let u = self.complete(u);
        let mut out = [0.0; 6];
        for (i, slot) in out.iter_mut().enumerate() {
            let mut s = -self.f_full[i];
            for (k, uj) in self.k_full[i].iter().zip(u.iter()) {
                s += k * uj;
            }
            *slot = s;
        }
        // A released moment is zero; remove the round-off.
        for &i in &self.released {
            out[i] = 0.0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_uniform_load_gives_the_fixed_end_forces_of_the_textbook() {
        // w = -10 N/m (down) on 4 m: reactions wL/2 up, moments wL²/12.
        let l = 4.0;
        let f = equivalent_loads(
            l,
            LoadKind::Distributed {
                w1: -10.0,
                w2: -10.0,
                from: 0.0,
                to: l,
            },
        );
        assert!((f[1] - -20.0).abs() < 1e-12 && (f[4] - -20.0).abs() < 1e-12);
        assert!((f[2] - -10.0 * l * l / 12.0).abs() < 1e-12);
        assert!((f[5] - 10.0 * l * l / 12.0).abs() < 1e-12);
    }

    #[test]
    fn a_central_point_load_gives_pl_over_8() {
        let l = 6.0;
        let f = equivalent_loads(l, LoadKind::Point { p: -8.0, a: 3.0 });
        assert!((f[1] - -4.0).abs() < 1e-12);
        assert!((f[2] - -8.0 * l / 8.0).abs() < 1e-12);
        assert!((f[5] - 8.0 * l / 8.0).abs() < 1e-12);
    }

    #[test]
    fn a_triangular_load_gives_the_textbook_fixed_end_moments() {
        // Load rising from 0 to w at the end: M_start = wL²/30, M_end = wL²/20 (magnitudes).
        let (w, l) = (-12.0, 5.0);
        let f = equivalent_loads(
            l,
            LoadKind::Distributed {
                w1: 0.0,
                w2: w,
                from: 0.0,
                to: l,
            },
        );
        assert!((f[2].abs() - w.abs() * l * l / 30.0).abs() < 1e-9);
        assert!((f[5].abs() - w.abs() * l * l / 20.0).abs() < 1e-9);
        assert!((f[1] + f[4] - w * l / 2.0).abs() < 1e-9);
    }

    #[test]
    fn a_hinge_at_the_end_leaves_the_propped_cantilever_stiffness() {
        let (ei, l) = (1000.0, 2.0);
        let k = local_stiffness(1e9, ei, l, Kind::Frame);
        let c = condense(k, [0.0; 6], false, true, "m").unwrap();
        // 3EI/L³ on the transverse dof of a cantilever propped at the hinge side.
        assert!((c.k_eff[1][1] - 3.0 * ei / (l * l * l)).abs() < 1e-9);
        assert!((c.k_eff[2][2] - 3.0 * ei / l).abs() < 1e-9);
    }
}
