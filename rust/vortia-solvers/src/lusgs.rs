// SPDX-License-Identifier: MIT OR Apache-2.0
//! The implicit step of `vortiaCentralFoam`: one lower-upper symmetric Gauss-Seidel sweep
//! (Yoon and Jameson, AIAA Journal 26(9), 1988; matrix-free as in Sharov and Nakahashi, AIAA
//! paper 97-2102, 1997) over the residual of mass, momentum and energy, convection and viscosity
//! together.
//!
//! The steady state is the explicit scheme's: the sweep only changes how far a step moves each
//! cell, by solving `(V/Δt + ½ Σ λ) ΔW = −V ∇·F − ½ Σ (ΔF_j·S − λ ΔW_j)` approximately, with
//! `λ = ω (|u·S| + c |S|)` on each face. It lets the local time step be many times the explicit
//! limit.

use vortia_core::Vec3;
use vortia_fv::FvGeometry;
use vortia_mesh::{PatchKind, PolyMesh};

/// The factor on the faces' wave speed: above 1 for the diagonal to dominate.
const OMEGA: f64 = 1.05;

/// The largest part of its density or of its internal energy a cell may gain or lose in one
/// step: a larger change is scaled down in that cell. The steady state does not depend on it.
const LARGEST_CHANGE: f64 = 0.2;

/// Mass, momentum and total energy of a cell, or their change.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Conserved {
    pub(crate) rho: f64,
    pub(crate) rho_u: Vec3,
    pub(crate) rho_e: f64,
}

impl Conserved {
    fn plus(self, other: Self, scale: f64) -> Self {
        Self {
            rho: self.rho + other.rho * scale,
            rho_u: self.rho_u + other.rho_u * scale,
            rho_e: self.rho_e + other.rho_e * scale,
        }
    }
}

/// One face between two cells, seen from one of them.
#[derive(Debug, Clone, Copy)]
struct Link {
    face: usize,
    other: usize,
    /// 1 when the face's area vector points out of this cell, −1 otherwise.
    sign: f64,
}

/// The faces of each cell that lead to another cell.
#[derive(Debug, Clone)]
pub(crate) struct Sweep {
    offsets: Vec<usize>,
    links: Vec<Link>,
}

impl Sweep {
    pub(crate) fn new(mesh: &PolyMesh) -> Self {
        let cells = mesh.n_cells();
        let mut count = vec![0usize; cells + 1];
        let pairs = || mesh.owner().iter().zip(mesh.neighbour()).enumerate();
        for (_, (&o, &n)) in pairs() {
            for cell in [o, n] {
                if let Some(c) = count.get_mut(cell + 1) {
                    *c += 1;
                }
            }
        }
        let mut offsets = count;
        let mut total = 0usize;
        for o in &mut offsets {
            total += *o;
            *o = total;
        }
        let mut next = offsets.clone();
        let mut links = vec![
            Link {
                face: 0,
                other: 0,
                sign: 0.0
            };
            total
        ];
        for (face, (&o, &n)) in pairs() {
            for (cell, other, sign) in [(o, n, 1.0), (n, o, -1.0)] {
                let Some(slot) = next.get_mut(cell) else {
                    continue;
                };
                if let Some(link) = links.get_mut(*slot) {
                    *link = Link { face, other, sign };
                }
                *slot += 1;
            }
        }
        Self { offsets, links }
    }

    fn of(&self, cell: usize) -> &[Link] {
        match (self.offsets.get(cell), self.offsets.get(cell + 1)) {
            (Some(&a), Some(&b)) => self.links.get(a..b).unwrap_or_default(),
            _ => &[],
        }
    }
}

/// The state the sweep linearises about.
pub(crate) struct Flow<'a> {
    pub(crate) rho: &'a [f64],
    pub(crate) rho_u: &'a [Vec3],
    pub(crate) rho_e: &'a [f64],
    pub(crate) p: &'a [f64],
    /// The speed of sound of each cell.
    pub(crate) c: &'a [f64],
}

/// What friction and heat conduction add to the sweep: the conductance of each face between two
/// cells (diffusivity × area / distance) and, on each cell, that of its walls.
pub(crate) struct Diffusion {
    /// For the velocity.
    pub(crate) momentum: Vec<f64>,
    /// For the internal energy.
    pub(crate) heat: Vec<f64>,
    pub(crate) wall: Vec<f64>,
}

/// The change of the velocity and of the internal energy per unit mass that a change `d` of
/// the state `w` makes, to first order.
fn primitive(w: Conserved, d: Conserved) -> (Vec3, f64) {
    let u = w.rho_u / w.rho;
    let du = (d.rho_u - u * d.rho) / w.rho;
    let de = (d.rho_e - w.rho_e / w.rho * d.rho) / w.rho - u.dot(du);
    (du, de)
}

/// The flux of an ideal gas through the area vector `s`: the pressure is `(γ − 1)` times the
/// internal energy, with the cell's own `γ − 1`.
fn flux(w: Conserved, gamma_1: f64, s: Vec3) -> Option<Conserved> {
    if !(w.rho > 0.0 && w.rho.is_finite()) {
        return None;
    }
    let u = w.rho_u / w.rho;
    let p = gamma_1 * (w.rho_e - 0.5 * w.rho_u.dot(u));
    let un = u.dot(s);
    Some(Conserved {
        rho: w.rho * un,
        rho_u: w.rho_u * un + s * p,
        rho_e: (w.rho_e + p) * un,
    })
}

/// The change of each cell over its step `1 / r_delta_t` from the divergence `div` of the
/// explicit fluxes (per unit volume), after one forward and one backward sweep.
pub(crate) fn sweep(
    mesh: &PolyMesh,
    fv: &FvGeometry,
    links: &Sweep,
    flow: &Flow<'_>,
    r_delta_t: &[f64],
    div: &[Conserved],
    diffusion: Option<&Diffusion>,
    times: usize,
) -> Vec<Conserved> {
    let cells = mesh.n_cells();
    let volumes = fv.volumes();
    let state = |c: usize| Conserved {
        rho: flow.rho.get(c).copied().unwrap_or(0.0),
        rho_u: flow.rho_u.get(c).copied().unwrap_or_default(),
        rho_e: flow.rho_e.get(c).copied().unwrap_or(0.0),
    };
    let sound = |c: usize| flow.c.get(c).copied().unwrap_or(0.0);
    // `γ − 1` of each cell from its own pressure and internal energy.
    let gamma_1: Vec<f64> = (0..cells)
        .map(|c| {
            let w = state(c);
            let internal = w.rho_e - 0.5 * w.rho_u.dot(w.rho_u) / w.rho;
            let g = flow.p.get(c).copied().unwrap_or(0.0) / internal;
            if g.is_finite() && g > 0.0 { g } else { 0.4 }
        })
        .collect();
    let speed = |c: usize, s: Vec3, mag: f64| {
        let w = state(c);
        (w.rho_u.dot(s) / w.rho).abs() + sound(c) * mag
    };
    // The wave speed of each face between two cells, and half their sum on each cell with
    // the cell's own on its walls and the whole of it on its open faces. A wedge's or an
    // empty patch's faces carry no wave.
    let n_internal = mesh.n_internal_faces();
    let lambda: Vec<f64> = (0..n_internal)
        .map(|f| {
            let s = fv.geo.face_areas.get(f).copied().unwrap_or_default();
            let mag = fv.mag_sf.get(f).copied().unwrap_or(0.0);
            let (o, n) = (
                mesh.owner().get(f).copied().unwrap_or(0),
                mesh.neighbour().get(f).copied().unwrap_or(0),
            );
            let l = OMEGA * speed(o, s, mag).max(speed(n, s, mag));
            if l.is_finite() { l } else { 0.0 }
        })
        .collect();
    let mut diagonal: Vec<f64> = volumes.iter().zip(r_delta_t).map(|(v, r)| v * r).collect();
    for (f, (&o, &n)) in mesh.owner().iter().zip(mesh.neighbour()).enumerate() {
        let half = 0.5 * lambda.get(f).copied().unwrap_or(0.0);
        for cell in [o, n] {
            if let Some(d) = diagonal.get_mut(cell) {
                *d += half;
            }
        }
    }
    for patch in mesh.patches() {
        if matches!(patch.kind, PatchKind::Wedge | PatchKind::Empty) {
            continue;
        }
        for f in patch.faces() {
            let Some(&o) = mesh.owner().get(f) else {
                continue;
            };
            let s = fv.geo.face_areas.get(f).copied().unwrap_or_default();
            let mag = fv.mag_sf.get(f).copied().unwrap_or(0.0);
            let l = OMEGA * speed(o, s, mag);
            if let Some(d) = diagonal.get_mut(o).filter(|_| l.is_finite()) {
                // An open face answers with the whole wave: its condition moves the speed with
                // the cell's pressure. Half of it, as between two cells, let the cells at a
                // far field swing for ever.
                *d += if patch.kind == PatchKind::Wall {
                    0.5 * l
                } else {
                    l
                };
            }
        }
    }
    // What the neighbours' changes send through the faces of `cell`: those before it on the
    // way forward, those after it on the way back.
    let from_neighbours = |cell: usize, delta: &[Conserved], forward: bool| {
        let mut sum = Conserved::default();
        for link in links.of(cell) {
            if (link.other < cell) != forward || link.other == cell {
                continue;
            }
            let Some(&d) = delta.get(link.other) else {
                continue;
            };
            let s = fv
                .geo
                .face_areas
                .get(link.face)
                .copied()
                .unwrap_or_default()
                * link.sign;
            let l = lambda.get(link.face).copied().unwrap_or(0.0);
            let w = state(link.other);
            let g = gamma_1.get(link.other).copied().unwrap_or(0.4);
            sum = sum.plus(d, -0.5 * l);
            if let (Some(before), Some(after)) = (flux(w, g, s), flux(w.plus(d, 1.0), g, s)) {
                sum = sum.plus(after, 0.5).plus(before, -0.5);
            }
            if let Some(v) = diffusion {
                let of = |k: &[f64]| k.get(link.face).copied().unwrap_or(0.0);
                let (k, h) = (of(&v.momentum), of(&v.heat));
                let (du, de) = primitive(w, d);
                sum.rho_u = sum.rho_u - du * k;
                sum.rho_e -= h * de + k * (w.rho_u / w.rho).dot(du);
            }
        }
        sum
    };
    // The conductances of each cell's faces together.
    let own: Vec<(f64, f64)> = (0..cells)
        .map(|cell| {
            diffusion.map_or((0.0, 0.0), |v| {
                let sum = |k: &[f64]| -> f64 {
                    links.of(cell).iter().filter_map(|l| k.get(l.face)).sum()
                };
                let wall = v.wall.get(cell).copied().unwrap_or(0.0);
                (sum(&v.momentum) + wall, sum(&v.heat))
            })
        })
        .collect();
    let mut delta = vec![Conserved::default(); cells];
    for round in 0..times.max(1) {
        for step in 0..2 * cells {
            // Forward through the cells, then back.
            let forward = step < cells;
            let cell = if forward { step } else { 2 * cells - 1 - step };
            let (Some(&v), Some(&d), Some(&r)) =
                (volumes.get(cell), diagonal.get(cell), div.get(cell))
            else {
                continue;
            };
            if d <= 0.0 {
                continue;
            }
            let mut rhs = Conserved::default()
                .plus(r, -v)
                .plus(from_neighbours(cell, &delta, true), -1.0);
            // The first way forward has nothing to hear from the cells after this one.
            if round > 0 || !forward {
                rhs = rhs.plus(from_neighbours(cell, &delta, false), -1.0);
            }
            if let Some(x) = delta.get_mut(cell) {
                let (k, h) = own.get(cell).copied().unwrap_or((0.0, 0.0));
                let w = state(cell);
                let u = w.rho_u / w.rho;
                x.rho = rhs.rho / d;
                x.rho_u = (rhs.rho_u + u * (k * x.rho / w.rho)) / (d + k / w.rho);
                let work = u.dot(x.rho_u - u * x.rho) / w.rho;
                x.rho_e = (rhs.rho_e + h * (w.rho_e / w.rho * x.rho / w.rho + work) - k * work)
                    / (d + h / w.rho);
            }
        }
    }
    for (cell, d) in delta.iter_mut().enumerate() {
        *d = Conserved::default().plus(*d, bounded(state(cell), *d));
    }
    delta
}

/// The factor, at most 1, that keeps the change `d` of the state `w` within
/// [`LARGEST_CHANGE`] of its density and of its internal energy.
fn bounded(w: Conserved, d: Conserved) -> f64 {
    let internal = |w: Conserved| w.rho_e - 0.5 * w.rho_u.dot(w.rho_u) / w.rho;
    let before = internal(w);
    if !(w.rho > 0.0 && before > 0.0) {
        return 1.0;
    }
    let mut factor = 1.0_f64;
    for _ in 0..40 {
        let after = w.plus(d, factor);
        let within = (after.rho - w.rho).abs() <= LARGEST_CHANGE * w.rho
            && (internal(after) - before).abs() <= LARGEST_CHANGE * before;
        if within {
            return factor;
        }
        factor *= 0.5;
    }
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of `n` unit cubes along x.
    fn row(n: usize) -> (PolyMesh, FvGeometry) {
        let bounds = vortia_core::Aabb {
            min: Vec3::default(),
            max: Vec3::new(n as f64, 1.0, 1.0),
        };
        let mesh = vortia_mesh::blocks::structured_box(bounds, [n, 1, 1]).unwrap();
        let fv = FvGeometry::new(&mesh);
        (mesh, fv)
    }

    /// Density, momentum, energy, pressure and speed of sound of `n` equal cells.
    type Cells = (Vec<f64>, Vec<Vec3>, Vec<f64>, Vec<f64>, Vec<f64>);

    fn uniform(n: usize, u: f64) -> Cells {
        let (rho, p, gamma) = (1.2, 1.0e5, 1.4);
        let e = p / (gamma - 1.0) + 0.5 * rho * u * u;
        (
            vec![rho; n],
            vec![Vec3::new(rho * u, 0.0, 0.0); n],
            vec![e; n],
            vec![p; n],
            vec![(gamma * p / rho).sqrt(); n],
        )
    }

    /// No residual, no change; and with a time step far below the explicit limit the sweep
    /// is the explicit step.
    #[test]
    fn a_short_step_is_the_explicit_step_and_no_residual_is_no_change() {
        let n = 8;
        let (mesh, fv) = row(n);
        let links = Sweep::new(&mesh);
        let (rho, rho_u, rho_e, p, c) = uniform(n, 50.0);
        let flow = Flow {
            rho: &rho,
            rho_u: &rho_u,
            rho_e: &rho_e,
            p: &p,
            c: &c,
        };
        let r_delta_t = vec![1.0e9; n];
        let still = sweep(
            &mesh,
            &fv,
            &links,
            &flow,
            &r_delta_t,
            &vec![Conserved::default(); n],
            None,
            1,
        );
        assert!(still.iter().all(|d| *d == Conserved::default()));
        let mut div = vec![Conserved::default(); n];
        div[3] = Conserved {
            rho: 2.0,
            rho_u: Vec3::new(-30.0, 0.0, 0.0),
            rho_e: 4.0e5,
        };
        let out = sweep(&mesh, &fv, &links, &flow, &r_delta_t, &div, None, 1);
        let explicit = Conserved::default().plus(div[3], -1.0e-9);
        assert!((out[3].rho - explicit.rho).abs() < 1e-5 * explicit.rho.abs());
        assert!((out[3].rho_u.x - explicit.rho_u.x).abs() < 1e-5 * explicit.rho_u.x.abs());
        assert!((out[3].rho_e - explicit.rho_e).abs() < 1e-5 * explicit.rho_e.abs());
        assert!(out[0].rho.abs() < 1e-5 * explicit.rho.abs());
    }

    /// With a step a thousand times the explicit limit, a residual in one cell moves that
    /// cell by a bounded amount (the faces' wave speeds are in the diagonal) and reaches the
    /// cells on both sides, which the explicit step would not.
    #[test]
    fn a_long_step_is_bounded_and_spreads_to_both_sides() {
        let n = 9;
        let (mesh, fv) = row(n);
        let links = Sweep::new(&mesh);
        let (rho, rho_u, rho_e, p, c) = uniform(n, 50.0);
        let flow = Flow {
            rho: &rho,
            rho_u: &rho_u,
            rho_e: &rho_e,
            p: &p,
            c: &c,
        };
        // The explicit limit is about 1 m / 390 m/s.
        let r_delta_t = vec![390.0 / 1000.0; n];
        let mut div = vec![Conserved::default(); n];
        div[4].rho = 1.0;
        let out = sweep(&mesh, &fv, &links, &flow, &r_delta_t, &div, None, 1);
        let explicit = -1.0 / r_delta_t[4];
        assert!(
            out[4].rho < 0.0 && out[4].rho > 1.0e-2 * explicit,
            "{}",
            out[4].rho
        );
        assert!(out[3].rho != 0.0 && out[5].rho != 0.0);
        assert!(out.iter().all(|d| d.rho.is_finite() && d.rho_e.is_finite()));
    }

    /// A change that would more than halve the density or the internal energy is scaled
    /// down to a fifth of them; a small one is left alone.
    #[test]
    fn a_change_is_kept_within_a_fifth_of_the_density_and_the_internal_energy() {
        let w = Conserved {
            rho: 1.0,
            rho_u: Vec3::new(100.0, 0.0, 0.0),
            rho_e: 2.5e5 + 5.0e3,
        };
        let small = Conserved {
            rho: 0.01,
            rho_u: Vec3::default(),
            rho_e: 1.0e3,
        };
        assert_eq!(bounded(w, small), 1.0);
        let dense = Conserved { rho: -0.9, ..small };
        let f = bounded(w, dense);
        assert!(f < 1.0 && 0.9 * f <= 0.2 && 0.9 * f > 0.05, "{f}");
        let cold = Conserved {
            rho_e: -2.0e5,
            ..Conserved::default()
        };
        let f = bounded(w, cold);
        assert!(f < 1.0 && 2.0e5 * f <= 0.2 * 2.5e5, "{f}");
        // Momentum alone can take the internal energy away.
        let fast = Conserved {
            rho_u: Vec3::new(900.0, 0.0, 0.0),
            ..Conserved::default()
        };
        assert!(bounded(w, fast) < 1.0);
    }

    /// Every cell's links are its faces to other cells, each seen from both sides.
    #[test]
    fn the_links_are_the_faces_between_cells_from_both_sides() {
        let (mesh, _) = row(4);
        let links = Sweep::new(&mesh);
        assert_eq!(links.of(0).len(), 1);
        assert_eq!(links.of(1).len(), 2);
        assert_eq!(links.of(3).len(), 1);
        assert!(links.of(9).is_empty());
        let total: f64 = (0..4).flat_map(|c| links.of(c)).map(|l| l.sign).sum();
        assert_eq!(total, 0.0);
    }
}
