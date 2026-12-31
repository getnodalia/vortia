// SPDX-License-Identifier: MIT OR Apache-2.0
//! The free-stream conditions of an open flow, on a plain 2D mesh with the implicit solver.

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::RawPatch;
use vortia_mesh::blocks::structured_box_raw;
use vortia_solvers::{Case, rho_central};

mod common;

use common::{HEADER, write};

const CELLS: [usize; 3] = [24, 16, 1];
const PRESSURE: f64 = 1.0e5;
const TEMPERATURE: f64 = 300.0;

/// Air that crosses a box at `speed` and 3 degrees, open on its four sides. Its pressure starts
/// at `inside` times the stream's in the middle of the box.
fn open_box(dir: &Path, speed: f64, inside: f64, supersonic: &str, steps: usize) {
    let bounds = Aabb {
        min: Vec3::default(),
        max: Vec3::new(3.0, 2.0, 0.1),
    };
    let mut raw = structured_box_raw(bounds, CELLS).unwrap();
    let merge = |name: &str, kind: &str, from: &[RawPatch]| RawPatch {
        name: name.into(),
        kind: kind.into(),
        start_face: from[0].start_face,
        n_faces: from.iter().map(|p| p.n_faces).sum(),
        groups: vec![kind.into()],
        dict: Default::default(),
    };
    let p = raw.patches.clone();
    raw.patches = vec![
        merge("open", "patch", &p[0..4]),
        merge("sides", "empty", &p[4..6]),
    ];
    raw.write_case(dir).unwrap();

    let (sin, cos) = 3.0_f64.to_radians().sin_cos();
    let velocity = format!("({:?} {:?} 0)", speed * cos, speed * sin);
    let middle = |i: usize, n: usize| (n / 3..n - n / 3).contains(&i);
    let pressure: Vec<String> = (0..CELLS[0] * CELLS[1])
        .map(|c| {
            let lifted = middle(c % CELLS[0], CELLS[0]) && middle(c / CELLS[0], CELLS[1]);
            (PRESSURE * if lifted { inside } else { 1.0 }).to_string()
        })
        .collect();
    let field = |name: &str, class: &str, dims: &str, internal: &str, open: &str| {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class {class}; object {name}; }}\n\
                 dimensions {dims}; internalField {internal};\n\
                 boundaryField {{ open {{ {open} }} sides {{ type empty; }} }}\n"
            ),
        );
    };
    field(
        "p",
        "volScalarField",
        "[1 -1 -2 0 0 0 0]",
        &format!(
            "nonuniform List<scalar>\n{}\n(\n{}\n)",
            pressure.len(),
            pressure.join("\n")
        ),
        &format!(
            "type freestreamPressure; freestreamValue uniform {PRESSURE}; {supersonic} value uniform {PRESSURE};"
        ),
    );
    field(
        "U",
        "volVectorField",
        "[0 1 -1 0 0 0 0]",
        &format!("uniform {velocity}"),
        &format!(
            "type freestreamVelocity; freestreamValue uniform {velocity}; value uniform {velocity};"
        ),
    );
    field(
        "T",
        "volScalarField",
        "[0 0 0 1 0 0 0]",
        &format!("uniform {TEMPERATURE}"),
        &format!(
            "type inletOutlet; inletValue uniform {TEMPERATURE}; value uniform {TEMPERATURE};"
        ),
    );
    write(
        &dir.join("constant/thermophysicalProperties"),
        &format!(
            "{HEADER}thermoType {{ type hePsiThermo; mixture pureMixture; transport const; \
             thermo hConst; equationOfState perfectGas; specie specie; \
             energy sensibleInternalEnergy; }}\n\
             mixture {{ specie {{ molWeight 28.96; }} thermodynamics {{ Cp 1004.5; Hf 0; }} \
             transport {{ mu 0; Pr 0.71; }} }}\n"
        ),
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}simulationType laminar;\n"),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}fluxScheme HLLC;\nddtSchemes {{ default localEuler; }}\n\
             gradSchemes {{ default Gauss linear; }}\n\
             divSchemes {{ default none; div(tauMC) Gauss linear; }}\n\
             laplacianSchemes {{ default Gauss linear corrected; }}\n\
             interpolationSchemes {{ default linear; reconstruct(rho) vanLeer; \
             reconstruct(U) vanLeerV; reconstruct(T) vanLeer; }}\n\
             snGradSchemes {{ default corrected; }}\n"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ \"(rho|rhoU|rhoE)\" {{ solver diagonal; }} \
             \"(U|e)\" {{ solver smoothSolver; smoother symGaussSeidel; tolerance 1e-12; \
             relTol 0; }} }}\n"
        ),
    );
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application vortiaCentralFoam; startFrom startTime; startTime 0; \
             stopAt endTime; endTime {steps}; deltaT 1; writeControl timeStep; \
             writeInterval {steps}; writeFormat ascii; writePrecision 14; maxCo 20; \
             maxDiffusionCo 20; maxDeltaT 1; implicit yes; implicitSweeps 4; \
             rDeltaTSmoothingCoeff 0.5;\n"
        ),
    );
}

/// The largest departure from the stream, of the pressure and of the velocity, as fractions.
fn departure(dir: &Path, speed: f64, steps: usize) -> (f64, f64) {
    let case = Case::open(dir).unwrap();
    rho_central::run_vortia(&case, |_| {}).unwrap();
    let time = dir.join(steps.to_string());
    let n = CELLS[0] * CELLS[1];
    let p = ScalarField::read(time.join("p")).unwrap();
    let u = VectorField::read(time.join("U")).unwrap();
    let (sin, cos) = 3.0_f64.to_radians().sin_cos();
    let stream = Vec3::new(speed * cos, speed * sin, 0.0);
    let p = p.internal.expand(n).unwrap();
    let u = u.internal.expand(n).unwrap();
    (
        p.iter()
            .map(|p| (p / PRESSURE - 1.0).abs())
            .fold(0.0, f64::max),
        u.iter()
            .map(|u| (*u - stream).norm() / speed)
            .fold(0.0, f64::max),
    )
}

#[test]
fn a_free_stream_goes_through_an_open_box_unchanged() {
    for (speed, supersonic) in [(278.0, ""), (600.0, "supersonic true;")] {
        let dir = tempfile::tempdir().unwrap();
        open_box(dir.path(), speed, 1.0, supersonic, 20);
        let (p, u) = departure(dir.path(), speed, 20);
        assert!(p < 1.0e-9 && u < 1.0e-9, "at {speed} m/s: {p:e} {u:e}");
    }
}

#[test]
fn a_disturbance_leaves_through_the_open_sides() {
    for (speed, supersonic) in [(278.0, ""), (600.0, "supersonic true;")] {
        let dir = tempfile::tempdir().unwrap();
        open_box(dir.path(), speed, 1.1, supersonic, 300);
        let (p, u) = departure(dir.path(), speed, 300);
        assert!(p < 1.0e-5 && u < 1.0e-5, "at {speed} m/s: {p:e} {u:e}");
    }
}
