// SPDX-License-Identifier: GPL-3.0-or-later
//! Modal analysis: the natural frequencies and mode shapes of a structure.
//!
//! The members get consistent mass matrices (axial and Euler–Bernoulli bending, with the
//! hinges condensed out like the stiffness), the nodes get their lumped masses, and the
//! generalised problem `K φ = ω² M φ` is solved on the free degrees of freedom. With
//! `K = L Lᵀ` the problem becomes the ordinary symmetric one `A y = μ y` with
//! `A = L⁻¹ M L⁻ᵀ`, `μ = 1/ω²` and `φ = L⁻ᵀ y`, which a Householder reduction and the implicit
//! QL iteration solve; degrees of freedom that carry no mass give `μ = 0` and no mode.
//!
//! The shapes are normalised to `φᵀ M φ = 1` for the participation factors and then scaled so
//! that the largest translation of each mode is one metre, to be drawn. Rotary inertia and shear
//! deformation are ignored, as in the static element.
#![allow(clippy::indexing_slicing)]

use crate::element::{Mat6, condense, geometric_stiffness, local_stiffness};
use crate::model::{Kind, Model};
use crate::solver::{DIRECTIONS, Geo, rotation, to_global};
use crate::{Error, Result};

/// The most modes one analysis returns.
pub const MAX_MODES: usize = 40;
/// The most free degrees of freedom a modal analysis accepts (the eigenproblem is dense).
pub const MAX_FREE_DOFS: usize = 600;

/// One natural mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Mode {
    /// Its number, from 1 (the lowest frequency).
    pub number: usize,
    /// Circular frequency (rad/s).
    pub omega: f64,
    /// Frequency (Hz).
    pub frequency: f64,
    /// Period (s).
    pub period: f64,
    /// The shape at every node (horizontal, vertical, rotation), scaled so that the largest
    /// translation is 1.
    pub shape: Vec<[f64; 3]>,
    /// Participation factors for a horizontal and a vertical base motion, for the shape
    /// normalised to unit modal mass (√kg).
    pub participation: [f64; 2],
    /// Effective modal mass for the horizontal and the vertical direction (kg).
    pub effective_mass: [f64; 2],
    /// The effective modal mass over the total mass of the structure.
    pub mass_ratio: [f64; 2],
}

/// The result of a modal analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct Modal {
    /// The modes, from the lowest frequency up.
    pub modes: Vec<Mode>,
    /// The mass of the structure: its members and the lumped masses (kg).
    pub total_mass: f64,
    /// The sum of the mass ratios of the modes found, horizontal and vertical.
    pub cumulative: [f64; 2],
    /// Free degrees of freedom the problem had.
    pub free_dofs: usize,
    /// Things the engineer should know (a rotation held, modes beyond the count asked).
    pub notes: Vec<String>,
}

/// The consistent mass matrix of a member in local axes (`m` is the mass per metre).
fn local_mass(m: f64, l: f64, kind: Kind) -> Mat6 {
    let mut out = [[0.0; 6]; 6];
    let c = m * l / 6.0;
    // Axial and, for a bar with no bending, the transverse inertia of the same shape.
    let lines: &[[usize; 2]] = if kind == Kind::Frame {
        &[[0, 3]]
    } else {
        &[[0, 3], [1, 4]]
    };
    for &[a, b] in lines {
        out[a][a] = 2.0 * c;
        out[b][b] = 2.0 * c;
        out[a][b] = c;
        out[b][a] = c;
    }
    if kind == Kind::Frame {
        let c = m * l / 420.0;
        let b = [
            [156.0, 22.0 * l, 54.0, -13.0 * l],
            [22.0 * l, 4.0 * l * l, 13.0 * l, -3.0 * l * l],
            [54.0, 13.0 * l, 156.0, -22.0 * l],
            [-13.0 * l, -3.0 * l * l, -22.0 * l, 4.0 * l * l],
        ];
        let at = [1usize, 2, 4, 5];
        for (i, &gi) in at.iter().enumerate() {
            for (j, &gj) in at.iter().enumerate() {
                out[gi][gj] = c * b[i][j];
            }
        }
    }
    out
}

/// `Tᵀ M T` for a mass or a geometric stiffness, where `T` maps the retained degrees of freedom
/// to all six.
pub(crate) fn condense_matrix(m: &Mat6, t: &Mat6) -> Mat6 {
    let mut mt = [[0.0; 6]; 6];
    for i in 0..6 {
        for j in 0..6 {
            for k in 0..6 {
                mt[i][j] += m[i][k] * t[k][j];
            }
        }
    }
    let mut out = [[0.0; 6]; 6];
    for i in 0..6 {
        for j in 0..6 {
            for k in 0..6 {
                out[i][j] += t[k][i] * mt[k][j];
            }
        }
    }
    out
}

/// Cholesky factor `L` (lower, row-major) of a symmetric positive-definite matrix, or the
/// index of the first pivot that is not positive.
fn cholesky(mut a: Vec<f64>, n: usize, diag: &[f64]) -> std::result::Result<Vec<f64>, usize> {
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        if d <= 1e-11 * diag[j].max(f64::MIN_POSITIVE) {
            return Err(j);
        }
        let d = d.sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut s = a[i * n + j];
            for k in 0..j {
                s -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = s / d;
        }
    }
    for i in 0..n {
        for j in i + 1..n {
            a[i * n + j] = 0.0;
        }
    }
    Ok(a)
}

/// Solves `L x = b` in place.
fn forward(l: &[f64], n: usize, b: &mut [f64]) {
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s -= l[i * n + k] * b[k];
        }
        b[i] = s / l[i * n + i];
    }
}

/// Solves `Lᵀ x = b` in place.
pub(crate) fn backward(l: &[f64], n: usize, b: &mut [f64]) {
    for i in (0..n).rev() {
        let mut s = b[i];
        for k in i + 1..n {
            s -= l[k * n + i] * b[k];
        }
        b[i] = s / l[i * n + i];
    }
}

/// The solution of `K φ = ω² M φ` on the free degrees of freedom: `μ = 1/ω²` ascending, the
/// eigenvectors `y` of `A = L⁻¹ M L⁻ᵀ` (the columns of the row-major matrix) and the Cholesky
/// factor `L` of `K`, from which `φ = L⁻ᵀ y`.
pub(crate) struct Generalised {
    pub(crate) mu: Vec<f64>,
    pub(crate) y: Vec<f64>,
    pub(crate) l: Vec<f64>,
}

/// Solves the generalised eigenproblem of a stiffness `kf` and a mass `mf` (both `nf × nf`,
/// by rows). A stiffness that is not positive definite gives the index of the first pivot that
/// fails to `unstable`, so the caller can say which degree of freedom nothing holds.
pub(crate) fn generalised(
    kf: Vec<f64>,
    mf: &[f64],
    nf: usize,
    diag: &[f64],
    unstable: impl FnOnce(usize) -> Error,
) -> Result<Generalised> {
    let l = cholesky(kf, nf, diag).map_err(unstable)?;
    // A = L⁻¹ M L⁻ᵀ: first X = L⁻¹ M column by column, then A = L⁻¹ Xᵀ.
    let mut x = vec![0.0; nf * nf];
    let mut column = vec![0.0; nf];
    for j in 0..nf {
        for i in 0..nf {
            column[i] = mf[i * nf + j];
        }
        forward(&l, nf, &mut column);
        for i in 0..nf {
            x[i * nf + j] = column[i];
        }
    }
    let mut a = vec![0.0; nf * nf];
    for j in 0..nf {
        for i in 0..nf {
            column[i] = x[j * nf + i];
        }
        forward(&l, nf, &mut column);
        for i in 0..nf {
            a[i * nf + j] = column[i];
        }
    }
    for i in 0..nf {
        for j in i + 1..nf {
            let s = 0.5 * (a[i * nf + j] + a[j * nf + i]);
            a[i * nf + j] = s;
            a[j * nf + i] = s;
        }
    }
    let (mu, y) = symmetric_eigen(&a, nf)?;
    Ok(Generalised { mu, y, l })
}

/// Eigenvalues (ascending) and eigenvectors (the columns of the row-major matrix) of a
/// symmetric matrix, by Householder tridiagonalisation and the implicit QL iteration.
pub(crate) fn symmetric_eigen(a: &[f64], n: usize) -> Result<(Vec<f64>, Vec<f64>)> {
    let mut v = a.to_vec();
    let mut d = vec![0.0; n];
    let mut e = vec![0.0; n];
    if n == 0 {
        return Ok((d, v));
    }
    for j in 0..n {
        d[j] = v[(n - 1) * n + j];
    }
    for i in (1..n).rev() {
        let mut scale = 0.0;
        let mut h = 0.0;
        for dk in d.iter().take(i) {
            scale += dk.abs();
        }
        if scale == 0.0 {
            e[i] = d[i - 1];
            for j in 0..i {
                d[j] = v[(i - 1) * n + j];
                v[i * n + j] = 0.0;
                v[j * n + i] = 0.0;
            }
        } else {
            for dk in d.iter_mut().take(i) {
                *dk /= scale;
                h += *dk * *dk;
            }
            let mut f = d[i - 1];
            let mut g = h.sqrt();
            if f > 0.0 {
                g = -g;
            }
            e[i] = scale * g;
            h -= f * g;
            d[i - 1] = f - g;
            for ej in e.iter_mut().take(i) {
                *ej = 0.0;
            }
            for j in 0..i {
                f = d[j];
                v[j * n + i] = f;
                g = e[j] + v[j * n + j] * f;
                for k in j + 1..i {
                    g += v[k * n + j] * d[k];
                    e[k] += v[k * n + j] * f;
                }
                e[j] = g;
            }
            f = 0.0;
            for j in 0..i {
                e[j] /= h;
                f += e[j] * d[j];
            }
            let hh = f / (h + h);
            for j in 0..i {
                e[j] -= hh * d[j];
            }
            for j in 0..i {
                f = d[j];
                g = e[j];
                for k in j..i {
                    v[k * n + j] -= f * e[k] + g * d[k];
                }
                d[j] = v[(i - 1) * n + j];
                v[i * n + j] = 0.0;
            }
        }
        d[i] = h;
    }
    for i in 0..n - 1 {
        v[(n - 1) * n + i] = v[i * n + i];
        v[i * n + i] = 1.0;
        let h = d[i + 1];
        if h != 0.0 {
            for k in 0..=i {
                d[k] = v[k * n + i + 1] / h;
            }
            for j in 0..=i {
                let mut g = 0.0;
                for k in 0..=i {
                    g += v[k * n + i + 1] * v[k * n + j];
                }
                for k in 0..=i {
                    v[k * n + j] -= g * d[k];
                }
            }
        }
        for k in 0..=i {
            v[k * n + i + 1] = 0.0;
        }
    }
    for j in 0..n {
        d[j] = v[(n - 1) * n + j];
        v[(n - 1) * n + j] = 0.0;
    }
    v[(n - 1) * n + n - 1] = 1.0;
    e[0] = 0.0;

    for i in 1..n {
        e[i - 1] = e[i];
    }
    e[n - 1] = 0.0;
    let mut f = 0.0;
    let mut tst1: f64 = 0.0;
    let eps = f64::EPSILON;
    for l in 0..n {
        tst1 = tst1.max(d[l].abs() + e[l].abs());
        let mut m = l;
        while m < n - 1 && e[m].abs() > eps * tst1 {
            m += 1;
        }
        if m > l {
            let mut iterations = 0;
            loop {
                iterations += 1;
                if iterations > 200 {
                    return Err(Error::Invalid(
                        "The modal problem did not converge; check the masses and the stiffness"
                            .into(),
                    ));
                }
                let mut g = d[l];
                let mut p = (d[l + 1] - g) / (2.0 * e[l]);
                let mut r = p.hypot(1.0);
                if p < 0.0 {
                    r = -r;
                }
                d[l] = e[l] / (p + r);
                d[l + 1] = e[l] * (p + r);
                let dl1 = d[l + 1];
                let mut h = g - d[l];
                for di in d.iter_mut().take(n).skip(l + 2) {
                    *di -= h;
                }
                f += h;
                p = d[m];
                let mut c = 1.0;
                let mut c2 = c;
                let mut c3 = c;
                let el1 = e[l + 1];
                let mut s = 0.0;
                let mut s2 = 0.0;
                for i in (l..m).rev() {
                    c3 = c2;
                    c2 = c;
                    s2 = s;
                    g = c * e[i];
                    h = c * p;
                    r = p.hypot(e[i]);
                    e[i + 1] = s * r;
                    s = e[i] / r;
                    c = p / r;
                    p = c * d[i] - s * g;
                    d[i + 1] = h + s * (c * g + s * d[i]);
                    for k in 0..n {
                        h = v[k * n + i + 1];
                        v[k * n + i + 1] = s * v[k * n + i] + c * h;
                        v[k * n + i] = c * v[k * n + i] - s * h;
                    }
                }
                p = -s * s2 * c3 * el1 * e[l] / dl1;
                e[l] = s * p;
                d[l] = c * p;
                if e[l].abs() <= eps * tst1 {
                    break;
                }
            }
        }
        d[l] += f;
        e[l] = 0.0;
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| d[a].total_cmp(&d[b]));
    let values = order.iter().map(|&i| d[i]).collect();
    let mut vectors = vec![0.0; n * n];
    for (new, &old) in order.iter().enumerate() {
        for k in 0..n {
            vectors[k * n + new] = v[k * n + old];
        }
    }
    Ok((values, vectors))
}

/// The global stiffness and mass matrices, the total mass and which degrees of freedom are held.
pub(crate) struct Assembly {
    pub(crate) k: Vec<f64>,
    pub(crate) m: Vec<f64>,
    /// The geometric stiffness of the axial forces asked for; empty when none were.
    pub(crate) kg: Vec<f64>,
    pub(crate) fixed: Vec<bool>,
    pub(crate) total_mass: f64,
    pub(crate) notes: Vec<String>,
}

pub(crate) fn assemble(model: &Model) -> Result<Assembly> {
    assemble_with(model, None)
}

/// [`assemble`], and with the axial force of every member (tension positive) the geometric
/// stiffness those forces give, condensed like the stiffness.
pub(crate) fn assemble_with(model: &Model, axial: Option<&[f64]>) -> Result<Assembly> {
    let nn = model.nodes.len();
    let n = 3 * nn;
    let mut k_glob = vec![0.0; n * n];
    let mut m_glob = vec![0.0; n * n];
    let mut g_glob = vec![0.0; if axial.is_some() { n * n } else { 0 }];
    let mut has_rotation = vec![false; nn];
    let mut has_member = vec![false; nn];
    let mut total_mass = 0.0;
    for (idx, m) in model.members.iter().enumerate() {
        let (a, b) = (&model.nodes[m.start], &model.nodes[m.end]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let l = dx.hypot(dy);
        let geo = Geo {
            l,
            c: dx / l,
            s: dy / l,
        };
        let mat = &model.materials[m.material];
        let sec = &model.sections[m.section];
        let (rs, re) = if m.kind == Kind::Frame {
            (m.release_start, m.release_end)
        } else {
            (false, false)
        };
        let k = local_stiffness(mat.e * sec.a, mat.e * sec.i, l, m.kind);
        let cond = condense(k, [0.0; 6], rs, re, &m.name)?;
        // The map from the retained degrees of freedom to the six of the element.
        let mut t = [[0.0; 6]; 6];
        for j in 0..6 {
            if (j == 2 && rs) || (j == 5 && re) {
                continue;
            }
            let mut unit = [0.0; 6];
            unit[j] = 1.0;
            let full = cond.complete(unit);
            for (i, row) in t.iter_mut().enumerate() {
                row[j] = full[i];
            }
        }
        let per_metre = mat.density * sec.a;
        total_mass += per_metre * l;
        let mass = condense_matrix(&local_mass(per_metre, l, m.kind), &t);
        let rot = rotation(&geo);
        let kg = to_global(&cond.k_eff, &rot);
        let mg = to_global(&mass, &rot);
        let gg = axial.map(|ax| {
            let n_axial = ax.get(idx).copied().unwrap_or(0.0);
            to_global(
                &condense_matrix(&geometric_stiffness(n_axial, l, m.kind), &t),
                &rot,
            )
        });
        let nodes = [m.start, m.end];
        for (ia, &na) in nodes.iter().enumerate() {
            has_member[na] = true;
            if m.kind == Kind::Frame && !(ia == 0 && rs) && !(ia == 1 && re) {
                has_rotation[na] = true;
            }
            for (ib, &nb) in nodes.iter().enumerate() {
                for d in 0..3 {
                    for e in 0..3 {
                        let at = (3 * na + d) * n + 3 * nb + e;
                        k_glob[at] += kg[3 * ia + d][3 * ib + e];
                        m_glob[at] += mg[3 * ia + d][3 * ib + e];
                        if let Some(gg) = &gg {
                            g_glob[at] += gg[3 * ia + d][3 * ib + e];
                        }
                    }
                }
            }
        }
    }
    for lump in &model.node_masses {
        total_mass += lump.mass;
        for d in 0..2 {
            let g = 3 * lump.node + d;
            m_glob[g * n + g] += lump.mass;
        }
    }
    let mut fixed = vec![false; n];
    let mut spring = vec![0.0; n];
    for s in &model.supports {
        for d in 0..3 {
            let g = 3 * s.node + d;
            fixed[g] |= s.fixed[d];
            spring[g] += s.spring[d];
        }
    }
    for g in 0..n {
        if !fixed[g] && spring[g] > 0.0 {
            k_glob[g * n + g] += spring[g];
        }
    }
    let mut notes = Vec::new();
    for i in 0..nn {
        let name = &model.nodes[i].name;
        if !has_member[i] {
            notes.push(format!("Node {name} has no member; it is held in place."));
            for d in 0..3 {
                fixed[3 * i + d] = true;
            }
        } else if !has_rotation[i] && !fixed[3 * i + 2] && spring[3 * i + 2] == 0.0 {
            fixed[3 * i + 2] = true;
            notes.push(format!(
                "The rotation of node {name} is resisted by no member; it is held at zero."
            ));
        }
    }
    Ok(Assembly {
        k: k_glob,
        m: m_glob,
        kg: g_glob,
        fixed,
        total_mass,
        notes,
    })
}

/// Scales a mode shape so that its largest translation is 1 (its largest rotation when nothing
/// translates), with the sign that makes that largest entry positive.
pub(crate) fn normalise_shape(shape: &mut [[f64; 3]]) {
    let biggest = shape
        .iter()
        .map(|s| s[0].hypot(s[1]))
        .fold(0.0_f64, f64::max);
    let scale = if biggest > 0.0 {
        biggest
    } else {
        shape.iter().flatten().fold(0.0_f64, |m, v| m.max(v.abs()))
    };
    let flip = shape
        .iter()
        .flatten()
        .fold((0.0_f64, 1.0_f64), |(m, sign), &v| {
            if v.abs() > m {
                (v.abs(), v.signum())
            } else {
                (m, sign)
            }
        })
        .1;
    if scale > 0.0 {
        for s in shape.iter_mut().flatten() {
            *s *= flip / scale;
        }
    }
}

/// The natural modes of the model, the lowest `count` of them (at most [`MAX_MODES`]).
///
/// The loads of the model are ignored: this is the free vibration of the structure with its
/// supports and springs. The model needs mass, from the density of the materials or from
/// lumped masses on nodes.
pub fn modal(model: &Model, count: usize) -> Result<Modal> {
    model.validate()?;
    if count == 0 || count > MAX_MODES {
        return Err(Error::Invalid(format!(
            "Ask for between 1 and {MAX_MODES} modes, got {count}"
        )));
    }
    let nn = model.nodes.len();
    let n = 3 * nn;
    let asm = assemble(model)?;
    if asm.total_mass <= 0.0 {
        return Err(Error::Invalid(
            "The model has no mass: give the materials a density (rho=) or put a mass on a node"
                .into(),
        ));
    }
    let free: Vec<usize> = (0..n).filter(|&g| !asm.fixed[g]).collect();
    let nf = free.len();
    if nf == 0 {
        return Err(Error::Mechanism(
            "Nothing can move: every degree of freedom is held".into(),
        ));
    }
    if nf > MAX_FREE_DOFS {
        return Err(Error::Invalid(format!(
            "The model has {nf} free degrees of freedom; modal analysis takes at most {MAX_FREE_DOFS}"
        )));
    }
    let mut kf = vec![0.0; nf * nf];
    let mut mf = vec![0.0; nf * nf];
    let mut diag = vec![0.0; nf];
    for (i, &gi) in free.iter().enumerate() {
        for (j, &gj) in free.iter().enumerate() {
            kf[i * nf + j] = asm.k[gi * n + gj];
            mf[i * nf + j] = asm.m[gi * n + gj];
        }
        diag[i] = kf[i * nf + i];
    }
    let Generalised { mu, y, l } = generalised(kf, &mf, nf, &diag, |j| {
        let g = free[j];
        Error::Mechanism(format!(
            "The structure is not stable: nothing stops the {} of node {}. \
             Check that the supports hold it and that its members are connected",
            DIRECTIONS[g % 3],
            model.nodes[g / 3].name
        ))
    })?;
    let mu_max = mu.last().copied().unwrap_or(0.0);
    if !(mu_max.is_finite() && mu_max > 0.0) {
        return Err(Error::Invalid(
            "The model has no mass on its free degrees of freedom".into(),
        ));
    }
    // The rigid motion of the whole structure, supports included, in each direction: `M r` on the
    // free degrees of freedom.
    let influence: Vec<Vec<f64>> = (0..2)
        .map(|d| {
            free.iter()
                .map(|&gi| (0..nn).map(|node| asm.m[gi * n + 3 * node + d]).sum())
                .collect()
        })
        .collect();
    let mut notes = asm.notes;
    let mut modes = Vec::new();
    let mut cumulative = [0.0; 2];
    for (rank, idx) in (0..nf).rev().enumerate() {
        if rank >= count {
            break;
        }
        let mu_i = mu[idx];
        if mu_i <= 1e-13 * mu_max {
            break;
        }
        // φ = L⁻ᵀ y / √μ has unit modal mass.
        let mut phi: Vec<f64> = (0..nf).map(|k| y[k * nf + idx]).collect();
        backward(&l, nf, &mut phi);
        let norm = mu_i.sqrt();
        for p in &mut phi {
            *p /= norm;
        }
        let mut participation = [0.0; 2];
        for (d, slot) in participation.iter_mut().enumerate() {
            *slot = phi.iter().zip(&influence[d]).map(|(p, w)| p * w).sum();
        }
        let mut shape = vec![[0.0; 3]; nn];
        for (&g, p) in free.iter().zip(&phi) {
            shape[g / 3][g % 3] = *p;
        }
        normalise_shape(&mut shape);
        let effective_mass = [
            participation[0] * participation[0],
            participation[1] * participation[1],
        ];
        let mass_ratio = [
            effective_mass[0] / asm.total_mass,
            effective_mass[1] / asm.total_mass,
        ];
        cumulative[0] += mass_ratio[0];
        cumulative[1] += mass_ratio[1];
        let omega = 1.0 / norm;
        modes.push(Mode {
            number: rank + 1,
            omega,
            frequency: omega / std::f64::consts::TAU,
            period: std::f64::consts::TAU / omega,
            shape,
            participation,
            effective_mass,
            mass_ratio,
        });
    }
    if modes.len() < count {
        notes.push(format!(
            "The model has {} modes with mass; {count} were asked for.",
            modes.len()
        ));
    }
    Ok(Modal {
        modes,
        total_mass: asm.total_mass,
        cumulative,
        free_dofs: nf,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jacobi(a: &[f64], n: usize) -> Vec<f64> {
        let mut a = a.to_vec();
        for _ in 0..100 {
            let mut off = 0.0;
            for i in 0..n {
                for j in 0..n {
                    if i != j {
                        off += a[i * n + j] * a[i * n + j];
                    }
                }
            }
            if off < 1e-24 {
                break;
            }
            for p in 0..n {
                for q in p + 1..n {
                    let apq = a[p * n + q];
                    if apq.abs() < 1e-300 {
                        continue;
                    }
                    let theta = (a[q * n + q] - a[p * n + p]) / (2.0 * apq);
                    let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                    let t = if theta == 0.0 { 1.0 } else { t };
                    let c = 1.0 / (t * t + 1.0).sqrt();
                    let s = t * c;
                    for k in 0..n {
                        let (akp, akq) = (a[k * n + p], a[k * n + q]);
                        a[k * n + p] = c * akp - s * akq;
                        a[k * n + q] = s * akp + c * akq;
                    }
                    for k in 0..n {
                        let (apk, aqk) = (a[p * n + k], a[q * n + k]);
                        a[p * n + k] = c * apk - s * aqk;
                        a[q * n + k] = s * apk + c * aqk;
                    }
                }
            }
        }
        let mut d: Vec<f64> = (0..n).map(|i| a[i * n + i]).collect();
        d.sort_by(f64::total_cmp);
        d
    }

    fn matrix(n: usize) -> Vec<f64> {
        // A deterministic symmetric matrix with a spread of eigenvalues.
        let mut a = vec![0.0; n * n];
        for i in 0..n {
            for j in 0..=i {
                let v = (((i * 7 + j * 13 + 3) % 17) as f64 - 8.0) / 5.0;
                a[i * n + j] = v;
                a[j * n + i] = v;
            }
            a[i * n + i] += (i as f64) * 0.7;
        }
        a
    }

    #[test]
    fn the_eigen_solver_agrees_with_jacobi_and_reconstructs_the_matrix() {
        for n in [1, 2, 3, 7, 12] {
            let a = matrix(n);
            let (values, vectors) = symmetric_eigen(&a, n).unwrap();
            let reference = jacobi(&a, n);
            for (x, y) in values.iter().zip(&reference) {
                assert!((x - y).abs() < 1e-9 * (1.0 + y.abs()), "n={n}: {x} vs {y}");
            }
            // A v = λ v for every pair, and the vectors are orthonormal.
            for (j, lambda) in values.iter().enumerate() {
                for i in 0..n {
                    let mut av = 0.0;
                    for k in 0..n {
                        av += a[i * n + k] * vectors[k * n + j];
                    }
                    assert!((av - lambda * vectors[i * n + j]).abs() < 1e-9, "n={n}");
                }
                for other in 0..n {
                    let dot: f64 = (0..n)
                        .map(|k| vectors[k * n + j] * vectors[k * n + other])
                        .sum();
                    let want = if j == other { 1.0 } else { 0.0 };
                    assert!((dot - want).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn a_diagonal_matrix_is_its_own_eigenproblem() {
        let a = [3.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0];
        let (values, _) = symmetric_eigen(&a, 3).unwrap();
        assert_eq!(values.len(), 3);
        assert!((values[0] - 1.0).abs() < 1e-12);
        assert!((values[1] - 2.0).abs() < 1e-12);
        assert!((values[2] - 3.0).abs() < 1e-12);
    }

    #[test]
    fn the_local_mass_of_a_frame_member_adds_up_to_its_mass() {
        // The translational block sums to the whole mass: rᵀ M r = ρAL.
        let m = local_mass(10.0, 3.0, Kind::Frame);
        let mut axial = 0.0;
        let mut transverse = 0.0;
        for i in [0usize, 3] {
            for j in [0usize, 3] {
                axial += m[i][j];
            }
        }
        for i in [1usize, 4] {
            for j in [1usize, 4] {
                transverse += m[i][j];
            }
        }
        assert!((axial - 30.0).abs() < 1e-12);
        assert!((transverse - 30.0).abs() < 1e-12);
    }
}
