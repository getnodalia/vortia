//! The engine's SIMPLE solver against OpenFOAM's `simpleFoam` (laminar) on
//! the lid-driven cavity run to steady state.
//!
//! The mesh is the engine's own box, written to disk so OpenFOAM v1912 ran on
//! the identical mesh. The reference numbers come from that run
//! (`writePrecision 17`).

// The reference numbers are copied as OpenFOAM printed them.
#![allow(clippy::excessive_precision)]

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_mesh::blocks::structured_box_raw;
use vortia_solvers::{Case, simple};

mod common;

use common::{HEADER, cavity_mesh_and_fields, write};

/// How a run of the cavity is set up.
struct Setup {
    cells: usize,
    end: &'static str,
    div: &'static str,
    laplacian: &'static str,
    u_solver: &'static str,
    simple: &'static str,
    relax: &'static str,
}

/// The cavity run to steady state, as the tutorial's settings would for
/// simpleFoam: bounded upwind, U relaxed by 0.7 and p by 0.3.
const STEADY: Setup = Setup {
    cells: 20,
    end: "2000",
    div: "bounded Gauss upwind",
    laplacian: "Gauss linear orthogonal",
    u_solver: "solver smoothSolver; smoother symGaussSeidel; tolerance 1e-05; relTol 0.1;",
    simple: "nNonOrthogonalCorrectors 0; pRefCell 0; pRefValue 0; \
             residualControl { p 1e-5; U 1e-5; }",
    relax: "fields { p 0.3; } equations { U 0.7; }",
};

/// The rest: linear convection, PBiCGStab for U, the old flat relaxation
/// form, a non-orthogonal corrector, the reference elsewhere, no residual
/// control and no momentum predictor.
const VARIANT: Setup = Setup {
    cells: 16,
    end: "60",
    div: "Gauss linear",
    laplacian: "Gauss linear uncorrected",
    u_solver: "solver PBiCGStab; preconditioner DILU; tolerance 1e-08; relTol 0.01;",
    simple: "nNonOrthogonalCorrectors 1; pRefCell 37; pRefValue 2.5; momentumPredictor no;",
    relax: "p 0.2; U 0.6;",
};

/// The classic cavity: 0.1 m square, lid at 1 m/s, ν = 0.01, Re = 10.
fn cavity(dir: &Path, s: &Setup) {
    let Setup {
        cells,
        end,
        div,
        laplacian,
        u_solver,
        simple,
        relax,
    } = *s;
    cavity_mesh_and_fields(dir, cells);

    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application simpleFoam; startFrom startTime; startTime 0; stopAt endTime; \
             endTime {end}; deltaT 1; writeControl timeStep; writeInterval 20; \
             writeFormat ascii; writePrecision 17; timePrecision 6;"
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default steadyState; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) {div}; \
             div((nuEff*dev2(T(grad(U))))) Gauss linear; }} \
             laplacianSchemes {{ default {laplacian}; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default orthogonal; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               p {{ solver PCG; preconditioner DIC; tolerance 1e-06; relTol 0.05; }} \
               U {{ {u_solver} }} \
             }} \
             SIMPLE {{ {simple} }} relaxationFactors {{ {relax} }}"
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

/// Writes the case for OpenFOAM:
/// `VORTIA_CAVITY=dir cargo test --test simple write_steady_cavity_for_openfoam -- --ignored`.
#[test]
#[ignore]
fn write_steady_cavity_for_openfoam() {
    let dir = std::env::var("VORTIA_CAVITY").unwrap();
    let setup = if std::env::var("VORTIA_VARIANT").is_ok() {
        &VARIANT
    } else {
        &STEADY
    };
    cavity(Path::new(&dir), setup);
}

struct Reference {
    first_steps: [usize; 8],
    totals: [(&'static str, usize); 3],
    iterations: usize,
    end: &'static str,
    /// (cell, U, p) at the end.
    cells: [(usize, [f64; 2], f64); 3],
    face_100_flux: f64,
}

fn check(setup: &Setup, r: &Reference) {
    let dir = tempfile::tempdir().unwrap();
    cavity(dir.path(), setup);
    let case = Case::open(dir.path()).unwrap();
    let steps = simple::run(&case, |_| {}).unwrap();
    assert_eq!(steps.len(), r.iterations);
    assert!(steps.last().unwrap().written);

    let counts: Vec<usize> = steps
        .iter()
        .flat_map(|s| s.solves.iter().map(|(_, p)| p.iterations))
        .collect();
    assert_eq!(counts[..8], r.first_steps);
    for (field, total) in r.totals {
        let sum: usize = steps
            .iter()
            .flat_map(|s| &s.solves)
            .filter(|(f, _)| f == field)
            .map(|(_, p)| p.iterations)
            .sum();
        assert_eq!(sum, total, "iterations solving {field}");
    }

    let end = dir.path().join(r.end);
    let n = setup.cells * setup.cells;
    let u = VectorField::read(end.join("U")).unwrap();
    let p = ScalarField::read(end.join("p")).unwrap();
    let u = u.internal.expand(n).unwrap();
    let p = p.internal.expand(n).unwrap();
    let close = |a: f64, b: f64, scale: f64| (a - b).abs() <= 1e-12 * scale;
    for (c, [ux, uy], pc) in r.cells {
        assert!(
            close(u[c].x, ux, 1.0) && close(u[c].y, uy, 1.0),
            "U in cell {c}: {:?}",
            u[c]
        );
        assert_eq!(u[c].z, 0.0);
        assert!(close(p[c], pc, 10.0), "p in cell {c}: {}", p[c]);
    }
    let phi = ScalarField::read(end.join("phi"))
        .unwrap()
        .internal
        .expand(2 * setup.cells * (setup.cells - 1))
        .unwrap()[100];
    assert!(close(phi, r.face_100_flux, 1e-4), "phi on face 100: {phi}");
}

/// Run to steady state: OpenFOAM v1912 stops after 114 iterations on its
/// residual control, and so does the engine, with every one of the 456
/// solves taking the same number of iterations.
#[test]
fn simplefoam_cavity_matches_openfoam() {
    check(
        &STEADY,
        &Reference {
            first_steps: [2, 1, 12, 2, 2, 12, 2, 2],
            totals: [("Ux", 191), ("Uy", 201), ("p", 1220)],
            iterations: 114,
            end: "114",
            cells: [
                (
                    0,
                    [0.00020254601960356428, -0.00020124103614676365],
                    -6.1930198392809097e-07,
                ),
                (
                    210,
                    [-0.20046154247900191, -0.015295994159358981],
                    0.01695287558876158,
                ),
                (
                    399,
                    [0.26124327280784976, -0.13075799605589533],
                    5.1906595977072945,
                ),
            ],
            face_100_flux: -3.2115315425639409e-06,
        },
    );
}

#[test]
fn simplefoam_variant_matches_openfoam() {
    check(
        &VARIANT,
        &Reference {
            first_steps: [14, 6, 15, 6, 16, 6, 15, 6],
            totals: [("Ux", 0), ("Uy", 0), ("p", 1282)],
            iterations: 60,
            end: "60",
            cells: [
                (
                    0,
                    [0.00016511618505008472, -0.00016296839441688282],
                    2.4906584222562991,
                ),
                (
                    137,
                    [-0.18987783423113935, -0.065134585211405832],
                    2.5645281724125399,
                ),
                (
                    255,
                    [0.25945551650052451, -0.13476422007071043],
                    6.6386885801666624,
                ),
            ],
            face_100_flux: 2.6111262702527433e-06,
        },
    );
}

/// What the engine cannot do yet is refused by name, not run differently.
#[test]
fn unsupported_settings_are_refused() {
    let refuse = |file: &str, from: &str, to: &str, says: &str| {
        let dir = tempfile::tempdir().unwrap();
        cavity(dir.path(), &STEADY);
        let path = dir.path().join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{from}");
        std::fs::write(&path, text.replace(from, to)).unwrap();
        let err = Case::open(dir.path())
            .and_then(|case| simple::run(&case, |_| {}))
            .unwrap_err()
            .to_string();
        assert!(err.contains(says), "{err}");
    };
    refuse(
        "constant/turbulenceProperties",
        "laminar",
        "LES",
        "simulationType 'LES'",
    );
    refuse(
        "constant/transportProperties",
        "Newtonian",
        "CrossPowerLaw",
        "CrossPowerLaw",
    );
    refuse(
        "system/fvSchemes",
        "default steadyState",
        "default Euler",
        "steadyState",
    );
    refuse(
        "system/fvSchemes",
        "div((nuEff*dev2(T(grad(U))))) Gauss linear",
        "div((nuEff*dev2(T(grad(U))))) Gauss upwind",
        "viscous stress",
    );
    refuse(
        "system/fvSchemes",
        "Gauss linear orthogonal",
        "Gauss linear faceCorrected",
        "faceCorrected",
    );
    refuse(
        "constant/turbulenceProperties",
        "simulationType laminar;",
        "simulationType laminar; laminar { laminarModel Maxwell; }",
        "Maxwell",
    );
    refuse(
        "system/fvSchemes",
        "interpolationSchemes { default linear; }",
        "interpolationSchemes { default linear; interpolate((1|A(U))) midPoint; }",
        "midPoint",
    );
    refuse(
        "system/fvSchemes",
        "interpolationSchemes { default linear; }",
        "interpolationSchemes { default linear (upwind); }",
        "linear (…)",
    );
    refuse(
        "0/U",
        "fixedWalls { type noSlip; }",
        "fixedWalls { type noSlip; }\n#include \"inlet\"\n",
        "#include",
    );
    refuse(
        "0/p",
        "class volScalarField",
        "class surfaceScalarField",
        "not a cell field",
    );
    for (file, says) in [
        ("constant/MRFProperties", "MRFProperties"),
        ("system/fvOptions", "fvOptions"),
        ("constant/fvOptions", "fvOptions"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        cavity(dir.path(), &STEADY);
        let path = dir.path().join(file);
        let zone = "zone1 { cellZone all; active yes; }";
        write(&path, &format!("{HEADER}{zone}"));
        let run = || Case::open(dir.path()).and_then(|case| simple::run(&case, |_| {}));
        let err = run().unwrap_err().to_string();
        assert!(err.contains(says), "{err}");
        // An entry switched off changes nothing, so it runs, however the
        // switch is spelled.
        for off in ["no", "f", "0"] {
            write(&path, &format!("{HEADER}{}", zone.replace("yes", off)));
            assert!(run().is_ok(), "{file} active {off}");
        }
    }
}

/// `residualControl` applies the first entry that matches a field, as
/// OpenFOAM does: a tight `U` ahead of a loose catch-all keeps iterating.
#[test]
fn the_first_matching_residual_control_applies() {
    let iterations = |control: &str| {
        let dir = tempfile::tempdir().unwrap();
        cavity(dir.path(), &STEADY);
        let path = dir.path().join("system/fvSolution");
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.replace("residualControl", &format!("residualControl {control} old"));
        std::fs::write(&path, text).unwrap();
        let case = Case::open(dir.path()).unwrap();
        simple::run(&case, |_| {}).unwrap().len()
    };
    let loose = iterations("{ \".*\" 1e-1; }");
    let tight_first = iterations("{ U 1e-6; \".*\" 1e-1; }");
    assert!(tight_first > loose, "{tight_first} vs {loose}");
}

/// The final U and p of a run of `setup`.
fn end_fields(setup: &Setup) -> (Vec<vortia_core::Vec3>, Vec<f64>, usize) {
    end_fields_with(setup, "tolerance 1e-06; relTol 0.05;")
}

/// The same with other tolerances for the pressure.
fn end_fields_with(setup: &Setup, p_solver: &str) -> (Vec<vortia_core::Vec3>, Vec<f64>, usize) {
    leaning_end_fields(setup, p_solver, 0.0)
}

/// The same with the cavity leaning: every point moved along x by `lean` times its height.
fn leaning_end_fields(
    setup: &Setup,
    p_solver: &str,
    lean: f64,
) -> (Vec<vortia_core::Vec3>, Vec<f64>, usize) {
    let dir = tempfile::tempdir().unwrap();
    cavity(dir.path(), setup);
    if lean != 0.0 {
        let path = dir.path().join("constant/polyMesh/points");
        let leaning = |line: &str| -> Option<String> {
            let point = line.trim().strip_prefix('(')?.strip_suffix(')')?;
            let at: Vec<f64> = point.split(' ').filter_map(|w| w.parse().ok()).collect();
            let [x, y, z] = at.try_into().ok()?;
            Some(format!("({} {y} {z})", x + lean * y))
        };
        let text = std::fs::read_to_string(&path).unwrap();
        let moved: Vec<String> = text
            .lines()
            .map(|l| leaning(l).unwrap_or_else(|| l.to_owned()))
            .collect();
        assert!(moved.join("\n") != text.trim_end());
        std::fs::write(&path, moved.join("\n")).unwrap();
    }
    let path = dir.path().join("system/fvSolution");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("tolerance 1e-06; relTol 0.05;", p_solver),
    )
    .unwrap();
    let case = Case::open(dir.path()).unwrap();
    let steps = simple::run(&case, |_| {}).unwrap();
    let end = dir.path().join(&steps.last().unwrap().time);
    let n = setup.cells * setup.cells;
    let u = VectorField::read(end.join("U")).unwrap();
    let p = ScalarField::read(end.join("p")).unwrap();
    (
        u.internal.expand(n).unwrap(),
        p.internal.expand(n).unwrap(),
        steps.len(),
    )
}

/// `Gauss linear corrected` (what the generated turbulent cases ask for)
/// adds an explicit non-orthogonal correction; on the cavity's orthogonal
/// mesh that correction is nothing, so the run is the orthogonal one.
#[test]
fn corrected_laplacians_on_an_orthogonal_mesh_change_nothing() {
    let corrected = Setup {
        laplacian: "Gauss linear corrected",
        ..STEADY
    };
    let (u0, p0, n0) = end_fields(&STEADY);
    let (u1, p1, n1) = end_fields(&corrected);
    assert_eq!(n0, n1);
    for (a, b) in u0.iter().zip(&u1) {
        assert!(
            (a.x - b.x).abs() < 1e-12 && (a.y - b.y).abs() < 1e-12,
            "{a:?} {b:?}"
        );
    }
    for (a, b) in p0.iter().zip(&p1) {
        assert!((a - b).abs() < 1e-11, "{a} {b}");
    }
}

/// `reverseLinear` for `1/A` weighs the two cells of a face the other way round, which on even
/// cells is the same. Any other scheme but `linear` is refused, in the pressure equation and in
/// SIMPLEC's part.
#[test]
fn reverse_linear_changes_nothing_on_even_cells() {
    let reversed = Setup {
        laplacian: "Gauss linear orthogonal; laplacian((1|A(U)),p) Gauss reverseLinear orthogonal",
        ..STEADY
    };
    let (u0, _, n0) = end_fields(&STEADY);
    let (u1, _, n1) = end_fields(&reversed);
    assert_eq!(n0, n1);
    for (a, b) in u0.iter().zip(&u1) {
        assert!((*a - *b).norm() < 1e-12, "{a:?} {b:?}");
    }

    let refused = |setup: &Setup, from: &str, to: &str| {
        let dir = tempfile::tempdir().unwrap();
        cavity(dir.path(), setup);
        let path = dir.path().join("system/fvSchemes");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{from}");
        std::fs::write(&path, text.replace(from, to)).unwrap();
        let case = Case::open(dir.path()).unwrap();
        simple::run(&case, |_| {}).unwrap_err().to_string()
    };
    let e = refused(&reversed, "reverseLinear", "harmonic");
    assert!(e.contains("harmonic"), "{e}");
    let consistent = Setup {
        simple: "consistent yes; pRefCell 0; pRefValue 0;",
        relax: "equations { U 0.7; }",
        ..STEADY
    };
    let part = format!(
        "interpolationSchemes {{ default linear; {} harmonic; }}",
        vortia_solvers::case::SIMPLEC_PART
    );
    let e = refused(
        &consistent,
        "interpolationSchemes { default linear; }",
        &part,
    );
    assert!(e.contains("use linear or reverseLinear"), "{e}");
}

/// `limited k` keeps the non-orthogonal correction under a share of the gradient it corrects: none
/// of it with 0, all of it with 1, and with 0.5 no more than the gradient itself, which still
/// settles on faces that lean by 76 degrees.
#[test]
fn a_limited_laplacian_takes_a_share_of_the_correction() {
    let run = |laplacian: &'static str, lean: f64| {
        let setup = Setup {
            laplacian,
            ..STEADY
        };
        leaning_end_fields(&setup, "tolerance 1e-06; relTol 0.05;", lean)
    };
    let apart = |a: &[vortia_core::Vec3], b: &[vortia_core::Vec3]| {
        let far = |(a, b): (&vortia_core::Vec3, &vortia_core::Vec3)| (*a - *b).norm();
        a.iter().zip(b).map(far).fold(0.0, f64::max)
    };
    let (none, _, _) = run("Gauss linear uncorrected", 0.7);
    let (all, _, _) = run("Gauss linear corrected", 0.7);
    let (zero, _, _) = run("Gauss linear limited corrected 0", 0.7);
    let (one, _, _) = run("Gauss linear limited 1", 0.7);
    assert!(apart(&none, &all) > 1e-3, "{}", apart(&none, &all));
    assert!(apart(&none, &zero) < 1e-12, "{}", apart(&none, &zero));
    assert!(apart(&all, &one) < 1e-6, "{}", apart(&all, &one));

    let (u, p, steps) = run("Gauss linear limited corrected 0.5", 4.0);
    assert!(steps < 2000, "it did not settle");
    assert!(u.iter().all(|v| v.norm() < 1.0), "no faster than the lid");
    assert!(p.iter().all(|v| v.is_finite()));
}

/// `linearUpwind grad(U)` for the momentum: taken, and a different scheme
/// from upwind (its gradient correction moves the result).
#[test]
fn linear_upwind_momentum_runs_and_differs_from_upwind() {
    let lu = Setup {
        div: "bounded Gauss linearUpwind grad(U)",
        ..STEADY
    };
    let (u0, _, _) = end_fields(&STEADY);
    let (u1, p1, _) = end_fields(&lu);
    assert!(u1.iter().all(|v| v.x.is_finite() && v.y.is_finite()));
    assert!(p1.iter().all(|v| v.is_finite()));
    let moved = u0
        .iter()
        .zip(&u1)
        .map(|(a, b)| (a.x - b.x).abs().max((a.y - b.y).abs()))
        .fold(0.0, f64::max);
    assert!(
        moved > 1e-4,
        "linearUpwind gave the upwind result ({moved})"
    );
}

/// SIMPLEC takes another way to the same flow: with the momentum relaxed alike, so that the flux
/// between the cells is made alike, both end on the same numbers, and SIMPLEC gets there sooner
/// once it is relaxed as little as it allows.
#[test]
fn simplec_ends_on_the_flow_of_simple_and_sooner() {
    let settled = |consistent, relax| Setup {
        cells: 16,
        end: "3000",
        simple: match consistent {
            true => "consistent yes; pRefCell 0; pRefValue 0; residualControl { p 1e-9; U 1e-9; }",
            false => "pRefCell 0; pRefValue 0; residualControl { p 1e-9; U 1e-9; }",
        },
        relax,
        ..STEADY
    };
    let fields = |setup: &Setup| end_fields_with(setup, "tolerance 1e-12; relTol 0.01;");
    let (u0, p0, n0) = fields(&settled(false, STEADY.relax));
    let (u1, p1, _) = fields(&settled(true, "equations { U 0.7; }"));
    let (_, _, n2) = fields(&settled(true, "equations { U 0.9; }"));
    for (a, b) in u0.iter().zip(&u1) {
        assert!((*a - *b).norm() < 1e-6, "{a:?} {b:?}");
    }
    let largest = p0.iter().fold(0.0, |m: f64, p| m.max(p.abs()));
    for (a, b) in p0.iter().zip(&p1) {
        assert!((a - b).abs() < 1e-5 * largest, "{a} {b}");
    }
    assert!(2 * n2 < n0, "{n2} iterations against {n0}");
}

/// SIMPLEC with the momentum not relaxed at all divides by nothing: refused, not run.
#[test]
fn simplec_without_relaxation_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup {
        simple: "consistent yes; pRefCell 0; pRefValue 0;",
        relax: "equations { U 1; }",
        ..STEADY
    };
    cavity(dir.path(), &setup);
    let err = simple::run(&Case::open(dir.path()).unwrap(), |_| {})
        .unwrap_err()
        .to_string();
    assert!(err.contains("SIMPLEC"), "{err}");
}

/// A straight duct whose sides hold nothing back, 0.1 m long, its flow made by the total pressure
/// `p0` at one end and the pressure 0 at the other. `settings` go in the `totalPressure`.
fn driven_duct(dir: &Path, p0: f64, settings: &str) {
    cavity(
        dir,
        &Setup {
            end: "1000",
            ..STEADY
        },
    );
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(0.1, 0.02, 0.01),
    };
    let mut raw = structured_box_raw(bounds, [10, 4, 1]).unwrap();
    let names = ["inlet", "outlet", "low", "high", "back", "front"];
    for (i, (patch, name)) in raw.patches.iter_mut().zip(names).enumerate() {
        patch.name = name.into();
        patch.groups = vec![];
        patch.kind = ["patch", "symmetryPlane", "empty"][i / 2].into();
    }
    raw.write_case(dir).unwrap();
    let sides = "\"(low|high)\" { type symmetryPlane; } \"(back|front)\" { type empty; }";
    write(
        &dir.join("0/U"),
        &format!(
            "FoamFile {{ version 2.0; format ascii; class volVectorField; object U; }} dimensions [0 1 -1 0 0 0 0]; internalField uniform (0.1 0 0); boundaryField {{ \
             inlet {{ type pressureInletVelocity; value uniform (0.1 0 0); }} \
             outlet {{ type pressureInletOutletVelocity; value uniform (0 0 0); }} {sides} }}"
        ),
    );
    write(
        &dir.join("0/p"),
        &format!(
            "FoamFile {{ version 2.0; format ascii; class volScalarField; object p; }} dimensions [0 2 -2 0 0 0 0]; internalField uniform 0; boundaryField {{ \
             inlet {{ type totalPressure; p0 uniform {p0}; {settings} value uniform {p0}; }} \
             outlet {{ type fixedValue; value uniform 0; }} {sides} }}"
        ),
    );
}

/// With nothing to lose on the way, all the total pressure becomes speed.
#[test]
fn a_total_pressure_drives_the_flow_bernoulli_gives() {
    let dir = tempfile::tempdir().unwrap();
    driven_duct(dir.path(), 2.0, "");
    let case = Case::open(dir.path()).unwrap();
    // The residual of a uniform flow is that of its rounding, and never small: it takes them all.
    let steps = simple::run(&case, |_| {}).unwrap();
    let time = dir.path().join(steps.last().unwrap().time.to_string());
    let u = VectorField::read(time.join("U")).unwrap();
    for v in u.internal.expand(40).unwrap() {
        assert!((v - Vec3::new(2.0, 0.0, 0.0)).norm() < 1.0e-3, "{v:?}");
    }
    // What a reader finds on the patches is what was solved.
    let on = |file: &str, patch: &str| {
        let text = std::fs::read_to_string(time.join(file)).unwrap();
        let block = text.split(patch).nth(1).unwrap().split('}').next().unwrap();
        let list = block.split("value").last().unwrap();
        list.split(|c: char| !(c.is_ascii_digit() || ".e-+".contains(c)))
            .filter_map(|w| w.parse::<f64>().ok())
            .collect::<Vec<f64>>()
    };
    let p = on("p", "inlet");
    assert!(p.iter().any(|p| p.abs() < 2.0e-3), "{p:?}");
    assert!(!p.contains(&2.0), "{p:?}");
    for patch in ["inlet", "outlet"] {
        let u = on("U", patch);
        assert!(u.iter().any(|u| (u - 2.0).abs() < 1.0e-3), "{patch}: {u:?}");
    }

    driven_duct(dir.path(), 2.0, "psi thermo:psi; gamma 1.4;");
    let err = Case::open(dir.path())
        .and_then(|case| simple::run(&case, |_| {}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("psi"), "{err}");
}
