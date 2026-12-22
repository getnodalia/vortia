//! The implicit step of `vortiaCentralFoam` with viscosity: the state a run settles on is the one
//! whose fluxes balance, so it cannot depend on how long the local time steps were. Two parallel
//! supersonic streams of one pressure and one temperature mix through a layer a few cells thick.

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::VectorField;
use vortia_mesh::blocks::structured_box_raw;
use vortia_solvers::{Case, rho_central};

mod common;

use common::{HEADER, rho_central_dictionaries, write};

const ALONG: usize = 24;
const ACROSS: usize = 20;
const LENGTH: f64 = 0.1;
const FAST: f64 = 900.0;
const SLOW: f64 = 600.0;

/// Writes a 5 degree slice of a ring, one inlet speed on each half of its height.
fn layer(dir: &Path) {
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(LENGTH, 1.0, 1.0),
    };
    let mut raw = structured_box_raw(bounds, [ALONG, ACROSS, 1]).unwrap();
    for p in &mut raw.points {
        let r = 0.05 + 0.02 * p.y;
        let side = if p.z > 0.5 { 1.0 } else { -1.0 };
        (p.y, p.z) = (r, side * r * 2.5_f64.to_radians().tan());
    }
    for (patch, (name, kind)) in raw.patches.iter_mut().zip([
        ("inlet", "patch"),
        ("outlet", "patch"),
        ("inner", "patch"),
        ("outer", "patch"),
        ("front", "wedge"),
        ("back", "wedge"),
    ]) {
        (patch.name, patch.kind) = (name.into(), kind.into());
        patch.groups = vec![kind.into()];
    }
    raw.write_case(dir).unwrap();

    let speeds: String = (0..ACROSS)
        .map(|j| format!("({} 0 0) ", if j < ACROSS / 2 { FAST } else { SLOW }))
        .collect();
    for (name, dims, class, value, inlet, side) in [
        (
            "p",
            "[1 -1 -2 0 0 0 0]",
            "Scalar",
            "1e5",
            "uniform 1e5".to_string(),
            "type zeroGradient;",
        ),
        (
            "T",
            "[0 0 0 1 0 0 0]",
            "Scalar",
            "300",
            "uniform 300".into(),
            "type zeroGradient;",
        ),
        (
            "U",
            "[0 1 -1 0 0 0 0]",
            "Vector",
            "(750 0 0)",
            format!("nonuniform List<vector> {ACROSS} ( {speeds})"),
            "type slip;",
        ),
    ] {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class vol{class}Field; object {name}; }}\n\
                 dimensions {dims}; internalField uniform {value};\n\
                 boundaryField {{ inlet {{ type fixedValue; value {inlet}; }} \
                 outlet {{ type zeroGradient; }} inner {{ {side} }} outer {{ {side} }} \
                 front {{ type wedge; }} back {{ type wedge; }} }}\n"
            ),
        );
    }
    rho_central_dictionaries(dir, 1.0, 1.0);
    replace(dir, "constant/thermophysicalProperties", "mu 0", "mu 0.08");
    replace(
        dir,
        "system/fvSolution",
        "solvers {",
        "solvers { \"(U|e)\" { solver smoothSolver; smoother symGaussSeidel; \
         tolerance 1e-14; relTol 0; }",
    );
    replace(
        dir,
        "system/fvSchemes",
        "default Euler",
        "default localEuler",
    );
    replace(
        dir,
        "system/fvSchemes",
        "divSchemes { default none; }",
        "divSchemes { default none; div(tauMC) Gauss linear; }",
    );
}

fn replace(dir: &Path, name: &str, from: &str, to: &str) {
    let path = dir.join(name);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "{name} has no '{from}': {text}");
    std::fs::write(&path, text.replacen(from, to, 1)).unwrap();
}

/// The velocities the mixing layer settles on with this Courant number, for the waves and for
/// the diffusion, and the mass its cells leave unbalanced. First order: a limiter would keep the
/// last digits moving.
fn settled(courant: f64, implicit: &str, iterations: usize) -> (Vec<Vec3>, f64) {
    run(courant, implicit, iterations, "upwind", "")
}

/// The same with a `reconstruct` scheme and more entries for `controlDict`.
fn run(
    courant: f64,
    implicit: &str,
    iterations: usize,
    limiter: &str,
    more: &str,
) -> (Vec<Vec3>, f64) {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    layer(dir);
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
             endTime {iterations}; deltaT 1; writeControl timeStep; writeInterval {iterations}; \
             writePrecision 17; maxCo {courant}; implicit {implicit}; maxDiffusionCo {courant}; \
             maxDeltaT 1; rDeltaTSmoothingCoeff 0.5; noSwirl true; {more} \
             vortiaConvergence {{ enabled no; }}"
        ),
    );
    for (field, scheme) in [("rho", "vanLeer"), ("U", "vanLeerV"), ("T", "vanLeer")] {
        let (from, to) = (
            format!("reconstruct({field}) {scheme};"),
            format!("reconstruct({field}) {limiter};"),
        );
        replace(dir, "system/fvSchemes", &from, &to);
    }
    let case = Case::open(dir).unwrap();
    rho_central::run_vortia(&case, |_| {}).unwrap();
    let u = VectorField::read(dir.join(iterations.to_string()).join("U"))
        .unwrap()
        .internal
        .expand(ALONG * ACROSS)
        .unwrap();
    let report = std::fs::read_to_string(dir.join("vortia-convergence.json")).unwrap();
    let mass = report.split("\"localMass\":").nth(1).unwrap();
    (u, mass.split(',').next().unwrap().parse().unwrap())
}

#[test]
fn the_settled_viscous_flow_does_not_depend_on_the_time_step() {
    let (reference, explicit_mass) = settled(0.2, "no", 3000);
    for courant in [1.0, 5.0] {
        let (u, mass) = settled(courant, "yes", 600);
        let worst = u
            .iter()
            .zip(&reference)
            .map(|(a, b)| (*a - *b).norm() / (FAST - SLOW))
            .fold(0.0, f64::max);
        eprintln!("courant {courant}: {worst:.2e} off, mass {mass:.2e} ({explicit_mass:.2e})");
        assert!(worst < 1e-9, "courant {courant}: {worst}");
        assert!(mass < 1e-9, "courant {courant}: {mass}");
    }
}

/// With the limiters free the cells keep trading mass; held, they close it, and the flow is the
/// one the free limiters were circling around.
#[test]
fn held_limiters_let_the_flow_close_its_mass() {
    let (free, free_mass) = run(2.0, "yes", 1500, "Minmod", "");
    let (held, held_mass) = run(2.0, "yes", 1500, "Minmod", "freezeLimiters 500;");
    let apart = held
        .iter()
        .zip(&free)
        .map(|(a, b)| (*a - *b).norm() / (FAST - SLOW))
        .fold(0.0, f64::max);
    eprintln!("mass {free_mass:.2e} free, {held_mass:.2e} held; {apart:.2e} apart");
    assert!(held_mass < 1e-9, "{held_mass}");
    assert!(held_mass < 1e-3 * free_mass, "{held_mass} {free_mass}");
    assert!(apart < 0.01, "{apart}");
}

#[test]
fn holding_the_limiters_takes_a_positive_whole_number_and_the_implicit_step() {
    let dir = tempfile::tempdir().unwrap();
    layer(dir.path());
    for (value, implicit) in [
        ("0", "yes"),
        ("-5", "yes"),
        ("soon", "yes"),
        ("2.5", "yes"),
        ("5", "no"),
    ] {
        write(
            &dir.path().join("system/controlDict"),
            &format!(
                "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
                 endTime 1; deltaT 1; writeControl timeStep; writeInterval 1; maxCo 1; \
                 implicit {implicit}; maxDeltaT 1; noSwirl true; freezeLimiters {value};"
            ),
        );
        let case = Case::open(dir.path()).unwrap();
        let error = rho_central::run_vortia(&case, |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("freezeLimiters"), "{value}: {error}");
    }
}

/// One cell whose update fails shortens the steps around itself, not those of the whole domain.
#[test]
fn a_cell_that_fails_does_not_shorten_the_steps_far_from_it() {
    const CELLS: usize = ALONG * ACROSS;
    const BAD: usize = ALONG * (ACROSS / 2) + ALONG - 4;
    let steps = |speed: f64| {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        layer(dir);
        let cells: String = (0..CELLS)
            .map(|c| format!("({} 0 0) ", if c == BAD { speed } else { 750.0 }))
            .collect();
        replace(
            dir,
            "0/U",
            "internalField uniform (750 0 0)",
            &format!("internalField nonuniform List<vector> {CELLS} ( {cells})"),
        );
        write(
            &dir.join("system/controlDict"),
            &format!(
                "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
                 endTime 1; deltaT 1; writeControl timeStep; writeInterval 1; \
                 writePrecision 17; maxCo 2; maxDiffusionCo 1e9; maxDeltaT 1; \
                 rDeltaTSmoothingCoeff 0.5; noSwirl true; vortiaConvergence {{ enabled no; }}"
            ),
        );
        let mut log = String::new();
        rho_central::run_vortia(&Case::open(dir).unwrap(), |l| log.push_str(l)).unwrap();
        let rate = vortia_fields::ScalarField::read(dir.join("1/rDeltaT"))
            .unwrap()
            .internal
            .expand(CELLS)
            .unwrap();
        (rate, log)
    };
    let (even, quiet) = steps(750.0);
    assert!(!quiet.contains("rejected"), "{quiet}");
    let (rate, log) = steps(5000.0);
    assert!(log.contains("halving local steps in 1 cells"), "{log}");
    // Beside the inlet, twenty cells upstream, the step is the one it had.
    for c in (0..CELLS).step_by(ALONG) {
        assert!(
            (rate[c] / even[c] - 1.0).abs() < 1e-6,
            "cell {c}: {} against {}",
            rate[c],
            even[c]
        );
    }
    assert!(rate[BAD] > 4.0 * even[BAD]);
}
