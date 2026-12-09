//! The engine's central-upwind solver against the exact solution of the Sod shock tube.
//!
//! `rho_central.rs` compares the engine with OpenFOAM on the same files. This file compares it with
//! the exact solution of the Riemann problem (Toro, *Riemann Solvers and Numerical Methods for
//! Fluid Dynamics*, ch. 4), which needs no other program. The tolerances were fixed before the
//! first run.

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::RawPatch;
use vortia_mesh::blocks::structured_box_raw;
use vortia_solvers::{Case, rho_central};

mod common;

use common::{HEADER, write};

const GAMMA: f64 = 1.4;
const R_GAS: f64 = 8314.46261815324 / 28.96;
const LENGTH: f64 = 10.0;
const END: f64 = 0.006;
/// The time step that keeps the Courant number near 0.1 whatever the mesh.
fn step(cells: usize) -> f64 {
    0.00002 * 200.0 / cells as f64
}

/// (density, velocity, pressure)
type State = (f64, f64, f64);

fn list(values: impl Iterator<Item = String>) -> String {
    let body: Vec<String> = values.collect();
    format!("{}\n(\n{}\n)", body.len(), body.join("\n"))
}

fn tube(dir: &Path, cells: usize, left: (f64, f64), right: (f64, f64)) {
    let bounds = Aabb {
        min: Vec3::new(-LENGTH / 2.0, -1.0, -1.0),
        max: Vec3::new(LENGTH / 2.0, 1.0, 1.0),
    };
    let mut raw = structured_box_raw(bounds, [cells, 1, 1]).unwrap();
    let p = raw.patches.clone();
    let merge = |name: &str, kind: &str, from: &[RawPatch]| RawPatch {
        name: name.into(),
        kind: kind.into(),
        start_face: from[0].start_face,
        n_faces: from.iter().map(|p| p.n_faces).sum(),
        groups: vec![kind.into()],
        dict: Default::default(),
    };
    raw.patches = vec![
        merge("ends", "patch", &p[0..2]),
        merge("sides", "empty", &p[2..6]),
    ];
    raw.write_case(dir).unwrap();

    let half =
        |l: f64, r: f64| list((0..cells).map(|i| if i < cells / 2 { l } else { r }.to_string()));
    let field = |name: &str, dims: &str, internal: String, kind: &str| {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class vol{kind}Field; object {name}; }}\n\
                 dimensions {dims}; internalField nonuniform List<{}>\n{internal};\n\
                 boundaryField {{ ends {{ type zeroGradient; }} sides {{ type empty; }} }}\n",
                if kind == "Scalar" { "scalar" } else { "vector" }
            ),
        );
    };
    field("p", "[1 -1 -2 0 0 0 0]", half(left.0, right.0), "Scalar");
    field("T", "[0 0 0 1 0 0 0]", half(left.1, right.1), "Scalar");
    field(
        "U",
        "[0 1 -1 0 0 0 0]",
        list((0..cells).map(|_| "(0 0 0)".to_string())),
        "Vector",
    );
    let write_every = (END / step(cells)).round() as usize;
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application rhoCentralFoam; startFrom startTime; startTime 0; \
             endTime {END}; deltaT {}; writeControl timeStep; writeInterval {write_every}; \
             writePrecision 17;",
            step(cells)
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}fluxScheme Kurganov; ddtSchemes {{ default Euler; }} \
             gradSchemes {{ default Gauss linear; }} divSchemes {{ default none; }} \
             laplacianSchemes {{ default Gauss linear corrected; }} \
             interpolationSchemes {{ default linear; reconstruct(rho) vanLeer; \
             reconstruct(U) vanLeerV; reconstruct(T) vanLeer; }} \
             snGradSchemes {{ default corrected; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!("{HEADER}solvers {{ \"(rho|rhoU|rhoE)\" {{ solver diagonal; }} }}"),
    );
    write(
        &dir.join("constant/thermophysicalProperties"),
        &format!(
            "{HEADER}thermoType {{ type hePsiThermo; mixture pureMixture; transport const; \
             thermo hConst; equationOfState perfectGas; specie specie; \
             energy sensibleInternalEnergy; }} \
             mixture {{ specie {{ nMoles 1; molWeight 28.96; }} \
             thermodynamics {{ Cp 1004.5; Hf 0; }} transport {{ mu 0; Pr 1; }} }}"
        ),
    );
}

/// `f_K(p)` and its derivative: the velocity change across a shock or a rarefaction (Toro 4.2).
fn branch(p: f64, (rho, _, pk): State) -> (f64, f64) {
    let a = (GAMMA * pk / rho).sqrt();
    if p > pk {
        let big_a = 2.0 / ((GAMMA + 1.0) * rho);
        let big_b = (GAMMA - 1.0) / (GAMMA + 1.0) * pk;
        let q = (big_a / (p + big_b)).sqrt();
        ((p - pk) * q, q * (1.0 - 0.5 * (p - pk) / (p + big_b)))
    } else {
        let r = p / pk;
        (
            2.0 * a / (GAMMA - 1.0) * (r.powf((GAMMA - 1.0) / (2.0 * GAMMA)) - 1.0),
            r.powf(-(GAMMA + 1.0) / (2.0 * GAMMA)) / (rho * a),
        )
    }
}

/// The pressure and velocity of the star region, by Newton iteration on `f_L + f_R + Δu = 0`.
fn star(l: State, r: State) -> (f64, f64) {
    let mut p = 0.5 * (l.2 + r.2);
    for _ in 0..100 {
        let (fl, dl) = branch(p, l);
        let (fr, dr) = branch(p, r);
        let next = p - (fl + fr + (r.1 - l.1)) / (dl + dr);
        let next = next.max(1e-8);
        let done = (next - p).abs() / (0.5 * (next + p)) < 1e-14;
        p = next;
        if done {
            break;
        }
    }
    let u = 0.5 * (l.1 + r.1) + 0.5 * (branch(p, r).0 - branch(p, l).0);
    (p, u)
}

/// The exact state at `s = x/t` (Toro 4.5).
fn sample(l: State, r: State, ps: f64, us: f64, s: f64) -> State {
    let g = GAMMA;
    let side = |k: State, left: bool| -> State {
        let (rho, u, p) = k;
        let a = (g * p / rho).sqrt();
        let sign = if left { 1.0 } else { -1.0 };
        let ahead = if left { s < us } else { s >= us };
        if !ahead {
            return k;
        }
        if ps > p {
            // shock
            let q = ((g + 1.0) / (2.0 * g) * ps / p + (g - 1.0) / (2.0 * g)).sqrt();
            let speed = u - sign * a * q;
            let behind =
                rho * ((ps / p + (g - 1.0) / (g + 1.0)) / ((g - 1.0) / (g + 1.0) * ps / p + 1.0));
            if sign * (s - speed) < 0.0 {
                k
            } else {
                (behind, us, ps)
            }
        } else {
            // rarefaction
            let a_star = a * (ps / p).powf((g - 1.0) / (2.0 * g));
            let head = u - sign * a;
            let tail = us - sign * a_star;
            if sign * (s - head) < 0.0 {
                k
            } else if sign * (s - tail) > 0.0 {
                (rho * (ps / p).powf(1.0 / g), us, ps)
            } else {
                let c = 2.0 / (g + 1.0) * (a + sign * (g - 1.0) / 2.0 * (u - s));
                let rho_f = rho * (c / a).powf(2.0 / (g - 1.0));
                let u_f = 2.0 / (g + 1.0) * (sign * a + (g - 1.0) / 2.0 * u + s);
                let p_f = p * (c / a).powf(2.0 * g / (g - 1.0));
                (rho_f, u_f, p_f)
            }
        }
    };
    if s < us {
        side(l, true)
    } else {
        side(r, false)
    }
}

fn scalar(case: &Path, cells: usize, name: &str) -> Vec<f64> {
    let time = format!("{END}");
    ScalarField::read(case.join(&time).join(name))
        .unwrap()
        .internal
        .expand(cells)
        .unwrap()
}

fn velocity(case: &Path, cells: usize) -> Vec<f64> {
    let time = format!("{END}");
    VectorField::read(case.join(&time).join("U"))
        .unwrap()
        .internal
        .expand(cells)
        .unwrap()
        .iter()
        .map(|v| v.x)
        .collect()
}

#[test]
fn the_exact_solver_reproduces_the_textbook_sod_star_state() {
    // Toro's test 1: p* = 0.30313, u* = 0.92745 for (1, 0, 1) | (0.125, 0, 0.1).
    let (ps, us) = star((1.0, 0.0, 1.0), (0.125, 0.0, 0.1));
    assert!((ps - 0.30313).abs() < 1e-4, "p* = {ps}");
    assert!((us - 0.92745).abs() < 1e-4, "u* = {us}");
}

/// Runs the tube on `cells` cells and returns the relative L1 errors of density, velocity and
/// pressure against the exact solution, and the pressure and velocity at the contact.
fn errors(cells: usize) -> ([f64; 3], (f64, f64), (f64, f64)) {
    let (tl, tr) = (348.4, 278.7);
    let (pl, pr) = (1.0e5, 1.0e4);
    let left: State = (pl / (R_GAS * tl), 0.0, pl);
    let right: State = (pr / (R_GAS * tr), 0.0, pr);

    let dir = tempfile::tempdir().unwrap();
    tube(dir.path(), cells, (pl, tl), (pr, tr));
    let case = Case::open(dir.path()).unwrap();
    let steps = rho_central::run(&case, |_| {}).unwrap();
    assert_eq!(steps.len(), (END / step(cells)).round() as usize);

    // The waves must not have reached the closed ends: the tube is 10 m and the fastest wave
    // (the head of the rarefaction) has moved about 2 m.
    let (ps, us) = star(left, right);
    let rho = scalar(dir.path(), cells, "rho");
    let p = scalar(dir.path(), cells, "p");
    let u = velocity(dir.path(), cells);

    let dx = LENGTH / cells as f64;
    let (mut e, mut n) = ([0.0; 3], [0.0; 3]);
    for i in 0..cells {
        let x = -LENGTH / 2.0 + (i as f64 + 0.5) * dx;
        let (re, ue, pe) = sample(left, right, ps, us, x / END);
        for (k, (got, want)) in [(rho[i], re), (u[i], ue), (p[i], pe)]
            .into_iter()
            .enumerate()
        {
            e[k] += (got - want).abs();
            n[k] += want.abs();
        }
    }
    let rel = [e[0] / n[0], e[1] / n[1], e[2] / n[2]];

    // The contact is at `u* t`; pressure and velocity are continuous across it, so they are not
    // smeared there the way the density is.
    let mid = cells / 2 + (us * END / dx) as usize;
    (rel, (p[mid], ps), (u[mid], us))
}

#[test]
fn a_shock_tube_matches_the_exact_riemann_solution() {
    let ([e_rho, e_u, e_p], (pm, ps), (um, us)) = errors(200);
    eprintln!("200 cells, relative L1: rho {e_rho:.4}, u {e_u:.4}, p {e_p:.4}");
    assert!(e_rho < 0.03, "density L1 error {e_rho}");
    assert!(e_p < 0.03, "pressure L1 error {e_p}");
    assert!(e_u < 0.06, "velocity L1 error {e_u}");
    assert!((pm - ps).abs() / ps < 0.02, "p* {pm} against {ps}");
    assert!((um - us).abs() / us < 0.03, "u* {um} against {us}");
}

/// The error of a scheme that is right falls as the mesh is refined. With shocks and contacts the
/// L1 error falls at about first order, so each doubling must cut it by at least a fifth.
#[test]
fn the_error_falls_as_the_tube_is_refined() {
    let coarse = errors(100).0;
    let medium = errors(200).0;
    let fine = errors(400).0;
    for (k, name) in ["density", "velocity", "pressure"].into_iter().enumerate() {
        let (a, b, c) = (coarse[k], medium[k], fine[k]);
        let order = (a / c).log2() / 2.0;
        eprintln!("{name}: L1 {a:.4} {b:.4} {c:.4}, observed order {order:.2}");
        assert!(b < 0.8 * a && c < 0.8 * b, "{name}: {a} {b} {c}");
    }
}
