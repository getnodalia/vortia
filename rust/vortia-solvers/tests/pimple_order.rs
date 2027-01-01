// SPDX-License-Identifier: MIT OR Apache-2.0
//! The transient solver against flows known in closed form: the decay of the
//! Taylor-Green vortex, the order in time of each way of stepping, and a run
//! continued from what it wrote.
//!
//! The vortices live in the box `[0, π]²` with slipping walls, which their
//! symmetry makes exact: no periodic patches are needed.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::RawPatch;
use vortia_mesh::blocks::structured_box_raw;
use vortia_solvers::{Case, pimple};

mod common;

use common::{HEADER, write};

/// One way of stepping, over a box of vortices.
struct Setup {
    cells: usize,
    nu: f64,
    /// The strength of a second vortex, half as wide: with it the vortices
    /// carry each other and the flow is truly nonlinear.
    second: f64,
    ddt: &'static str,
    /// What `PIMPLE` holds besides the correctors of the pressure.
    pimple: &'static str,
    dt: f64,
    end: f64,
    control: &'static str,
}

fn velocity(x: f64, y: f64, second: f64) -> Vec3 {
    // The curl of ψ = sin x sin y + second · sin 2x sin y.
    Vec3::new(
        (x.sin() + second * (2.0 * x).sin()) * y.cos(),
        -(x.cos() + 2.0 * second * (2.0 * x).cos()) * y.sin(),
        0.0,
    )
}

fn centres(n: usize) -> impl Iterator<Item = (f64, f64)> {
    let h = PI / n as f64;
    (0..n * n).map(move |c| (((c % n) as f64 + 0.5) * h, ((c / n) as f64 + 0.5) * h))
}

fn vortices(dir: &Path, s: &Setup) {
    let n = s.cells;
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(PI, PI, PI / n as f64),
    };
    let mut raw = structured_box_raw(bounds, [n, n, 1]).unwrap();
    let p = &raw.patches;
    let merge = |name: &str, kind: &str, from: &[RawPatch]| RawPatch {
        name: name.into(),
        kind: kind.into(),
        start_face: from[0].start_face,
        n_faces: from.iter().map(|p| p.n_faces).sum(),
        groups: vec![],
        dict: Default::default(),
    };
    raw.patches = vec![
        merge("sides", "patch", &p[0..4]),
        merge("frontAndBack", "empty", &p[4..6]),
    ];
    raw.write_case(dir).unwrap();

    let mut u = format!(
        "FoamFile {{ version 2.0; format ascii; class volVectorField; object U; }}\n\
         dimensions [0 1 -1 0 0 0 0]; internalField nonuniform List<vector> {}\n(\n",
        n * n
    );
    for (x, y) in centres(n) {
        let v = velocity(x, y, s.second);
        writeln!(u, "({:e} {:e} 0)", v.x, v.y).unwrap();
    }
    u.push_str(");\nboundaryField { sides { type slip; } frontAndBack { type empty; } }\n");
    write(&dir.join("0/U"), &u);
    write(
        &dir.join("0/p"),
        "FoamFile { version 2.0; format ascii; class volScalarField; object p; }\n\
         dimensions [0 2 -2 0 0 0 0]; internalField uniform 0;\n\
         boundaryField { sides { type zeroGradient; } frontAndBack { type empty; } }\n",
    );
    write(
        &dir.join("constant/transportProperties"),
        &format!("{HEADER}transportModel Newtonian; nu {};", s.nu),
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}simulationType laminar;"),
    );
    control(dir, "startTime", s);
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default {}; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) Gauss linear; \
             div((nuEff*dev2(T(grad(U))))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear orthogonal; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default orthogonal; }}",
            s.ddt
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               p {{ solver PCG; preconditioner DIC; tolerance 1e-11; relTol 0; }} pFinal {{ $p; }} \
               U {{ solver smoothSolver; smoother symGaussSeidel; tolerance 1e-12; relTol 0; }} \
               UFinal {{ $U; }} }} \
             PIMPLE {{ nCorrectors 3; pRefCell 0; pRefValue 0; {} }}",
            s.pimple
        ),
    );
}

fn control(dir: &Path, from: &str, s: &Setup) {
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application pimpleFoam; startFrom {from}; startTime 0; stopAt endTime; \
             endTime {}; deltaT {}; writeFormat ascii; writePrecision 17; timePrecision 8; {}",
            s.end, s.dt, s.control
        ),
    );
}

const AT_END: &str = "writeControl runTime; writeInterval 0.5;";

fn march(dir: &Path) {
    pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
}

fn velocity_at(dir: &Path, time: &str, n: usize) -> Vec<Vec3> {
    let u = VectorField::read(dir.join(time).join("U")).unwrap();
    u.internal.expand(n * n).unwrap().to_vec()
}

fn solution(s: &Setup) -> Vec<Vec3> {
    let dir = tempfile::tempdir().unwrap();
    vortices(dir.path(), s);
    march(dir.path());
    velocity_at(dir.path(), &s.end.to_string(), s.cells)
}

/// The root mean square of the difference, against the first one's.
fn apart(a: &[Vec3], b: &[Vec3]) -> f64 {
    let rms = |it: &mut dyn Iterator<Item = Vec3>| it.map(|v| v.dot(v)).sum::<f64>().sqrt();
    rms(&mut a.iter().zip(b).map(|(&a, &b)| a - b)) / rms(&mut a.iter().copied())
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The velocity and pressure of one vortex after `t`.
fn taylor_green(x: f64, y: f64, nu: f64, t: f64) -> (Vec3, f64) {
    let decay = (-2.0 * nu * t).exp();
    (
        velocity(x, y, 0.0) * decay,
        ((2.0 * x).cos() + (2.0 * y).cos()) / 4.0 * decay * decay,
    )
}

/// How far the vortex of ν = 0.05 is from the closed form after 4 s, when it
/// has lost a third of its speed: the velocity, and the largest gap of the
/// pressure against its largest value.
fn taylor_green_errors(cells: usize) -> (f64, f64) {
    let s = Setup {
        cells,
        nu: 0.05,
        second: 0.0,
        ddt: "backward",
        pimple: "nOuterCorrectors 2; ddtCoupling full;",
        dt: 0.05,
        end: 4.0,
        control: AT_END,
    };
    let dir = tempfile::tempdir().unwrap();
    vortices(dir.path(), &s);
    march(dir.path());
    let (exact, p_exact): (Vec<Vec3>, Vec<f64>) = centres(cells)
        .map(|(x, y)| taylor_green(x, y, s.nu, s.end))
        .unzip();
    let error = apart(&exact, &velocity_at(dir.path(), "4", cells));

    // The level of the pressure is free: compare about the mean.
    let p = ScalarField::read(dir.path().join("4/p")).unwrap();
    let p = p.internal.expand(cells * cells).unwrap().to_vec();
    let mean = p.iter().sum::<f64>() / p.len() as f64;
    let top = p_exact.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let worst = p
        .iter()
        .zip(&p_exact)
        .fold(0.0_f64, |m, (p, e)| m.max((p - mean - e).abs()));
    (error, worst / top)
}

/// The roadmap's criterion, fixed before the first run: the decaying vortex
/// to 1 % on 32 cells across, and its pressure, which no equation of its own
/// marches, to 2 %. The first run missed it by half (1.4 %) and the error
/// fell only with the cell size, because slipping walls kept a friction they
/// do not have (`div_dev2_grad_t`); without it, halving the cells has to cut
/// the error by four or more.
#[test]
fn the_taylor_green_vortex_decays_as_it_should() {
    let (coarse, _) = taylor_green_errors(16);
    let (error, pressure) = taylor_green_errors(32);
    assert!(error < 0.01, "the velocity is {error} away");
    assert!(pressure < 0.02, "the pressure is {pressure} away");
    assert!(coarse > 4.0 * error, "{coarse} then {error}");
}

const CELLS: usize = 32;

fn pair(ddt: &'static str, pimple: &'static str, dt: f64, end: f64) -> Setup {
    Setup {
        cells: CELLS,
        nu: 0.05,
        second: 0.5,
        ddt,
        pimple,
        dt,
        end,
        control: AT_END,
    }
}

/// Continues the vortices saved in `start` at 0.5 to 1.5.
fn continued(start: &Path, ddt: &'static str, pimple: &'static str, dt: f64) -> Vec<Vec3> {
    let dir = tempfile::tempdir().unwrap();
    let s = pair(ddt, pimple, dt, 1.5);
    vortices(dir.path(), &s);
    copy(&start.join("0.5"), &dir.path().join("0.5"));
    control(dir.path(), "latestTime", &s);
    march(dir.path());
    velocity_at(dir.path(), "1.5", CELLS)
}

/// Two vortices that carry each other, continued from a developed flow with
/// steps of 0.1, 0.05 and 0.025 and compared with steps of 0.0015625 on the
/// same mesh, so only the error in time is left. Euler is first order, and so
/// is `backward` with one pass, whose flux lags a step; with more passes, or
/// with the step started from the line through the last two, it is second. SIMPLEC's correction
/// keeps the order.
#[test]
fn the_order_in_time_is_the_one_each_setting_promises() {
    let start = tempfile::tempdir().unwrap();
    let three = "nOuterCorrectors 3; ddtCoupling full;";
    let one = "nOuterCorrectors 1; ddtCoupling full;";
    vortices(start.path(), &pair("backward", three, 0.003125, 0.5));
    march(start.path());
    let fine = continued(start.path(), "backward", three, 0.0015625);
    let errors = |ddt, pimple| {
        [0.1, 0.05, 0.025].map(|dt| apart(&fine, &continued(start.path(), ddt, pimple, dt)))
    };
    for (ddt, pimple, order) in [
        ("Euler", one, 1.0),
        ("Euler", three, 1.0),
        ("backward", one, 1.0),
        ("backward", three, 2.0),
        (
            "backward",
            "nOuterCorrectors 1; ddtCoupling full; extrapolate yes;",
            2.0,
        ),
        (
            "backward",
            "nOuterCorrectors 1; ddtCoupling full; extrapolate yes; consistent yes;",
            2.0,
        ),
    ] {
        let e = errors(ddt, pimple);
        // Over the two halvings.
        let found = (e[0] / e[2]).log2() / 2.0;
        assert!(
            found > order - 0.2 && found < order + 0.4,
            "{ddt}, {pimple}: order {found:.2}, errors {e:?}"
        );
    }
    // At one step length, second order is worth more than ten times first.
    let first = errors("Euler", one);
    let second = errors("backward", three);
    assert!(first[1] > 10.0 * second[1], "{first:?} {second:?}");
}

/// Why `ddtCoupling full` exists: on 16 cells, OpenFOAM's scaled-down
/// coupling moves the answer further the shorter the step, and the full one
/// does not.
#[test]
fn full_coupling_leaves_an_answer_shorter_steps_do_not_spoil() {
    let run = |pimple, dt| {
        solution(&Setup {
            cells: 16,
            ..pair("backward", pimple, dt, 1.0)
        })
    };
    let moved = |pimple| {
        let last = run(pimple, 0.0015625);
        [0.025, 0.0125, 0.00625].map(|dt| apart(&last, &run(pimple, dt)))
    };
    let limited = moved("nOuterCorrectors 2;");
    let full = moved("nOuterCorrectors 2; ddtCoupling full;");
    assert!(limited[2] > 2e-3, "{limited:?}");
    assert!(full[2] < 5e-5, "{full:?}");
}

/// A run continued from what it wrote is the run that never stopped, with
/// the scheme that needs two steps of the past.
#[test]
fn a_continued_run_is_the_run_that_never_stopped() {
    let settings = "nOuterCorrectors 2; ddtCoupling full; extrapolate yes;";
    let dir = tempfile::tempdir().unwrap();
    vortices(dir.path(), &pair("backward", settings, 0.05, 1.5));
    march(dir.path());
    let whole = velocity_at(dir.path(), "1.5", CELLS);
    let parts = continued(dir.path(), "backward", settings, 0.05);
    let gap = apart(&whole, &parts);
    assert!(gap < 1e-9, "{gap}");

    // Without the step before it, the first step is Euler's and it shows.
    for name in ["U_0", "phi_0"] {
        std::fs::remove_file(dir.path().join("0.5").join(name)).unwrap();
    }
    let gap = apart(&whole, &continued(dir.path(), "backward", settings, 0.05));
    assert!(gap > 1e-6, "{gap}");
}

/// `residualControl` ends the passes of a step when they stop changing it,
/// after one last pass with the `Final` solvers.
#[test]
fn residual_control_ends_the_passes() {
    let passes = |pimple| {
        let dir = tempfile::tempdir().unwrap();
        vortices(dir.path(), &pair("backward", pimple, 0.05, 0.5));
        let mut text = String::new();
        pimple::run(&Case::open(dir.path()).unwrap(), |l| text.push_str(l)).unwrap();
        (
            text.matches("PIMPLE: iteration").count(),
            velocity_at(dir.path(), "0.5", CELLS),
        )
    };
    let (all, reference) = passes("nOuterCorrectors 20; ddtCoupling full;");
    let (some, u) = passes(
        "nOuterCorrectors 20; ddtCoupling full; \
         residualControl { U { tolerance 1e-5; relTol 0; } p { tolerance 1e-4; relTol 0; } }",
    );
    assert_eq!(all, 200);
    assert!((30..150).contains(&some), "{some}");
    assert!(apart(&reference, &u) < 1e-4);
}

#[test]
fn settings_that_mean_nothing_are_refused() {
    for (ddt, pimple, says) in [
        ("Euler", "extrapolate yes;", "backward"),
        ("backward", "ddtCoupling some;", "ddtCoupling"),
        ("CrankNicolson 0.9", "", "CrankNicolson"),
        (
            "backward",
            "residualControl { U tight; }",
            "residualControl",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        vortices(
            dir.path(),
            &Setup {
                cells: 4,
                ..pair(ddt, pimple, 0.1, 0.1)
            },
        );
        let err = Case::open(dir.path())
            .and_then(|case| pimple::run(&case, |_| {}))
            .unwrap_err()
            .to_string();
        assert!(err.contains(says), "{err}");
    }
}
