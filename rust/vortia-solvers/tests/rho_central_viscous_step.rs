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
    run_in(dir.path(), courant, implicit, iterations, limiter, more)
}

fn run_in(
    dir: &Path,
    courant: f64,
    implicit: &str,
    iterations: usize,
    limiter: &str,
    more: &str,
) -> (Vec<Vec3>, f64) {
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
    solve(dir, iterations)
}

/// Runs the case as it stands: the velocities at `iterations` and the mass left unbalanced.
fn solve(dir: &Path, iterations: usize) -> (Vec<Vec3>, f64) {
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

/// With friction and conduction in the matrix of several sweeps the steps can be much longer, and
/// the flow is still the one whose fluxes balance.
#[test]
fn several_sweeps_settle_on_the_same_flow() {
    let (reference, _) = settled(1.0, "yes", 1500);
    for sweeps in [1, 5] {
        let more = format!("implicitSweeps {sweeps};");
        let (u, mass) = run(50.0, "yes", 600, "upwind", &more);
        let worst = u
            .iter()
            .zip(&reference)
            .map(|(a, b)| (*a - *b).norm() / (FAST - SLOW))
            .fold(0.0, f64::max);
        eprintln!("{sweeps} sweeps: {worst:.2e} off, mass {mass:.2e}");
        assert!(worst < 1e-9, "{sweeps}: {worst}");
        assert!(mass < 1e-9, "{sweeps}: {mass}");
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

/// `freezeLimiters` counts the iterations of the case, not those since it was last continued: a run
/// that goes on from past it goes on held, and does not lose the balance it had.
#[test]
fn a_run_that_goes_on_keeps_its_limiters_held() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let (_, held) = run_in(dir, 2.0, "yes", 1500, "Minmod", "freezeLimiters 500;");
    for (from, to) in [
        ("startFrom startTime;", "startFrom latestTime;"),
        ("endTime 1500;", "endTime 1900;"),
        ("writeInterval 1500;", "writeInterval 400;"),
    ] {
        replace(dir, "system/controlDict", from, to);
    }
    let (_, after) = solve(dir, 1900);
    eprintln!("mass {held:.2e} held, {after:.2e} after 400 more");
    assert!(after < 1e-7, "{after}");
}

/// Stopping and going on is the same as not stopping: how far each limiter had closed is kept with
/// the state, so the flow does not start to settle again.
#[test]
fn a_run_that_goes_on_is_the_one_that_did_not_stop() {
    let held = "freezeLimiters 100;";
    let (whole, _) = run(2.0, "yes", 400, "Minmod", held);
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    run_in(dir, 2.0, "yes", 300, "Minmod", held);
    for (from, to) in [
        ("startFrom startTime;", "startFrom latestTime;"),
        ("endTime 300;", "endTime 400;"),
        ("writeInterval 300;", "writeInterval 100;"),
    ] {
        replace(dir, "system/controlDict", from, to);
    }
    let apart = |u: &[Vec3]| {
        u.iter()
            .zip(&whole)
            .map(|(a, b)| (*a - *b).norm() / (FAST - SLOW))
            .fold(0.0, f64::max)
    };
    let (kept, _) = solve(dir, 400);
    // Without the file, as in a case an earlier version wrote, it goes on from open limiters.
    std::fs::remove_file(dir.join("300/uniform/heldLimiters")).unwrap();
    std::fs::remove_dir_all(dir.join("400")).unwrap();
    let (lost, _) = solve(dir, 400);
    let (kept, lost) = (apart(&kept), apart(&lost));
    eprintln!("{kept:.2e} apart with the limiters kept, {lost:.2e} without");
    assert!(kept < 1e-7, "{kept}");
    assert!(lost > 100.0 * kept, "{lost}");
}

/// The gas an inlet lets in at a total pressure keeps its speed when a run stops there and goes on:
/// a time directory that said it stood still hit the nozzle with its whole pressure again.
#[test]
fn an_inlet_at_a_total_pressure_goes_on_at_the_speed_it_had() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    layer(dir);
    for (name, value, inlet, outlet) in [
        (
            "p",
            "1.0e5",
            "type totalPressure; p0 uniform 1.2e5; psi thermo:psi; gamma 1.4; value uniform 1.2e5;",
            "type fixedValue; value uniform 1e5;",
        ),
        (
            "T",
            "300",
            "type totalTemperature; T0 uniform 316; psi thermo:psi; gamma 1.4; value uniform 316;",
            "type zeroGradient;",
        ),
        (
            "U",
            "(180 0 0)",
            "type pressureInletOutletVelocity; value uniform (0 0 0);",
            "type zeroGradient;",
        ),
    ] {
        let path = dir.join("0").join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        let (head, rest) = text.split_once("internalField uniform ").unwrap();
        let (_, sides) = rest.split_once("outlet { type zeroGradient; }").unwrap();
        let text = format!(
            "{head}internalField uniform {value};\nboundaryField {{ inlet {{ {inlet} }} \
             outlet {{ {outlet} }}{sides}"
        );
        std::fs::write(&path, text).unwrap();
    }
    let control = |start: &str, end: usize, every: usize| {
        write(
            &dir.join("system/controlDict"),
            &format!(
                "{HEADER}application vortiaCentralFoam; startFrom {start}; startTime 0; \
                 endTime {end}; deltaT 1; writeControl timeStep; writeInterval {every}; \
                 writePrecision 17; maxCo 2; implicit yes; maxDeltaT 1; \
                 rDeltaTSmoothingCoeff 0.5; noSwirl true; vortiaConvergence {{ enabled no; }}"
            ),
        );
    };
    let pressures = |time: &str| {
        vortia_fields::ScalarField::read(dir.join(time).join("p"))
            .unwrap()
            .internal
            .expand(ALONG * ACROSS)
            .unwrap()
    };
    control("startTime", 400, 400);
    rho_central::run_vortia(&Case::open(dir).unwrap(), |_| {}).unwrap();
    control("latestTime", 405, 5);
    rho_central::run_vortia(&Case::open(dir).unwrap(), |_| {}).unwrap();
    let jump = pressures("405")
        .iter()
        .zip(pressures("400"))
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    eprintln!("{jump:.2e} Pa after going on");
    assert!(jump < 10.0, "{jump} Pa");
    let inlet = VectorField::read(dir.join("400/U")).unwrap();
    let mesh = vortia_mesh::PolyMesh::read_case(dir).unwrap();
    let patch = mesh.patches().iter().find(|p| p.name == "inlet").unwrap();
    let speeds = inlet.patch_field(patch).unwrap().value.clone().unwrap();
    for u in speeds.expand(ACROSS).unwrap() {
        assert!((100.0..250.0).contains(&u.x), "{u:?}");
    }
}

#[test]
fn the_sweeps_are_a_whole_number_of_implicit_ones() {
    let dir = tempfile::tempdir().unwrap();
    layer(dir.path());
    let control = |value: &str, implicit: &str| {
        write(
            &dir.path().join("system/controlDict"),
            &format!(
                "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
                 endTime 1; deltaT 1; writeControl timeStep; writeInterval 1; maxCo 1; \
                 implicit {implicit}; maxDeltaT 1; noSwirl true; implicitSweeps {value};"
            ),
        );
        Case::open(dir.path()).unwrap()
    };
    for (value, implicit) in [
        ("0", "yes"),
        ("-5", "yes"),
        ("some", "yes"),
        ("2.5", "yes"),
        ("101", "yes"),
        ("99999999999999999999", "yes"),
        ("5", "no"),
    ] {
        let error = rho_central::run_vortia(&control(value, implicit), |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("implicitSweeps"), "{value}: {error}");
    }
    let error = rho_central::run(&control("5", "yes"), |_| {})
        .unwrap_err()
        .to_string();
    assert!(error.contains("implicitSweeps"), "{error}");
    for value in ["1", "100"] {
        rho_central::run_vortia(&control(value, "yes"), |_| {}).unwrap();
    }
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

/// The pair of the outlet's pressure, as `vortia new` writes it.
const OUTLET_VELOCITY: &str = "type codedFixedValue; value uniform (0 0 0); \
    name shockAwareOutletVelocity; code\n#{\n\
    const scalar gamma = 1.4, gasR = 287.0, totalT = 300.0, pFar = 100000.0;\n\
    const auto& T = patch().lookupPatchField<volScalarField>(\"T\");\n\
    const auto& p = patch().lookupPatchField<volScalarField>(\"p\");\n\
    const scalarField ti(T.patchInternalField());\n\
    const scalarField pi(p.patchInternalField());\n\
    const vectorField ui(this->patchInternalField());\n\
    const vectorField n(patch().nf());\n\
    vectorField ub(ui);\n\
    const scalar cstar = sqrt(2*gamma*gasR*totalT/(gamma+1));\n\
    const scalar cp = gamma*gasR/(gamma-1);\n\
    forAll(ub,i) {\n\
    const scalar c = sqrt(gamma*gasR*max(ti[i],scalar(1)));\n\
    const scalar z = max(pi[i],scalar(1e-12))/(gasR*max(ti[i],scalar(1)))*c;\n\
    const scalar un = ui[i]&n[i];\n\
    const scalar m2 = sqr(un/c);\n\
    if (un > 0 && m2 >= 1 && pi[i]*(1+2*gamma/(gamma+1)*(m2-1)) >= pFar) { continue; }\n\
    const scalar out = un+min(c,max(-2*c,(pi[i]-pFar)/z));\n\
    if (out > 0) { ub[i] = ui[i]+n[i]*(out-un); continue; }\n\
    scalar lo = 0, hi = cstar;\n\
    for (int k=0; k<60; ++k) {\n\
    const scalar q = 0.5*(lo+hi);\n\
    const scalar pb = pFar*pow(1-sqr(q)/(2*cp*totalT),gamma/(gamma-1));\n\
    if (pb > pi[i]+z*(un+q)) { lo = q; } else { hi = q; }\n\
    }\n\
    ub[i] = -n[i]*0.5*(lo+hi);\n\
    }\n\
    operator==(ub);\n#};";

/// A ring closed at one end, at a tenth of the pressure outside and with its hot gas on its way
/// out below the speed of sound: the pressure outside fills it at once. With the velocity of the
/// cell on the face its last cells first gave away gas as dense as the gas outside.
#[test]
fn a_ring_below_the_pressure_outside_takes_gas_in_through_the_outlet() {
    const CELLS: usize = ALONG * ACROSS;
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    layer(dir);
    replace(dir, "constant/thermophysicalProperties", "mu 0.08", "mu 0");
    for (name, value, inlet, outlet) in [
        (
            "p",
            "1e4",
            "type zeroGradient;",
            "type codedMixed; name shockAwarePressureOutlet; refValue uniform 1e5; \
             refGradient uniform 0; valueFraction uniform 1; value uniform 1e5; code\n#{\n\
             const auto& u = patch().lookupPatchField<volVectorField>(\"U\");\n\
             const auto& t = patch().lookupPatchField<volScalarField>(\"T\");\n\
             const vectorField n(patch().nf());\n\
             const scalarField pi(this->patchInternalField());\n\
             const scalar gamma = 1.4, gasR = 287.0, pFar = 100000.0;\n\
             this->refGrad() = 0;\n\
             forAll(this->valueFraction(),i)\n\
             {\n\
             const scalar un = u[i]&n[i];\n\
             const scalar m2 = sqr(un)/(gamma*gasR*max(t[i],scalar(1)));\n\
             this->refValue()[i] = un < 0 ? pFar*pow(1+0.5*(gamma-1)*m2,-gamma/(gamma-1)) : pFar;\n\
             const scalar shocked = pi[i]*(1+2*gamma/(gamma+1)*(m2-1));\n\
             this->valueFraction()[i] = (un > 0 && m2 >= 1 && shocked >= pFar) ? 0 : 1;\n\
             }\n#};",
        ),
        (
            "T",
            "600",
            "type zeroGradient;",
            "type inletOutlet; phi phi; inletValue uniform 300; value uniform 300;",
        ),
        ("U", "(400 0 0)", "type slip;", OUTLET_VELOCITY),
    ] {
        let path = dir.join("0").join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        let (head, rest) = text.split_once("internalField uniform ").unwrap();
        let (_, rest) = rest.split_once(';').unwrap();
        let (_, sides) = rest.split_once("outlet { type zeroGradient; }").unwrap();
        let text = format!(
            "{head}internalField uniform {value};\nboundaryField {{ inlet {{ {inlet} }} \
             outlet {{ {outlet} }}{sides}"
        );
        std::fs::write(&path, text).unwrap();
    }
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
             endTime 600; deltaT 1; writeControl timeStep; writeInterval 1; \
             writePrecision 17; maxCo 0.5; maxDeltaT 1; rDeltaTSmoothingCoeff 0.5; \
             noSwirl true; vortiaConvergence {{ enabled no; }}"
        ),
    );
    rho_central::run_vortia(&Case::open(dir).unwrap(), |_| {}).unwrap();
    let pressures = |time: &str| {
        vortia_fields::ScalarField::read(dir.join(time).join("p"))
            .unwrap()
            .internal
            .expand(CELLS)
            .unwrap()
    };
    // Steps one to three: 14, 39 and 41 kPa, against 14, 17 and 23 with the cell's own velocity.
    let early = pressures("3");
    for c in (ALONG - 1..CELLS).step_by(ALONG) {
        assert!(early[c] > 3.5e4, "cell {c}: {} Pa", early[c]);
    }
    let mean = pressures("600").iter().sum::<f64>() / CELLS as f64;
    assert!((mean / 1.0e5 - 1.0).abs() < 0.1, "{mean} Pa");
}

/// On cells far from square the viscous flux has a part the implicit matrix does not hold. A step
/// longer than the diffusion time of a cell takes it once, from the start of the step: taken again
/// from the swept velocity, it pushed the wrong way and a bump in still gas grew without end.
#[test]
fn a_bump_in_still_gas_dies_out_on_slanted_cells_whatever_the_step() {
    let left = |courant: f64, more: &str| {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        layer(dir);
        let path = dir.join("constant/polyMesh/points");
        let text = std::fs::read_to_string(&path).unwrap();
        // Each row of cells moved along the axis by twice its height: slanted by 63 degrees.
        let slanted: String = text
            .lines()
            .map(|line| {
                let point = line
                    .trim()
                    .strip_prefix('(')
                    .and_then(|l| l.strip_suffix(')'))
                    .map(|l| {
                        l.split_whitespace()
                            .map(|v| v.parse().unwrap())
                            .collect::<Vec<f64>>()
                    });
                match point.as_deref() {
                    Some(&[x, y, z]) => format!("({:?} {y:?} {z:?})\n", x + 2.0 * (y - 0.05)),
                    _ => format!("{line}\n"),
                }
            })
            .collect();
        assert_ne!(slanted, text);
        std::fs::write(&path, slanted).unwrap();
        const CELLS: usize = ALONG * ACROSS;
        const BUMP: usize = ALONG * (ACROSS / 2) + ALONG / 2;
        let cells: String = (0..CELLS)
            .map(|c| if c == BUMP { "(1 1 0) " } else { "(0 0 0) " })
            .collect();
        for (from, to) in [
            (
                "internalField uniform (750 0 0)".to_owned(),
                format!("internalField nonuniform List<vector> {CELLS} ( {cells})"),
            ),
            (
                "inlet { type fixedValue;".to_owned(),
                "inlet { type zeroGradient;".to_owned(),
            ),
        ] {
            replace(dir, "0/U", &from, &to);
        }
        replace(dir, "constant/thermophysicalProperties", "mu 0.08", "mu 5");
        write(
            &dir.join("system/controlDict"),
            &format!(
                "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
                 endTime 200; deltaT 1; writeControl timeStep; writeInterval 200; \
                 writePrecision 17; maxCo 5; implicit yes; {more} maxDiffusionCo {courant}; \
                 maxDeltaT 1; rDeltaTSmoothingCoeff 0.5; noSwirl true; \
                 vortiaConvergence {{ enabled no; }}"
            ),
        );
        rho_central::run_vortia(&Case::open(dir).unwrap(), |_| {}).unwrap();
        VectorField::read(dir.join("200/U"))
            .unwrap()
            .internal
            .expand(CELLS)
            .unwrap()
            .iter()
            .map(|u| u.norm())
            .fold(0.0, f64::max)
    };
    for more in ["", "implicitSweeps 1;", "implicitSweeps 5;"] {
        for courant in [0.5, 5.0, 50.0, 500.0] {
            let u = left(courant, more);
            eprintln!("courant {courant} {more}: {u:.2e} m/s left of 1.4");
            assert!(u < 0.01, "courant {courant} {more}: {u}");
        }
    }
}

/// By the axis the wedge is a hair thick, and nothing diffuses out through its sides: the implicit
/// step there is as long as anywhere else in gas this viscous. Counting the sides, the core of a
/// turbulent jet marched hundreds of times slower than the gas around it.
#[test]
fn the_implicit_step_by_the_axis_is_as_long_as_away_from_it() {
    const CELLS: usize = ALONG * ACROSS;
    let rates = |implicit: &str| {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        layer(dir);
        let path = dir.join("constant/polyMesh/points");
        let text = std::fs::read_to_string(&path).unwrap();
        // The ring moved in, from 50 mm to 0.1 mm of the axis.
        let inwards: String = text
            .lines()
            .map(|line| {
                let point = line
                    .trim()
                    .strip_prefix('(')
                    .and_then(|l| l.strip_suffix(')'))
                    .map(|l| {
                        l.split_whitespace()
                            .map(|v| v.parse().unwrap())
                            .collect::<Vec<f64>>()
                    });
                match point.as_deref() {
                    Some(&[x, y, z]) => {
                        let nearer = (y - 0.0499) / y;
                        format!("({x:?} {:?} {:?})\n", y * nearer, z * nearer)
                    }
                    _ => format!("{line}\n"),
                }
            })
            .collect();
        assert_ne!(inwards, text);
        std::fs::write(&path, inwards).unwrap();
        replace(dir, "constant/thermophysicalProperties", "mu 0.08", "mu 5");
        write(
            &dir.join("system/controlDict"),
            &format!(
                "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
                 endTime 1; deltaT 1; writeControl timeStep; writeInterval 1; \
                 writePrecision 17; maxCo 5; implicit {implicit}; maxDiffusionCo 0.2; \
                 maxDeltaT 1; rDeltaTSmoothingCoeff 1; noSwirl true; \
                 vortiaConvergence {{ enabled no; }}"
            ),
        );
        rho_central::run_vortia(&Case::open(dir).unwrap(), |_| {}).unwrap();
        vortia_fields::ScalarField::read(dir.join("1/rDeltaT"))
            .unwrap()
            .internal
            .expand(CELLS)
            .unwrap()
    };
    let (implicit, explicit) = (rates("yes"), rates("no"));
    let column = ALONG / 2;
    let away = ALONG * (ACROSS / 2) + column;
    let ratio = |rate: &[f64]| rate[column] / rate[away];
    eprintln!(
        "by the axis {:.2} implicit, {:.0} explicit",
        ratio(&implicit),
        ratio(&explicit)
    );
    assert!(ratio(&implicit) < 1.5, "{}", ratio(&implicit));
    // The explicit step has the hoop stress in it and keeps the short one.
    assert!(ratio(&explicit) > 50.0, "{}", ratio(&explicit));
}

/// Gas dragged along a ring between a wall that slides and one that does not, both held at one
/// temperature: friction heats it, and the heat leaves through the walls. The laws of friction and
/// conduction give the exact profiles, `u = U s` and `T - Tw = Pr U^2 / (2 cp) s (1 - s)` with
/// `s = ln(r / inner) / ln(outer / inner)`.
#[test]
fn walls_held_at_a_temperature_take_the_heat_of_friction_away() {
    const SPEED: f64 = 300.0;
    let error = |iterations: usize, more: &str| {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        layer(dir);
        for (name, open, inner, outer, start) in [
            (
                "p",
                "type fixedValue; value uniform 1e5;",
                "type zeroGradient;",
                "type zeroGradient;",
                "uniform 1e5",
            ),
            (
                "T",
                "type zeroGradient;",
                "type fixedValue; value uniform 300;",
                "type fixedValue; value uniform 300;",
                "uniform 300",
            ),
            (
                "U",
                "type zeroGradient;",
                "type noSlip;",
                "type fixedValue; value uniform (300 0 0);",
                "uniform (150 0 0)",
            ),
        ] {
            let path = dir.join("0").join(name);
            let text = std::fs::read_to_string(&path).unwrap();
            let head = text.split("internalField").next().unwrap();
            std::fs::write(
                &path,
                format!(
                    "{head}internalField {start};\nboundaryField {{ inlet {{ {open} }} \
                     outlet {{ {open} }} inner {{ {inner} }} outer {{ {outer} }} \
                     front {{ type wedge; }} back {{ type wedge; }} }}\n"
                ),
            )
            .unwrap();
        }
        write(
            &dir.join("system/controlDict"),
            &format!(
                "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
                 endTime {iterations}; deltaT 1; writeControl timeStep; \
                 writeInterval {iterations}; writePrecision 17; implicit yes; \
                 {more} maxDeltaT 1; rDeltaTSmoothingCoeff 0.5; noSwirl true; \
                 vortiaConvergence {{ enabled no; }}"
            ),
        );
        rho_central::run_vortia(&Case::open(dir).unwrap(), |_| {}).unwrap();
        let end = dir.join(iterations.to_string());
        let t = vortia_fields::ScalarField::read(end.join("T"))
            .unwrap()
            .internal
            .expand(ALONG * ACROSS)
            .unwrap();
        let u = VectorField::read(end.join("U"))
            .unwrap()
            .internal
            .expand(ALONG * ACROSS)
            .unwrap();
        // Pr 1, cp 1004.5: the most the gas is warmer than its walls.
        let hottest = SPEED * SPEED / (8.0 * 1004.5);
        (0..ACROSS)
            .map(|j| {
                let r = 0.05 + 0.02 * (j as f64 + 0.5) / ACROSS as f64;
                let s = (r / 0.05_f64).ln() / (0.07_f64 / 0.05).ln();
                let cell = ALONG * j + ALONG / 2;
                let warm = (t[cell] - 300.0 - 4.0 * hottest * s * (1.0 - s)).abs() / hottest;
                (warm, (u[cell].x - SPEED * s).abs() / SPEED)
            })
            .fold((0.0_f64, 0.0_f64), |a, b| (a.0.max(b.0), a.1.max(b.1)))
    };
    for more in [
        "maxCo 5; maxDiffusionCo 5;",
        "maxCo 5; maxDiffusionCo 50; implicitSweeps 5;",
    ] {
        let (t, u) = error(2000, more);
        eprintln!("{more} temperature {t:.2e}, speed {u:.2e} off");
        // With twice the cells across it is 5e-3: the schemes round the hottest point off.
        assert!(t < 0.04 && u < 1e-3, "{more} {t} {u}");
    }
}
