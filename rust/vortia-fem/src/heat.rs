// SPDX-License-Identifier: GPL-3.0-or-later
//! Heat conduction in a plate, by linear triangles.
//!
//! The model is a region of the plane with a thickness (the depth, 1 m for a plain 2D
//! problem), one material, an optional volumetric heat source and a condition on each named
//! boundary line: a fixed temperature, a heat flux, convection to an ambient temperature, or
//! nothing (insulated). The steady problem solves `−∇·(k∇T) = Q`; the transient one adds
//! `ρ c ∂T/∂t` and marches in time with the θ-method (backward Euler for θ = 1, Crank–Nicolson
//! for θ = ½).
//!
//! Temperatures are in degrees Celsius (or kelvin: only differences enter). Heat flows in watts
//! per metre of depth times the thickness.

use std::collections::HashMap;

use vortia_mesh::tri2d::{self, Extrusion, Options, Region};

use crate::sparse::{self, Csr, Triplets};
use crate::{Error, MAX_TRIANGLES};

/// What a boundary line does to the heat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Condition {
    /// No heat crosses it (the default).
    Insulated,
    /// The temperature is held at this value.
    Temperature(f64),
    /// A heat flux in W/m², positive into the body.
    Flux(f64),
    /// Convection: `h` in W/(m²·K) to an ambient temperature.
    Convection { h: f64, ambient: f64 },
}

/// A conductor: conductivity in W/(m·K), density in kg/m³ and specific heat in J/(kg·K).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub conductivity: f64,
    pub density: f64,
    pub specific_heat: f64,
}

impl Material {
    pub const COPPER: Material = Material {
        conductivity: 400.0,
        density: 8960.0,
        specific_heat: 385.0,
    };
    pub const ALUMINIUM: Material = Material {
        conductivity: 237.0,
        density: 2700.0,
        specific_heat: 897.0,
    };
    pub const STEEL: Material = Material {
        conductivity: 45.0,
        density: 7850.0,
        specific_heat: 470.0,
    };
    pub const CONCRETE: Material = Material {
        conductivity: 1.4,
        density: 2300.0,
        specific_heat: 880.0,
    };
    pub const GLASS: Material = Material {
        conductivity: 1.0,
        density: 2500.0,
        specific_heat: 840.0,
    };
    pub const WOOD: Material = Material {
        conductivity: 0.15,
        density: 600.0,
        specific_heat: 1700.0,
    };
}

/// A run in time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transient {
    /// The temperature everywhere at the start.
    pub initial: f64,
    /// How long to run, in seconds.
    pub duration: f64,
    /// The number of steps (at most [`Transient::MAX_STEPS`]).
    pub steps: usize,
    /// The time-marching weight: 1 is backward Euler, 0.5 Crank–Nicolson.
    pub theta: f64,
}

impl Transient {
    pub const MAX_STEPS: usize = 20_000;
    /// The most snapshots kept of a run.
    pub const MAX_FRAMES: usize = 80;
}

/// A heat-conduction problem.
#[derive(Clone, Debug, PartialEq)]
pub struct HeatModel {
    pub region: Region,
    /// The size of the triangles along the boundary, in metres.
    pub size: f64,
    /// The depth of the plate in metres.
    pub thickness: f64,
    pub material: Material,
    /// Heat generated per unit volume, in W/m³.
    pub source: f64,
    /// A condition per boundary-line name; a name not listed is insulated.
    pub conditions: Vec<(String, Condition)>,
    /// `None` for the steady state.
    pub transient: Option<Transient>,
}

/// The heat that crosses the boundary lines of one name, in watts (into the body positive).
#[derive(Clone, Debug, PartialEq)]
pub struct BoundaryHeat {
    pub name: String,
    pub heat: f64,
}

/// Where the heat goes, a check that the solution adds up.
#[derive(Clone, Debug, PartialEq)]
pub struct HeatBalance {
    /// Heat generated inside, in W.
    pub generated: f64,
    /// Per boundary line, the heat into the body in W.
    pub boundaries: Vec<BoundaryHeat>,
    /// `generated + Σ boundaries`, which is zero when the heat adds up (steady state).
    pub imbalance: f64,
}

/// The result: the mesh, the temperatures and the heat flux.
#[derive(Clone, Debug, PartialEq)]
pub struct HeatSolution {
    pub points: Vec<[f64; 2]>,
    pub triangles: Vec<[usize; 3]>,
    /// The temperature at each point (at the end of a transient run).
    pub temperature: Vec<f64>,
    /// The heat flux `−k∇T` in each triangle, in W/m².
    pub flux: Vec<[f64; 2]>,
    /// The conductivity the flux was taken with, in W/(m·K).
    pub conductivity: f64,
    pub min: f64,
    pub max: f64,
    /// The heat balance of the steady state; `None` for a transient run.
    pub balance: Option<HeatBalance>,
    /// Snapshots of a transient run: the time and the temperature at each point.
    pub frames: Vec<(f64, Vec<f64>)>,
    /// How many solver iterations the last solve took.
    pub iterations: usize,
}

impl HeatSolution {
    /// The heat flux `−k∇T` in each triangle for any nodal field of this mesh (a frame of a
    /// transient run, say), so the flux can be played in time along with the temperature.
    pub fn flux_of(&self, field: &[f64]) -> Vec<[f64; 2]> {
        flux_in(&self.points, &self.triangles, field, self.conductivity)
    }

    fn corner(&self, t: usize) -> Option<[[f64; 2]; 3]> {
        let tri = self.triangles.get(t)?;
        Some([
            self.points.get(*tri.first()?).copied()?,
            self.points.get(*tri.get(1)?).copied()?,
            self.points.get(*tri.get(2)?).copied()?,
        ])
    }

    /// The temperature at a point of the plate (linear inside each triangle), or `None` when
    /// the point is outside.
    pub fn temperature_at(&self, x: f64, y: f64) -> Option<f64> {
        self.temperature_in(&self.temperature, x, y)
    }

    /// Like [`HeatSolution::temperature_at`] for any nodal field (a frame, say).
    pub fn temperature_in(&self, field: &[f64], x: f64, y: f64) -> Option<f64> {
        for (t, tri) in self.triangles.iter().enumerate() {
            let [a, b, c] = self.corner(t)?;
            let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            if det == 0.0 {
                continue;
            }
            let l1 = ((x - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (y - a[1])) / det;
            let l2 = ((b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])) / det;
            let l0 = 1.0 - l1 - l2;
            let eps = -1e-9;
            if l0 >= eps && l1 >= eps && l2 >= eps {
                let v = |k: usize| field.get(*tri.get(k)?).copied();
                return Some(l0 * v(0)? + l1 * v(1)? + l2 * v(2)?);
            }
        }
        None
    }
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

fn finite(name: &str, v: f64) -> Result<(), Error> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(invalid(format!("{name} must be a finite number, got {v}")))
    }
}

fn positive(name: &str, v: f64) -> Result<(), Error> {
    if v.is_finite() && v > 0.0 {
        Ok(())
    } else {
        Err(invalid(format!(
            "{name} must be a positive number, got {v}"
        )))
    }
}

fn validate(model: &HeatModel) -> Result<(), Error> {
    positive("cell size", model.size)?;
    positive("thickness", model.thickness)?;
    positive("conductivity", model.material.conductivity)?;
    finite("heat source", model.source)?;
    for (_, c) in &model.conditions {
        match *c {
            Condition::Insulated => {}
            Condition::Temperature(t) => finite("boundary temperature", t)?,
            Condition::Flux(q) => finite("heat flux", q)?,
            Condition::Convection { h, ambient } => {
                positive("convection coefficient", h)?;
                finite("ambient temperature", ambient)?;
            }
        }
    }
    if let Some(t) = &model.transient {
        positive("density", model.material.density)?;
        positive("specific heat", model.material.specific_heat)?;
        positive("duration", t.duration)?;
        finite("initial temperature", t.initial)?;
        if t.steps == 0 || t.steps > Transient::MAX_STEPS {
            return Err(invalid(format!(
                "The number of steps is between 1 and {}, not {}",
                Transient::MAX_STEPS,
                t.steps
            )));
        }
        if !(t.theta.is_finite() && (0.5..=1.0).contains(&t.theta)) {
            return Err(invalid(format!(
                "The time weight is between 0.5 and 1, not {}",
                t.theta
            )));
        }
    }
    Ok(())
}

/// The gradient basis of a triangle: `(b, c, area)` with `N_i = (a_i + b_i x + c_i y)/(2A)`.
fn basis(p: [[f64; 2]; 3]) -> Option<([f64; 3], [f64; 3], f64)> {
    let [p0, p1, p2] = p;
    let b = [p1[1] - p2[1], p2[1] - p0[1], p0[1] - p1[1]];
    let c = [p2[0] - p1[0], p0[0] - p2[0], p1[0] - p0[0]];
    let area = 0.5 * (b[0] * c[1] - b[1] * c[0]);
    (area.is_finite() && area > 1e-300).then_some((b, c, area))
}

/// The heat flux `−k∇T` in each triangle for a nodal temperature field.
fn flux_in(points: &[[f64; 2]], triangles: &[[usize; 3]], field: &[f64], k: f64) -> Vec<[f64; 2]> {
    triangles
        .iter()
        .map(|tri| {
            let p = [0, 1, 2].map(|i| {
                tri.get(i)
                    .and_then(|&v| points.get(v))
                    .copied()
                    .unwrap_or([0.0, 0.0])
            });
            let Some((b, c, area)) = basis(p) else {
                return [0.0, 0.0];
            };
            let (mut gx, mut gy) = (0.0, 0.0);
            for i in 0..3 {
                let v = tri
                    .get(i)
                    .and_then(|&g| field.get(g))
                    .copied()
                    .unwrap_or(0.0);
                gx += b.get(i).copied().unwrap_or(0.0) * v / (2.0 * area);
                gy += c.get(i).copied().unwrap_or(0.0) * v / (2.0 * area);
            }
            [-k * gx, -k * gy]
        })
        .collect()
}

/// Solves the model.
pub fn solve_heat(model: &HeatModel) -> Result<HeatSolution, Error> {
    validate(model)?;
    let mesh = tri2d::triangulate(
        &model.region,
        &Options::new(model.size, Extrusion::Planar { thickness: 1.0 }),
    )?;
    if mesh.triangles.len() > MAX_TRIANGLES {
        return Err(invalid(format!(
            "The mesh would have {} triangles, more than the {MAX_TRIANGLES} allowed: make the size larger",
            mesh.triangles.len()
        )));
    }
    let known: HashMap<&str, usize> = mesh
        .patches
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    let mut by_patch: Vec<Condition> = vec![Condition::Insulated; mesh.patches.len()];
    for (name, condition) in &model.conditions {
        let Some(&i) = known.get(name.as_str()) else {
            return Err(invalid(format!(
                "There is no boundary line called '{name}'"
            )));
        };
        if let Some(slot) = by_patch.get_mut(i) {
            *slot = *condition;
        }
    }
    let n = mesh.points.len();
    let t = model.thickness;
    let k = model.material.conductivity;

    // Assemble: conduction K, convection into K, loads f, capacity M.
    let mut conduction = Triplets::new(n);
    let mut capacity = Triplets::new(n);
    let mut load = vec![0.0; n];
    let rho_c = model.material.density * model.material.specific_heat;
    let mut generated = 0.0;
    for tri in &mesh.triangles {
        let p = [0, 1, 2].map(|i| {
            tri.get(i)
                .and_then(|&v| mesh.points.get(v))
                .copied()
                .unwrap_or([0.0, 0.0])
        });
        let (b, c, area) = basis(p)
            .ok_or_else(|| Error::Mesh("The mesher made a triangle with no area".into()))?;
        for i in 0..3 {
            let (Some(&gi), Some(&bi), Some(&ci)) = (tri.get(i), b.get(i), c.get(i)) else {
                continue;
            };
            for j in 0..3 {
                let (Some(&gj), Some(&bj), Some(&cj)) = (tri.get(j), b.get(j), c.get(j)) else {
                    continue;
                };
                conduction.add(gi, gj, k * t * (bi * bj + ci * cj) / (4.0 * area));
                let m = if i == j { 2.0 } else { 1.0 };
                capacity.add(gi, gj, rho_c * t * area * m / 12.0);
            }
            if let Some(l) = load.get_mut(gi) {
                *l += model.source * t * area / 3.0;
            }
        }
        generated += model.source * t * area;
    }
    let mut fixed: Vec<Option<f64>> = vec![None; n];
    for &(a, b, patch) in &mesh.edges {
        let (Some(pa), Some(pb)) = (mesh.points.get(a), mesh.points.get(b)) else {
            continue;
        };
        let length = (pa[0] - pb[0]).hypot(pa[1] - pb[1]);
        match by_patch.get(patch).copied().unwrap_or(Condition::Insulated) {
            Condition::Insulated => {}
            Condition::Temperature(value) => {
                for v in [a, b] {
                    if let Some(slot) = fixed.get_mut(v) {
                        *slot = Some(value);
                    }
                }
            }
            Condition::Flux(q) => {
                for v in [a, b] {
                    if let Some(l) = load.get_mut(v) {
                        *l += q * t * length / 2.0;
                    }
                }
            }
            Condition::Convection { h, ambient } => {
                for (i, j, m) in [(a, a, 2.0), (a, b, 1.0), (b, a, 1.0), (b, b, 2.0)] {
                    conduction.add(i, j, h * t * length * m / 6.0);
                }
                for v in [a, b] {
                    if let Some(l) = load.get_mut(v) {
                        *l += h * ambient * t * length / 2.0;
                    }
                }
            }
        }
    }
    let conduction = conduction.to_csr();
    let capacity = capacity.to_csr();
    let tolerance = 1e-11;
    let max_iterations = (50 * n).clamp(2_000, 200_000);

    let mut frames: Vec<(f64, Vec<f64>)> = Vec::new();
    let mut iterations;
    let temperature: Vec<f64>;
    let mut balance = None;
    match model.transient {
        None => {
            if fixed.iter().all(Option::is_none)
                && !by_patch
                    .iter()
                    .any(|c| matches!(c, Condition::Convection { .. }))
            {
                return Err(invalid(
                    "Nothing holds the temperature: give a boundary line a temperature or convection",
                ));
            }
            let (x, it) = constrained(&conduction, &load, &fixed, None, tolerance, max_iterations)?;
            iterations = it;
            balance = Some(steady_balance(
                &mesh,
                &by_patch,
                &conduction,
                &load,
                &x,
                &fixed,
                generated,
                t,
            ));
            temperature = x;
        }
        Some(run) => {
            let dt = run.duration / run.steps as f64;
            let theta = run.theta;
            let lhs = capacity.combine(1.0 / dt, &conduction, theta);
            let stored = capacity.combine(1.0 / dt, &conduction, -(1.0 - theta));
            let mut x: Vec<f64> = (0..n)
                .map(|i| fixed.get(i).copied().flatten().unwrap_or(run.initial))
                .collect();
            iterations = 0;
            let every = (run.steps / Transient::MAX_FRAMES).max(1);
            frames.push((0.0, x.clone()));
            for step in 1..=run.steps {
                let mut rhs = stored.mul(&x);
                for (r, l) in rhs.iter_mut().zip(&load) {
                    *r += l;
                }
                let (next, it) =
                    constrained(&lhs, &rhs, &fixed, Some(&x), tolerance, max_iterations)?;
                iterations = it;
                x = next;
                if step % every == 0 || step == run.steps {
                    frames.push((dt * step as f64, x.clone()));
                }
            }
            temperature = x;
        }
    }
    let flux = flux_in(&mesh.points, &mesh.triangles, &temperature, k);
    let (min, max) = temperature
        .iter()
        .fold((f64::MAX, f64::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    Ok(HeatSolution {
        points: mesh.points,
        triangles: mesh.triangles,
        temperature,
        flux,
        conductivity: k,
        min,
        max,
        balance,
        frames,
        iterations,
    })
}

/// Solves `A x = b` with some unknowns fixed.
fn constrained(
    a: &Csr,
    b: &[f64],
    fixed: &[Option<f64>],
    start: Option<&[f64]>,
    tolerance: f64,
    max_iterations: usize,
) -> Result<(Vec<f64>, usize), Error> {
    let (reduced, rhs, free) = a.reduce(b, fixed);
    let guess: Option<Vec<f64>> = start.map(|s| {
        free.iter()
            .map(|&i| s.get(i).copied().unwrap_or(0.0))
            .collect()
    });
    let (solution, convergence) =
        sparse::solve(&reduced, &rhs, guess.as_deref(), tolerance, max_iterations)?;
    let mut x: Vec<f64> = fixed.iter().map(|f| f.unwrap_or(0.0)).collect();
    for (&i, v) in free.iter().zip(solution) {
        if let Some(slot) = x.get_mut(i) {
            *slot = v;
        }
    }
    Ok((x, convergence.iterations))
}

/// The heat that crosses each boundary line, from the solution, and the total.
#[allow(clippy::too_many_arguments)]
fn steady_balance(
    mesh: &tri2d::Triangulation,
    by_patch: &[Condition],
    k_matrix: &Csr,
    load: &[f64],
    x: &[f64],
    fixed: &[Option<f64>],
    generated: f64,
    thickness: f64,
) -> HeatBalance {
    let mut per_patch = vec![0.0; mesh.patches.len()];
    // Fixed temperatures: the heat a constraint supplies to the body at a fixed point is the
    // residual `K x − f`; attribute it to the line the point lies on (a point shared by two
    // fixed lines goes to the first).
    let residual: Vec<f64> = k_matrix
        .mul(x)
        .iter()
        .zip(load)
        .map(|(kx, f)| kx - f)
        .collect();
    let mut owner: Vec<Option<usize>> = vec![None; mesh.points.len()];
    for &(a, b, patch) in &mesh.edges {
        if matches!(by_patch.get(patch), Some(Condition::Temperature(_))) {
            for v in [a, b] {
                if let Some(o) = owner.get_mut(v) {
                    o.get_or_insert(patch);
                }
            }
        }
    }
    for (v, o) in owner.iter().enumerate() {
        if let (Some(p), Some(Some(_))) = (o, fixed.get(v))
            && let Some(slot) = per_patch.get_mut(*p)
        {
            *slot += residual.get(v).copied().unwrap_or(0.0);
        }
    }
    for &(a, b, patch) in &mesh.edges {
        let (Some(pa), Some(pb)) = (mesh.points.get(a), mesh.points.get(b)) else {
            continue;
        };
        let length = (pa[0] - pb[0]).hypot(pa[1] - pb[1]);
        let (ta, tb) = (
            x.get(a).copied().unwrap_or(0.0),
            x.get(b).copied().unwrap_or(0.0),
        );
        let heat = match by_patch.get(patch).copied().unwrap_or(Condition::Insulated) {
            Condition::Flux(q) => q * thickness * length,
            Condition::Convection { h, ambient } => {
                -h * thickness * length * ((ta + tb) / 2.0 - ambient)
            }
            _ => 0.0,
        };
        if let Some(slot) = per_patch.get_mut(patch) {
            *slot += heat;
        }
    }
    let boundaries: Vec<BoundaryHeat> = mesh
        .patches
        .iter()
        .zip(&per_patch)
        .map(|(name, &heat)| BoundaryHeat {
            name: name.clone(),
            heat,
        })
        .collect();
    let imbalance = generated + per_patch.iter().sum::<f64>();
    HeatBalance {
        generated,
        boundaries,
        imbalance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes;

    fn plate(w: f64, h: f64) -> Region {
        Region {
            loops: vec![shapes::rectangle(
                0.0,
                0.0,
                w,
                h,
                ["bottom", "right", "top", "left"],
            )],
        }
    }

    fn model(region: Region, size: f64, conditions: Vec<(&str, Condition)>) -> HeatModel {
        HeatModel {
            region,
            size,
            thickness: 1.0,
            material: Material {
                conductivity: 2.0,
                density: 1000.0,
                specific_heat: 500.0,
            },
            source: 0.0,
            conditions: conditions
                .into_iter()
                .map(|(n, c)| (n.to_owned(), c))
                .collect(),
            transient: None,
        }
    }

    fn heat_of(s: &HeatSolution, name: &str) -> f64 {
        s.balance
            .as_ref()
            .and_then(|b| b.boundaries.iter().find(|x| x.name == name))
            .map_or(f64::NAN, |b| b.heat)
    }

    #[test]
    fn a_slab_between_two_temperatures_is_linear_and_the_heat_flux_is_k_dt_over_l() {
        let m = model(
            plate(1.0, 0.2),
            0.05,
            vec![
                ("left", Condition::Temperature(100.0)),
                ("right", Condition::Temperature(20.0)),
            ],
        );
        let s = solve_heat(&m).expect("solves");
        for (p, t) in s.points.iter().zip(&s.temperature) {
            let exact = 100.0 - 80.0 * p[0];
            assert!((t - exact).abs() < 1e-7, "{p:?} {t} {exact}");
        }
        // Flux = k ΔT / L = 2·80/1 = 160 W/m² along x; a depth of 1 m and a height of 0.2 m.
        assert!(
            s.flux
                .iter()
                .all(|q| (q[0] - 160.0).abs() < 1e-6 && q[1].abs() < 1e-6)
        );
        assert!((heat_of(&s, "left") - 160.0 * 0.2).abs() < 1e-6);
        assert!((heat_of(&s, "right") + 160.0 * 0.2).abs() < 1e-6);
        let b = s.balance.expect("a balance");
        assert!(b.imbalance.abs() < 1e-6, "{}", b.imbalance);
    }

    #[test]
    fn the_flux_of_any_field_is_minus_k_grad_t_and_follows_the_field() {
        let m = model(
            plate(1.0, 0.2),
            0.05,
            vec![
                ("left", Condition::Temperature(100.0)),
                ("right", Condition::Temperature(20.0)),
            ],
        );
        let s = solve_heat(&m).expect("solves");
        assert_eq!(s.conductivity, 2.0);
        // The solved field gives back the stored flux.
        for (a, b) in s.flux_of(&s.temperature).iter().zip(&s.flux) {
            assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
        }
        // T = 50 − 10 x has the gradient (−10, 0), so q = (20, 0); the flux is linear in T.
        let field: Vec<f64> = s.points.iter().map(|p| 50.0 - 10.0 * p[0]).collect();
        assert!(
            s.flux_of(&field)
                .iter()
                .all(|q| (q[0] - 20.0).abs() < 1e-9 && q[1].abs() < 1e-9)
        );
        // A field too short for the mesh never panics.
        assert_eq!(s.flux_of(&[]).len(), s.triangles.len());
    }

    #[test]
    fn a_slab_with_a_heat_source_has_the_parabola_qx_l_minus_x_over_2k() {
        let mut m = model(
            plate(1.0, 0.1),
            0.025,
            vec![
                ("left", Condition::Temperature(0.0)),
                ("right", Condition::Temperature(0.0)),
            ],
        );
        m.source = 800.0;
        let s = solve_heat(&m).expect("solves");
        // T(x) = Q x (L − x) / (2 k): 800·0.25/4 = 50 at the middle. Linear triangles are
        // exact at the nodes of a 1D parabola on a uniform mesh, to well within a percent.
        let mid = s.temperature_at(0.5, 0.05).expect("inside");
        assert!((mid - 50.0).abs() < 0.5, "{mid}");
        let b = s.balance.as_ref().expect("a balance");
        assert!((b.generated - 800.0 * 0.1).abs() < 1e-9);
        assert!(b.imbalance.abs() < 1e-6);
        // Half the heat leaves through each end.
        assert!((heat_of(&s, "left") + 40.0).abs() < 1.0);
    }

    #[test]
    fn convection_at_one_end_gives_the_series_resistance() {
        // T = 100 at the left, convection h = 10 to 20 °C at the right, k = 2, L = 1:
        // q = ΔT / (L/k + 1/h) = 80 / (0.5 + 0.1) = 133.33 W/m².
        let m = model(
            plate(1.0, 0.2),
            0.05,
            vec![
                ("left", Condition::Temperature(100.0)),
                (
                    "right",
                    Condition::Convection {
                        h: 10.0,
                        ambient: 20.0,
                    },
                ),
            ],
        );
        let s = solve_heat(&m).expect("solves");
        let q = 80.0 / 0.6;
        assert!(
            (heat_of(&s, "left") - q * 0.2).abs() < 1e-6,
            "{}",
            heat_of(&s, "left")
        );
        assert!((heat_of(&s, "right") + q * 0.2).abs() < 1e-6);
        // The surface temperature at the right end: 20 + q/h.
        let surface = s.temperature_at(1.0, 0.1).expect("on the face");
        assert!((surface - (20.0 + q / 10.0)).abs() < 1e-6, "{surface}");
    }

    #[test]
    fn a_hollow_cylinder_follows_the_logarithmic_profile() {
        // Radii 0.1 and 0.2, 200 °C inside and 40 °C outside.
        let region = Region {
            loops: vec![
                shapes::circle(0.0, 0.0, 0.2, "outer", 160, false),
                shapes::circle(0.0, 0.0, 0.1, "inner", 80, true),
            ],
        };
        let m = model(
            region,
            0.01,
            vec![
                ("inner", Condition::Temperature(200.0)),
                ("outer", Condition::Temperature(40.0)),
            ],
        );
        let s = solve_heat(&m).expect("solves");
        let r = 0.15;
        let exact = 200.0 - 160.0 * (r / 0.1_f64).ln() / (0.2_f64 / 0.1).ln();
        let t = s.temperature_at(r, 0.0).expect("inside");
        assert!((t - exact).abs() < 1.0, "{t} vs {exact}");
        // Heat per metre: 2πk ΔT / ln(ro/ri) (the polygon is a little smaller than the circle).
        let q = 2.0 * std::f64::consts::PI * 2.0 * 160.0 / 2.0_f64.ln();
        let got = heat_of(&s, "inner");
        assert!((got / q - 1.0).abs() < 0.03, "{got} vs {q}");
        assert!(s.balance.expect("balance").imbalance.abs() < 1e-5);
    }

    #[test]
    fn a_small_body_cools_as_the_lumped_exponential() {
        // High conductivity, so the body stays at one temperature: T − T∞ decays with
        // τ = ρ c V / (h A) = ρ c w h_y / (h (2 w + 2 h_y)) with convection on all four sides.
        let mut m = model(
            plate(0.1, 0.1),
            0.02,
            vec![
                (
                    "bottom",
                    Condition::Convection {
                        h: 50.0,
                        ambient: 20.0,
                    },
                ),
                (
                    "right",
                    Condition::Convection {
                        h: 50.0,
                        ambient: 20.0,
                    },
                ),
                (
                    "top",
                    Condition::Convection {
                        h: 50.0,
                        ambient: 20.0,
                    },
                ),
                (
                    "left",
                    Condition::Convection {
                        h: 50.0,
                        ambient: 20.0,
                    },
                ),
            ],
        );
        m.material = Material {
            conductivity: 4000.0,
            density: 1000.0,
            specific_heat: 500.0,
        };
        let tau = 1000.0 * 500.0 * 0.1 * 0.1 / (50.0 * 0.4);
        m.transient = Some(Transient {
            initial: 120.0,
            duration: tau,
            steps: 400,
            theta: 0.5,
        });
        let s = solve_heat(&m).expect("solves");
        let exact = 20.0 + 100.0 * (-1.0_f64).exp();
        let mean = s.temperature.iter().sum::<f64>() / s.temperature.len() as f64;
        assert!((mean - exact).abs() < 0.3, "{mean} vs {exact}");
        assert!(s.frames.len() > 10);
        assert!(s.frames.first().is_some_and(|(t, _)| *t == 0.0));
    }

    #[test]
    fn a_semi_infinite_wall_heats_as_the_error_function() {
        // A long bar at 0 °C suddenly held at 100 °C at one end: T = 100·erfc(x / 2√(α t)).
        // α = k/(ρ c) = 2/(1000·500) = 4e-6; at t = 3600 s, √(α t) = 0.12 m, so a 2 m bar is
        // semi-infinite for it.
        let mut m = model(
            plate(2.0, 0.05),
            0.025,
            vec![("left", Condition::Temperature(100.0))],
        );
        m.transient = Some(Transient {
            initial: 0.0,
            duration: 3600.0,
            steps: 180,
            theta: 0.5,
        });
        let s = solve_heat(&m).expect("solves");
        let x = 0.2;
        let exact = 100.0 * erfc(x / (2.0 * (4e-6_f64 * 3600.0).sqrt()));
        let t = s.temperature_at(x, 0.025).expect("inside");
        assert!((t - exact).abs() < 1.5, "{t} vs {exact}");
    }

    /// The complementary error function, Abramowitz & Stegun 7.1.26 (error below 1.5e-7).
    fn erfc(x: f64) -> f64 {
        let t = 1.0 / (1.0 + 0.3275911 * x);
        let poly = t
            * (0.254829592
                + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
        poly * (-x * x).exp()
    }

    #[test]
    fn a_body_nothing_holds_and_bad_numbers_are_refused() {
        let m = model(plate(1.0, 1.0), 0.2, vec![]);
        assert!(matches!(solve_heat(&m), Err(Error::Invalid(_))));
        let mut m = model(
            plate(1.0, 1.0),
            0.2,
            vec![("left", Condition::Temperature(1.0))],
        );
        m.material.conductivity = -1.0;
        assert!(matches!(solve_heat(&m), Err(Error::Invalid(_))));
        let m = model(
            plate(1.0, 1.0),
            0.2,
            vec![("nowhere", Condition::Temperature(1.0))],
        );
        assert!(matches!(solve_heat(&m), Err(Error::Invalid(_))));
        let mut m = model(
            plate(1.0, 1.0),
            0.2,
            vec![("left", Condition::Temperature(f64::NAN))],
        );
        m.size = 0.2;
        assert!(matches!(solve_heat(&m), Err(Error::Invalid(_))));
        let mut m = model(
            plate(1.0, 1.0),
            0.2,
            vec![("left", Condition::Temperature(1.0))],
        );
        m.transient = Some(Transient {
            initial: 0.0,
            duration: 1.0,
            steps: 0,
            theta: 1.0,
        });
        assert!(matches!(solve_heat(&m), Err(Error::Invalid(_))));
    }
}
