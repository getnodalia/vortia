// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a run records as it goes, against the fields it writes: the forces
//! are those `vortia-post` reads from the same time, the probes are the
//! cells' values and the averages are the averages of every step.

use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::{Field, FieldValue, ScalarField, SymmTensorField, VectorField};
use vortia_post::ForceReference;
use vortia_solvers::{Case, ico, pimple, simple};

mod common;

use common::{HEADER, cavity_mesh_and_fields, write};

const CELLS: usize = 8;

/// A cavity starting from rest, with `functions` recording.
fn cavity(dir: &Path, application: &str, functions: &str) {
    cavity_mesh_and_fields(dir, CELLS);
    write(
        &dir.join("constant/transportProperties"),
        &format!("{HEADER}transportModel Newtonian; nu 0.01;"),
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}simulationType laminar;"),
    );
    let ddt = if application == "simpleFoam" {
        "steadyState"
    } else {
        "backward"
    };
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default {ddt}; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) Gauss linear; \
             div((nuEff*dev2(T(grad(U))))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear orthogonal; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default orthogonal; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \
               p {{ solver PCG; preconditioner DIC; tolerance 1e-10; relTol 0; }} pFinal {{ $p; }} \
               U {{ solver smoothSolver; smoother symGaussSeidel; tolerance 1e-10; relTol 0; }} \
               UFinal {{ $U; }} }} \
             PISO {{ nCorrectors 2; pRefCell 0; pRefValue 0; }} \
             PIMPLE {{ nCorrectors 2; pRefCell 0; pRefValue 0; }} \
             SIMPLE {{ pRefCell 0; pRefValue 0; }} \
             relaxationFactors {{ equations {{ U 0.7; }} fields {{ p 0.3; }} }}"
        ),
    );
    control(dir, application, "startTime", 6, functions);
}

const DT: f64 = 0.005;

/// Every step is written, `steps` of them from the start of time.
fn control(dir: &Path, application: &str, from: &str, steps: usize, functions: &str) {
    let dt = if application == "simpleFoam" { 1.0 } else { DT };
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application {application}; startFrom {from}; startTime 0; stopAt endTime; \
             endTime {}; deltaT {dt}; writeControl timeStep; writeInterval 1; \
             writeFormat ascii; writePrecision 17; timePrecision 8; functions {{ {functions} }}",
            steps as f64 * dt
        ),
    );
}

/// The rows of a record, without its header.
fn rows(dir: &Path, file: &str) -> Vec<Vec<f64>> {
    std::fs::read_to_string(dir.join("postProcessing").join(file))
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            l.replace(['(', ')'], " ")
                .split_whitespace()
                .map(|w| w.parse().unwrap())
                .collect()
        })
        .collect()
}

fn close(a: f64, b: f64, scale: f64) {
    assert!((a - b).abs() <= 1e-12 * scale, "{a} against {b}");
}

fn values<T: FieldValue>(dir: &Path, time: &str, name: &str) -> Vec<T> {
    Field::<T>::read(dir.join(time).join(name))
        .unwrap()
        .internal
        .expand(CELLS * CELLS)
        .unwrap()
}

const FORCES: &str = "\
    walls { type forces; patches (movingWall \"fixed.*\"); rhoInf 2; CofR (0.05 0.05 0); } \
    lid { type forceCoeffs; patches (movingWall); rhoInf 2; magUInf 0.5; lRef 0.1; Aref 0.001; \
          dragDir (1 0 0); liftDir (0 1 0); pitchAxis (0 0 1); CofR (0.05 0.05 0); } \
    unknown { type pressureCoefficients; } \
    off { type forces; enabled no; }";

#[test]
fn forces_are_those_of_the_written_fields() {
    for application in ["icoFoam", "pimpleFoam", "simpleFoam"] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        cavity(dir, application, FORCES);
        if application == "pimpleFoam" {
            // The name OpenFOAM 13 gives the file.
            std::fs::rename(
                dir.join("constant/transportProperties"),
                dir.join("constant/physicalProperties"),
            )
            .unwrap();
        }
        let case = Case::open(dir).unwrap();
        let mut log = String::new();
        let sink = |l: &str| log.push_str(l);
        match application {
            "icoFoam" => ico::run(&case, sink).map(|_| ()),
            "pimpleFoam" => pimple::run(&case, sink).map(|_| ()),
            _ => simple::run(&case, sink).map(|_| ()),
        }
        .unwrap();
        // Left out aloud, not in silence.
        assert!(log.contains("functions unknown"), "{log}");

        let post = vortia_post::Case::open(dir).unwrap();
        let reference = ForceReference {
            density: Some(2.0),
            speed: 0.5,
            area: 0.001,
            length: 0.1,
            centre: Vec3::new(0.05, 0.05, 0.0),
            ..ForceReference::default()
        };
        let (coefficients, forces, moments) = (
            rows(dir, "lid/0/coefficient.dat"),
            rows(dir, "walls/0/force.dat"),
            rows(dir, "walls/0/moment.dat"),
        );
        assert_eq!(coefficients.len(), 6);
        assert_eq!(forces.len(), 6);
        for ((c, f), m) in coefficients.iter().zip(&forces).zip(&moments) {
            let time = format!("{}", c[0]);
            let lid = post
                .forces(&time, &["movingWall".to_owned()], &reference)
                .unwrap();
            let metric = |key: &str| lid.metrics().iter().find(|m| m.key == key).unwrap().value;
            close(c[1], metric("cd"), 10.0);
            close(c[3], metric("cl"), 10.0);
            close(c[4], metric("cm"), 10.0);

            let walls = ["movingWall", "fixedWalls"].map(str::to_owned);
            let all = post.forces(&time, &walls, &reference).unwrap();
            for (got, want) in [
                (&f[1..4], all.total()),
                (&f[4..7], all.pressure),
                (&f[7..10], all.viscous),
                (&m[1..4], all.pressure_moment + all.viscous_moment),
            ] {
                for (got, want) in got.iter().zip([want.x, want.y, want.z]) {
                    close(*got, want, 1e-2);
                }
            }
            // The lid is dragged, whatever the solver.
            assert!(c[1].abs() > 0.1);
        }
    }
}

const PROBES: &str = "\
    points { type probes; probeLocations ((0.001 0.001 0.005) (0.095 0.095 0.005) (1 1 1)); \
             fields (p U); writeControl runTime; writeInterval 0.01; timeStart 0.015; }";

#[test]
fn probes_hold_the_values_of_their_cells() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    cavity(dir, "pimpleFoam", PROBES);
    pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
    let (p, u) = (rows(dir, "points/0/p"), rows(dir, "points/0/U"));
    // From 0.015, and then each time a multiple of 0.01 is passed.
    let times: Vec<f64> = p.iter().map(|r| r[0]).collect();
    assert_eq!(times.len(), 3, "{times:?}");
    for (t, want) in times.iter().zip([0.015, 0.02, 0.03]) {
        close(*t, want, 1.0);
    }
    for (p, u) in p.iter().zip(&u) {
        let time = format!("{}", (p[0] * 1e6).round() / 1e6);
        let ps: Vec<f64> = values(dir, &time, "p");
        let us: Vec<Vec3> = values(dir, &time, "U");
        let last = CELLS * CELLS - 1;
        close(p[1], ps[0], 1.0);
        close(p[2], ps[last], 1.0);
        close(u[1], us[0].x, 1.0);
        close(u[5], us[last].y, 1.0);
        // OpenFOAM's mark for a point outside.
        assert_eq!(p[3], -1e300);
    }
}

const AVERAGES: &str = "\
    means { type fieldAverage; timeStart 0.01; fields ( \
        U { mean on; prime2Mean on; base time; } p { mean on; prime2Mean on; base time; } ); }";

fn average_of(dir: &Path, times: &[&str]) -> (Vec<Vec3>, Vec<f64>, Vec<[f64; 6]>) {
    let n = times.len() as f64;
    let us: Vec<Vec<Vec3>> = times.iter().map(|t| values(dir, t, "U")).collect();
    let ps: Vec<Vec<f64>> = times.iter().map(|t| values(dir, t, "p")).collect();
    let cells = CELLS * CELLS;
    let mean_u: Vec<Vec3> = (0..cells)
        .map(|c| us.iter().fold(Vec3::default(), |s, u| s + u[c]) / n)
        .collect();
    let mean_p = (0..cells)
        .map(|c| ps.iter().map(|p| p[c]).sum::<f64>() / n)
        .collect();
    let stress = (0..cells)
        .map(|c| {
            let mut s = [0.0; 6];
            for u in &us {
                let d = u[c] - mean_u[c];
                for (s, v) in s.iter_mut().zip([
                    d.x * d.x,
                    d.x * d.y,
                    d.x * d.z,
                    d.y * d.y,
                    d.y * d.z,
                    d.z * d.z,
                ]) {
                    *s += v / n;
                }
            }
            s
        })
        .collect();
    (mean_u, mean_p, stress)
}

#[test]
fn averages_are_those_of_every_step_also_across_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    cavity(dir, "pimpleFoam", AVERAGES);
    // Four steps, then two more from what they left.
    control(dir, "pimpleFoam", "startTime", 4, AVERAGES);
    pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
    control(dir, "pimpleFoam", "latestTime", 6, AVERAGES);
    pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();

    let (u, p, stress) = average_of(dir, &["0.01", "0.015", "0.02", "0.025", "0.03"]);
    let mean = VectorField::read(dir.join("0.03/UMean")).unwrap();
    // The mean has the wall's velocity where the flow always had it.
    let lid = mean
        .boundary
        .iter()
        .find(|b| b.key == "movingWall")
        .unwrap();
    assert_eq!(lid.kind, "calculated");
    let lid = lid.value.as_ref().unwrap().expand(CELLS).unwrap();
    assert!(lid.iter().all(|v| (v.x - 1.0).abs() < 1e-14));
    let mean: Vec<Vec3> = values(dir, "0.03", "UMean");
    for (got, want) in mean.iter().zip(&u) {
        close(got.x, want.x, 1.0);
        close(got.y, want.y, 1.0);
    }
    let mean: Vec<f64> = values(dir, "0.03", "pMean");
    for (got, want) in mean.iter().zip(&p) {
        close(*got, *want, 1.0);
    }
    let got: Vec<[f64; 6]> = values(dir, "0.03", "UPrime2Mean");
    for (got, want) in got.iter().zip(&stress) {
        for (g, w) in got.iter().zip(want) {
            close(*g, *w, 1.0);
        }
    }
    assert!(stress.iter().any(|s| s[0] > 1e-6), "the flow did change");
    // Nothing before its start.
    assert!(!dir.join("0.005/UMean").exists());
    let units = SymmTensorField::read(dir.join("0.03/UPrime2Mean")).unwrap();
    let p2 = ScalarField::read(dir.join("0.03/pPrime2Mean")).unwrap();
    assert_eq!(format!("{:?}", units.dimensions), {
        let p = ScalarField::read(dir.join("0.03/p")).unwrap();
        format!("{:?}", p.dimensions)
    });
    assert_eq!(
        p2.internal.expand(CELLS * CELLS).unwrap().len(),
        CELLS * CELLS
    );
}

#[test]
fn settings_that_cannot_be_recorded_are_refused_by_name() {
    for (functions, says) in [
        ("f { type forces; }", "needs 'patches'"),
        ("f { type forces; patches (nose); }", "no patch 'nose'"),
        ("f { type forceCoeffs; patches (movingWall); }", "'dragDir'"),
        (
            "f { type forceCoeffs; patches (movingWall); dragDir (1 0 0); liftDir (1 1 0); \
             magUInf 1; lRef 1; Aref 1; }",
            "perpendicular",
        ),
        (
            "f { type forceCoeffs; patches (movingWall); dragDir (1 0 0); liftDir (0 1 0); \
             magUInf 0; lRef 1; Aref 1; }",
            "'magUInf'",
        ),
        ("f { type probes; fields (p); }", "'probeLocations'"),
        (
            "f { type probes; fields (p); probeLocations ((9 9 9)); }",
            "inside the mesh",
        ),
        (
            "f { type probes; fields (T); probeLocations ((0.05 0.05 0.005)); }",
            "'T'",
        ),
        ("f { type fieldAverage; fields (k); }", "'k'"),
        (
            "f { type forces; patches (movingWall); writeInterval 0; }",
            "one step or more",
        ),
        (
            "f { type forces; patches (movingWall); writeControl cpuTime; }",
            "'cpuTime'",
        ),
        (
            "\"../f\" { type forces; patches (movingWall); }",
            "directory",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        cavity(dir, "pimpleFoam", functions);
        let e = pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap_err();
        assert!(e.to_string().contains(says), "{functions}: {e}");
    }
}
