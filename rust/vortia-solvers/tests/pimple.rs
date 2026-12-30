//! The transient PIMPLE solver (OpenFOAM 13's `foamRun` with the
//! `incompressibleFluid` module, and `pimpleFoam`): against the engine's
//! PISO solver, which is checked against OpenFOAM's `icoFoam`, and against
//! the closed-form decay of homogeneous k-ε turbulence.

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::RawPatch;
use vortia_mesh::blocks::structured_box_raw;
use vortia_solvers::{Case, pimple, simple};

mod common;

use common::{HEADER, cavity_mesh_and_fields, write};

/// OpenFOAM 13's cavity: `foamRun` with the `incompressibleFluid` module,
/// `physicalProperties`, laminar `momentumTransport`, a `PIMPLE` dictionary
/// of one outer corrector and `UFinal` / `pFinal` solvers.
fn pimple_cavity(dir: &Path, cells: usize, end: &str, dt: &str) {
    cavity_mesh_and_fields(dir, cells);
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}solver incompressibleFluid; startFrom startTime; startTime 0; \
             stopAt endTime; endTime {end}; deltaT {dt}; writeControl timeStep; \
             writeInterval 200; writeFormat ascii; writePrecision 17; timePrecision 6;"
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default Euler; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) Gauss linear; \
             div(nuEff*dev2(T(grad(U)))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear orthogonal; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default orthogonal; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               p {{ solver PCG; preconditioner DIC; tolerance 1e-10; relTol 0; }} \
               pFinal {{ $p; relTol 0; }} \
               \"(U)\" {{ solver smoothSolver; smoother symGaussSeidel; tolerance 1e-12; relTol 0; }} \
               \"(U)Final\" {{ $U; relTol 0; }} \
             }} \
             PIMPLE {{ nOuterCorrectors 1; nCorrectors 2; nNonOrthogonalCorrectors 0; \
               pRefCell 0; pRefValue 0; momentumPredictor yes; }}"
        ),
    );
    write(
        &dir.join("constant/physicalProperties"),
        &format!("{HEADER}viscosityModel constant; nu 0.01 [m^2/s];"),
    );
    write(
        &dir.join("constant/momentumTransport"),
        &format!("{HEADER}simulationType laminar; laminar {{ model Stokes; }}"),
    );
}

/// The steady cavity for SIMPLE, tightly converged: what the time-marching
/// PIMPLE run must settle to.
fn simple_cavity(dir: &Path, cells: usize) {
    cavity_mesh_and_fields(dir, cells);
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application simpleFoam; startFrom startTime; startTime 0; stopAt endTime; \
             endTime 3000; deltaT 1; writeControl timeStep; writeInterval 3000; \
             writeFormat ascii; writePrecision 17; timePrecision 6;"
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default steadyState; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) Gauss linear; \
             div(nuEff*dev2(T(grad(U)))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear orthogonal; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default orthogonal; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               p {{ solver PCG; preconditioner DIC; tolerance 1e-12; relTol 0; }} \
               U {{ solver smoothSolver; smoother symGaussSeidel; tolerance 1e-13; relTol 0; }} \
             }} \
             SIMPLE {{ nNonOrthogonalCorrectors 0; pRefCell 0; pRefValue 0; \
               residualControl {{ p 1e-11; U 1e-11; }} }} \
             relaxationFactors {{ fields {{ p 0.3; }} equations {{ U 0.7; }} }}"
        ),
    );
    write(
        &dir.join("constant/transportProperties"),
        &format!("{HEADER}transportModel Newtonian; nu 0.01;"),
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}simulationType laminar;"),
    );
}

fn fields_at(dir: &Path, time: &str, n: usize) -> (Vec<Vec3>, Vec<f64>) {
    let end = dir.join(time);
    let u = VectorField::read(end.join("U")).unwrap();
    let p = ScalarField::read(end.join("p")).unwrap();
    (
        u.internal.expand(n).unwrap().to_vec(),
        p.internal.expand(n).unwrap().to_vec(),
    )
}

/// Marched in time, the laminar PIMPLE cavity settles to the steady state
/// SIMPLE finds (which is checked against OpenFOAM's `simpleFoam`): same
/// discretisation of the momentum and pressure equations, so the fields agree
/// to the residue of the `ddtCorr` flux coupling, which does not shrink with
/// the step: it stays at the lid's corner cells (2 % of the lid speed on 6 to
/// 24 cells, for steps from 0.2 to 0.025).
#[test]
fn laminar_pimple_settles_to_the_simple_solution() {
    let cells = 12;
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    pimple_cavity(a.path(), cells, "10", "0.05");
    simple_cavity(b.path(), cells);
    let steps = pimple::run(&Case::open(a.path()).unwrap(), |_| {}).unwrap();
    simple::run(&Case::open(b.path()).unwrap(), |_| {}).unwrap();
    assert_eq!(steps.len(), 200);

    let n = cells * cells;
    let (ua, pa) = fields_at(a.path(), "10", n);
    let steady = std::fs::read_dir(b.path())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|name| name.parse::<f64>().is_ok_and(|t| t > 0.0))
        .max_by(|x, y| {
            x.parse::<f64>()
                .unwrap()
                .total_cmp(&y.parse::<f64>().unwrap())
        })
        .unwrap();
    let (ub, pb) = fields_at(b.path(), &steady, n);
    let du = ua
        .iter()
        .zip(&ub)
        .map(|(x, y)| (*x - *y).norm())
        .fold(0.0, f64::max);
    let umax = ub.iter().map(|v| v.norm()).fold(0.0, f64::max);
    let dp = pa
        .iter()
        .zip(&pb)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max);
    let pmax = pb.iter().map(|v| v.abs()).fold(0.0, f64::max);
    assert!(umax > 0.1, "the lid drives the cavity: {umax}");
    assert!(du < 0.04 * umax, "velocity differs by {du} of {umax}");
    assert!(dp < 0.08 * pmax, "pressure differs by {dp} of {pmax}");
}

/// Start-up Couette flow: still fluid between a fixed plate and one moving
/// at `U₀`, no pressure gradient (the open ends hold `p = 0`), so
/// `u(y, t) = U₀ y/h + Σ 2U₀/(nπ) (−1)ⁿ sin(nπy/h) exp(−n²π² ν t/h²)`.
fn couette_case(dir: &Path, cells_y: usize, dt: &str, end: &str) {
    let mut raw = structured_box_raw(
        Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 0.1),
        },
        [3, cells_y, 1],
    )
    .unwrap();
    // xMin, xMax, yMin, yMax, zMin, zMax
    let p = raw.patches.clone();
    let part = |name: &str, kind: &str, from: &[RawPatch]| RawPatch {
        name: name.into(),
        kind: kind.into(),
        start_face: from[0].start_face,
        n_faces: from.iter().map(|p| p.n_faces).sum(),
        groups: vec![kind.into()],
        dict: Default::default(),
    };
    raw.patches = vec![
        part("ends", "patch", &p[0..2]),
        part("bottom", "wall", &p[2..3]),
        part("top", "wall", &p[3..4]),
        part("frontAndBack", "empty", &p[4..6]),
    ];
    raw.write_case(dir).unwrap();
    write(
        &dir.join("0/U"),
        "FoamFile { version 2.0; format ascii; class volVectorField; object U; }\n\
         dimensions [velocity]; internalField uniform (0 0 0);\n\
         boundaryField { ends { type zeroGradient; } \
           bottom { type noSlip; } top { type fixedValue; value uniform (1 0 0); } \
           frontAndBack { type empty; } }\n",
    );
    write(
        &dir.join("0/p"),
        "FoamFile { version 2.0; format ascii; class volScalarField; object p; }\n\
         dimensions [kinematicPressure]; internalField uniform 0;\n\
         boundaryField { ends { type fixedValue; value uniform 0; } \
           bottom { type zeroGradient; } top { type zeroGradient; } \
           frontAndBack { type empty; } }\n",
    );
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}solver incompressibleFluid; startFrom startTime; startTime 0; \
             stopAt endTime; endTime {end}; deltaT {dt}; writeControl runTime; \
             writeInterval {end}; writeFormat ascii; writePrecision 17; timePrecision 6;"
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default Euler; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) Gauss linear; \
             div(nuEff*dev2(T(grad(U)))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear orthogonal; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default orthogonal; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               p {{ solver PCG; preconditioner DIC; tolerance 1e-12; relTol 0; }} \
               pFinal {{ $p; }} \
               U {{ solver smoothSolver; smoother symGaussSeidel; tolerance 1e-13; relTol 0; }} \
               UFinal {{ $U; }} \
             }} \
             PIMPLE {{ nOuterCorrectors 1; nCorrectors 2; nNonOrthogonalCorrectors 0; }}"
        ),
    );
    write(
        &dir.join("constant/physicalProperties"),
        &format!("{HEADER}viscosityModel constant; nu 0.1 [m^2/s];"),
    );
    write(
        &dir.join("constant/momentumTransport"),
        &format!("{HEADER}simulationType laminar; laminar {{ model Stokes; }}"),
    );
}

/// The series for `u/U₀` at height `y`, time `t`, viscosity `nu`, gap 1.
fn couette_exact(y: f64, t: f64, nu: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let mut u = y;
    for n in 1..200 {
        let n = n as f64;
        let sign = if (n as i64) % 2 == 0 { 1.0 } else { -1.0 };
        u += 2.0 / (n * pi) * sign * (n * pi * y).sin() * (-n * n * pi * pi * nu * t).exp();
    }
    u
}

/// The velocity profile follows the closed form: second order in space, first
/// in time, so halving the step roughly halves what is left of the error.
#[test]
fn couette_start_up_follows_the_series() {
    let (cells, end) = (40, 0.3);
    let mut worst = Vec::new();
    for dt in ["0.01", "0.005"] {
        let dir = tempfile::tempdir().unwrap();
        couette_case(dir.path(), cells, dt, "0.3");
        pimple::run(&Case::open(dir.path()).unwrap(), |_| {}).unwrap();
        let u = VectorField::read(dir.path().join("0.3/U")).unwrap();
        let u = u.internal.expand(3 * cells).unwrap().to_vec();
        let mut err = 0.0f64;
        for (c, v) in u.iter().enumerate() {
            let y = ((c / 3) as f64 + 0.5) / cells as f64;
            err = err.max((v.x - couette_exact(y, end, 0.1)).abs());
            assert!(v.y.abs() < 1e-9 && v.z == 0.0, "no cross flow: {v:?}");
        }
        worst.push(err);
    }
    assert!(worst[1] < 0.005, "worst error {worst:?}");
    assert!(
        worst[0] > 1.4 * worst[1],
        "converges with the step: {worst:?}"
    );
}

/// A box of still fluid with every face an open `patch` and k and ε
/// uniform: the turbulence only decays, `dk/dt = −ε`, `dε/dt = −C₂ ε²/k`,
/// which has the closed form `k = k₀ (1 + (C₂ − 1) ε₀ t / k₀)^(−1/(C₂−1))`.
fn decay_case(dir: &Path, dt: &str, end: &str) {
    let mut raw = structured_box_raw(
        Aabb {
            min: Vec3::default(),
            max: Vec3::new(1.0, 1.0, 0.1),
        },
        [4, 4, 1],
    )
    .unwrap();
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
        merge("sides", "patch", &p[0..4]),
        merge("frontAndBack", "empty", &p[4..6]),
    ];
    raw.write_case(dir).unwrap();
    let field = |name: &str, class: &str, dims: &str, internal: &str, side: &str| {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class {class}; object {name}; }}\n\
                 dimensions {dims}; internalField uniform {internal};\n\
                 boundaryField {{ sides {{ {side} }} frontAndBack {{ type empty; }} }}\n"
            ),
        );
    };
    field(
        "U",
        "volVectorField",
        "[velocity]",
        "(0 0 0)",
        "type fixedValue; value uniform (0 0 0);",
    );
    field(
        "p",
        "volScalarField",
        "[kinematicPressure]",
        "0",
        "type zeroGradient;",
    );
    field(
        "k",
        "volScalarField",
        "[turbulentKineticEnergy]",
        "1",
        "type zeroGradient;",
    );
    field(
        "epsilon",
        "volScalarField",
        "[turbulentEpsilon]",
        "2",
        "type zeroGradient;",
    );
    field(
        "nut",
        "volScalarField",
        "[turbulentViscosity]",
        "0.0",
        "type calculated; value uniform 0;",
    );
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}solver incompressibleFluid; startFrom startTime; startTime 0; \
             stopAt endTime; endTime {end}; deltaT {dt}; writeControl runTime; \
             writeInterval {end}; writeFormat ascii; writePrecision 17; timePrecision 6;"
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default Euler; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) Gauss upwind; div(phi,k) Gauss upwind; \
             div(phi,epsilon) Gauss upwind; div(nuEff*dev2(T(grad(U)))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear corrected; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default corrected; }} \
             wallDist {{ method meshWave; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               p {{ solver PCG; preconditioner DIC; tolerance 1e-12; relTol 0; }} \
               pFinal {{ $p; }} \
               \"(U|k|epsilon)\" {{ solver smoothSolver; smoother symGaussSeidel; \
                 tolerance 1e-14; relTol 0; }} \
               \"(U|k|epsilon)Final\" {{ $U; }} \
             }} \
             PIMPLE {{ nOuterCorrectors 1; nCorrectors 2; nNonOrthogonalCorrectors 0; \
               pRefCell 0; pRefValue 0; }}"
        ),
    );
    write(
        &dir.join("constant/physicalProperties"),
        &format!("{HEADER}viscosityModel constant; nu 1e-05 [m^2/s];"),
    );
    write(
        &dir.join("constant/momentumTransport"),
        &format!(
            "{HEADER}simulationType RAS; RAS {{ model kEpsilon; turbulence on; printCoeffs on; }}"
        ),
    );
}

/// k and ε of the decay at `t`, for C₂ = 1.92.
fn exact_decay(k0: f64, e0: f64, t: f64) -> (f64, f64) {
    let c2 = 1.92;
    let g = 1.0 + (c2 - 1.0) * e0 * t / k0;
    (
        k0 * g.powf(-1.0 / (c2 - 1.0)),
        e0 * g.powf(-c2 / (c2 - 1.0)),
    )
}

/// Implicit Euler is first order: halving the step halves the error against
/// the closed form, and the finest step is within a percent of it.
#[test]
fn kepsilon_decay_follows_the_closed_form() {
    let end = 0.5;
    let (k_exact, e_exact) = exact_decay(1.0, 2.0, end);
    let mut errors = Vec::new();
    for dt in ["0.01", "0.005"] {
        let dir = tempfile::tempdir().unwrap();
        decay_case(dir.path(), dt, &end.to_string());
        pimple::run(&Case::open(dir.path()).unwrap(), |_| {}).unwrap();
        let read = |name: &str| {
            let f = ScalarField::read(dir.path().join("0.5").join(name)).unwrap();
            f.internal.expand(16).unwrap().to_vec()
        };
        let (k, e) = (read("k"), read("epsilon"));
        // Homogeneous: every cell has the same value.
        assert!(k.iter().all(|&x| (x - k[0]).abs() < 1e-9 * k[0]));
        assert!(e.iter().all(|&x| (x - e[0]).abs() < 1e-9 * e[0]));
        errors.push((
            (k[0] - k_exact).abs() / k_exact,
            (e[0] - e_exact).abs() / e_exact,
        ));
    }
    let (coarse, fine) = (errors[0], errors[1]);
    assert!(fine.0 < 0.02 && fine.1 < 0.02, "errors {fine:?}");
    assert!(
        coarse.0 / fine.0 > 1.7 && coarse.0 / fine.0 < 2.3,
        "k converges at first order: {coarse:?} then {fine:?}"
    );
}

/// The same decay for k-ω SST away from walls: `ω = ω₀ / g`,
/// `k = k₀ g^(−β*/β₂)` with `g = 1 + β₂ ω₀ t`, β₂ = 0.0828 and β* = 0.09.
fn sst_decay_case(dir: &Path, dt: &str, end: &str) {
    decay_case(dir, dt, end);
    let edit = |file: &str, from: &str, to: &str| {
        let path = dir.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{from}");
        std::fs::write(path, text.replace(from, to)).unwrap();
    };
    let omega = dir.join("0/omega");
    std::fs::rename(dir.join("0/epsilon"), &omega).unwrap();
    edit("0/omega", "epsilon; }", "omega; }");
    edit("0/omega", "[turbulentEpsilon]", "[0 0 -1 0 0 0 0]");
    edit("0/omega", "uniform 2", "uniform 20");
    edit("system/fvSchemes", "div(phi,epsilon)", "div(phi,omega)");
    edit("system/fvSolution", "epsilon", "omega");
    edit("constant/momentumTransport", "kEpsilon", "kOmegaSST");
}

/// With `backward` and the model solved in every pass, the turbulence is
/// second order in time too: halving the step cuts the error by four.
#[test]
fn turbulence_decays_at_second_order_with_backward() {
    let errors = |sst: bool, dt: &str| {
        let dir = tempfile::tempdir().unwrap();
        let case = if sst { sst_decay_case } else { decay_case };
        case(dir.path(), dt, "0.5");
        for (file, from, to) in [
            ("system/fvSchemes", "default Euler", "default backward"),
            (
                "system/fvSolution",
                "nOuterCorrectors 1;",
                "nOuterCorrectors 6; turbOnFinalIterOnly no;",
            ),
        ] {
            let path = dir.path().join(file);
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(path, text.replace(from, to)).unwrap();
        }
        pimple::run(&Case::open(dir.path()).unwrap(), |_| {}).unwrap();
        let read = |name: &str| {
            let f = ScalarField::read(dir.path().join("0.5").join(name)).unwrap();
            f.internal.expand(16).unwrap()[0]
        };
        let (exact, second) = if sst {
            let g: f64 = 1.0 + 0.0828 * 20.0 * 0.5;
            ((g.powf(-0.09 / 0.0828), 20.0 / g), "omega")
        } else {
            (exact_decay(1.0, 2.0, 0.5), "epsilon")
        };
        [
            (read("k") - exact.0).abs() / exact.0,
            (read(second) - exact.1).abs() / exact.1,
        ]
    };
    for sst in [false, true] {
        let (coarse, fine) = (errors(sst, "0.01"), errors(sst, "0.005"));
        for (c, f) in coarse.iter().zip(&fine) {
            let order = (c / f).log2();
            assert!(
                *f < 1e-3 && (1.7..2.4).contains(&order),
                "SST {sst}: order {order:.2}, {coarse:?} then {fine:?}"
            );
        }
    }
}

#[test]
fn unsupported_setups_are_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    pimple_cavity(dir.path(), 4, "0.01", "0.005");
    let fvs = dir.path().join("system/fvSolution");
    let text = std::fs::read_to_string(&fvs).unwrap();
    std::fs::write(
        &fvs,
        text.replace("nOuterCorrectors 1", "nOuterCorrectors 0"),
    )
    .unwrap();
    let err = pimple::run(&Case::open(dir.path()).unwrap(), |_| {}).unwrap_err();
    assert!(err.to_string().contains("nOuterCorrectors 0"), "{err}");
}

#[test]
fn a_non_constant_viscosity_model_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    pimple_cavity(dir.path(), 4, "0.01", "0.005");
    let props = dir.path().join("constant/physicalProperties");
    std::fs::write(
        &props,
        format!("{HEADER}viscosityModel Casson; nu 0.01 [m^2/s];"),
    )
    .unwrap();
    let err = pimple::run(&Case::open(dir.path()).unwrap(), |_| {}).unwrap_err();
    assert!(err.to_string().contains("viscosityModel 'Casson'"), "{err}");
}

/// GAMG changes how the pressure system is solved, not the system: with the
/// same tolerances the run lands on the PCG run's fields.
#[test]
fn gamg_for_pressure_gives_the_pcg_solution() {
    let run = |solver: &str| {
        let dir = tempfile::tempdir().unwrap();
        couette_case(dir.path(), 10, "0.01", "0.1");
        let fvs = dir.path().join("system/fvSolution");
        let text = std::fs::read_to_string(&fvs).unwrap();
        std::fs::write(
            &fvs,
            text.replace("solver PCG; preconditioner DIC;", solver),
        )
        .unwrap();
        pimple::run(&Case::open(dir.path()).unwrap(), |_| {}).unwrap();
        let u = VectorField::read(dir.path().join("0.1/U")).unwrap();
        u.internal.expand(30).unwrap().to_vec()
    };
    let pcg = run("solver PCG; preconditioner DIC;");
    let gamg = run("solver GAMG; smoother DICGaussSeidel;");
    assert!(pcg.iter().zip(&gamg).all(|(a, b)| (*a - *b).norm() < 1e-9));
}
