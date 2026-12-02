// SPDX-License-Identifier: GPL-3.0-or-later
//! The small numerical helpers the relations share: a bracketed root finder, the error
//! function and a dense linear solve.

use crate::{Error, Result, domain};

/// A root of `f` in `[lo, hi]` by Brent's method; `f(lo)` and `f(hi)` must differ in sign.
///
/// Converges to `tol` in the argument (and exactly on an endpoint that is already a root).
pub fn brent(mut f: impl FnMut(f64) -> f64, lo: f64, hi: f64, tol: f64) -> Result<f64> {
    let (mut a, mut b) = (lo, hi);
    let (mut fa, mut fb) = (f(a), f(b));
    if !fa.is_finite() || !fb.is_finite() {
        return domain("the function is not finite at the ends of the bracket");
    }
    if fa == 0.0 {
        return Ok(a);
    }
    if fb == 0.0 {
        return Ok(b);
    }
    if fa * fb > 0.0 {
        return Err(Error::NoSolution {
            what: format!(
                "no root between {lo} and {hi}: the function has the same sign at both ends"
            ),
        });
    }
    let (mut c, mut fc) = (a, fa);
    let mut d = b - a;
    let mut e = d;
    for _ in 0..200 {
        if fb * fc > 0.0 {
            c = a;
            fc = fa;
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            a = b;
            b = c;
            c = a;
            fa = fb;
            fb = fc;
            fc = fa;
        }
        let tol1 = 2.0 * f64::EPSILON * b.abs() + 0.5 * tol;
        let xm = 0.5 * (c - b);
        if xm.abs() <= tol1 || fb == 0.0 {
            return Ok(b);
        }
        if e.abs() >= tol1 && fa.abs() > fb.abs() {
            let s = fb / fa;
            let (mut p, mut q);
            if a == c {
                p = 2.0 * xm * s;
                q = 1.0 - s;
            } else {
                let q0 = fa / fc;
                let r = fb / fc;
                p = s * (2.0 * xm * q0 * (q0 - r) - (b - a) * (r - 1.0));
                q = (q0 - 1.0) * (r - 1.0) * (s - 1.0);
            }
            if p > 0.0 {
                q = -q;
            }
            p = p.abs();
            if 2.0 * p < (3.0 * xm * q - (tol1 * q).abs()).min((e * q).abs()) {
                e = d;
                d = p / q;
            } else {
                d = xm;
                e = d;
            }
        } else {
            d = xm;
            e = d;
        }
        a = b;
        fa = fb;
        b += if d.abs() > tol1 { d } else { tol1.copysign(xm) };
        fb = f(b);
        if !fb.is_finite() {
            return domain("the function is not finite inside the bracket");
        }
    }
    Err(Error::NoConvergence {
        what: "the root search".into(),
    })
}

/// The error function, to about 1e-15 absolute: its Taylor series up to `|x| = 3` and the
/// continued fraction of `erfc` beyond.
#[must_use]
pub fn erf(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if x.abs() <= 3.0 {
        let mut term = x;
        let mut sum = x;
        let x2 = x * x;
        let mut n = 0.0_f64;
        while term.abs() > 1e-17 * sum.abs().max(1e-300) && n < 200.0 {
            n += 1.0;
            term *= -x2 / n;
            sum += term / (2.0 * n + 1.0);
        }
        2.0 / std::f64::consts::PI.sqrt() * sum
    } else {
        (1.0 - erfc_large(x.abs())).copysign(x)
    }
}

/// The complementary error function, accurate in relative terms for large `x` too.
#[must_use]
pub fn erfc(x: f64) -> f64 {
    if x.is_nan() {
        f64::NAN
    } else if x.abs() <= 3.0 {
        1.0 - erf(x)
    } else if x > 0.0 {
        erfc_large(x)
    } else {
        2.0 - erfc_large(-x)
    }
}

/// `erfc(x)` for `x > 3` by Lentz's evaluation of its continued fraction.
fn erfc_large(x: f64) -> f64 {
    // erfc(x) = exp(-x^2)/(x sqrt(pi)) * 1/(1+ 1/(2x^2)/(1+ 2/(2x^2)/(1+ ...)))
    let mut f = 0.0_f64;
    for k in (1..=60).rev() {
        f = (f64::from(k) * 0.5) / (x + f);
    }
    (-x * x).exp() / (std::f64::consts::PI.sqrt() * (x + f))
}

/// Solves the dense system `a x = b` (`a` row-major, `n * n`) by Gaussian elimination with
/// partial pivoting.
pub fn solve_linear(a: &[f64], b: &[f64]) -> Result<Vec<f64>> {
    let n = b.len();
    if a.len() != n * n {
        return domain(format!(
            "the matrix has {} entries for {n} unknowns, expected {}",
            a.len(),
            n * n
        ));
    }
    let width = n + 1;
    let mut m: Vec<f64> = Vec::with_capacity(n * width);
    for (row, rhs) in a.chunks(n.max(1)).zip(b) {
        m.extend_from_slice(row);
        m.push(*rhs);
    }
    let at = |m: &[f64], r: usize, c: usize| m.get(r * width + c).copied().unwrap_or(0.0);
    for col in 0..n {
        let mut pivot = col;
        let mut best = at(&m, col, col).abs();
        for r in col + 1..n {
            let v = at(&m, r, col).abs();
            if v > best {
                best = v;
                pivot = r;
            }
        }
        if !best.is_finite() || best < 1e-300 {
            return Err(Error::NoSolution {
                what: "the system is singular".into(),
            });
        }
        if pivot != col {
            for c in 0..width {
                let (i, j) = (col * width + c, pivot * width + c);
                m.swap(i, j);
            }
        }
        let diag = at(&m, col, col);
        for r in col + 1..n {
            let factor = at(&m, r, col) / diag;
            if factor == 0.0 {
                continue;
            }
            for c in col..width {
                let sub = factor * at(&m, col, c);
                if let Some(v) = m.get_mut(r * width + c) {
                    *v -= sub;
                }
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let mut s = at(&m, r, n);
        for c in r + 1..n {
            s -= at(&m, r, c) * x.get(c).copied().unwrap_or(0.0);
        }
        if let Some(slot) = x.get_mut(r) {
            *slot = s / at(&m, r, r);
        }
    }
    Ok(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brent_finds_the_cube_root_of_two() {
        let x = brent(|x| x * x * x - 2.0, 0.0, 2.0, 1e-14).unwrap();
        assert!((x - 2.0_f64.cbrt()).abs() < 1e-13);
    }

    #[test]
    fn brent_refuses_a_bracket_without_a_sign_change() {
        assert!(brent(|x| x * x + 1.0, -1.0, 1.0, 1e-12).is_err());
    }

    #[test]
    fn erf_matches_published_values() {
        // Abramowitz & Stegun table 7.1.
        assert!((erf(0.5) - 0.520_499_877_813_046_5).abs() < 1e-14);
        assert!((erf(1.0) - 0.842_700_792_949_714_9).abs() < 1e-14);
        assert!((erf(2.0) - 0.995_322_265_018_952_7).abs() < 1e-14);
        assert!((erf(-1.0) + 0.842_700_792_949_714_9).abs() < 1e-14);
        assert!((erfc(5.0) - 1.537_459_794_428_035e-12).abs() < 1e-24);
        assert!((erf(4.0) - 0.999_999_984_582_742_1).abs() < 1e-14);
    }

    #[test]
    fn a_linear_system_is_solved_with_pivoting() {
        // Needs a row swap: the first pivot is zero.
        let x = solve_linear(&[0.0, 2.0, 1.0, 1.0], &[4.0, 3.0]).unwrap();
        assert!((x[0] - 1.0).abs() < 1e-14 && (x[1] - 2.0).abs() < 1e-14);
        assert!(solve_linear(&[1.0, 2.0, 2.0, 4.0], &[1.0, 2.0]).is_err());
        assert!(solve_linear(&[1.0, 2.0, 3.0], &[1.0, 2.0]).is_err());
    }
}
