//! What the solver tests share: writing case files, and the lid-driven
//! cavity that icoFoam and simpleFoam are both checked on.

// Each test binary uses its own part of this module.
#![allow(dead_code)]

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_foamfile::RawPatch;
use vortia_mesh::blocks::structured_box_raw;

pub mod rings;

pub const HEADER: &str = "FoamFile { version 2.0; format ascii; class dictionary; object x; }\n";

pub fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Changes `file` of the case, each of the first texts for its second.
pub fn edit(dir: &Path, file: &str, swaps: &[(&str, &str)]) {
    let mut text = std::fs::read_to_string(dir.join(file)).unwrap();
    for (from, to) in swaps {
        assert!(text.contains(from), "{file} has no {from}");
        text = text.replacen(from, to, 1);
    }
    write(&dir.join(file), &text);
}

/// Makes a case written for `simpleFoam` one of `pimpleFoam`, second order in time, in `steps`
/// steps up to `end`, the only time it writes. Without a corrector for them, cells that lean make it
/// blow up.
pub fn march(dir: &Path, end: f64, steps: usize) {
    let dt = format!("deltaT {}", end / steps as f64);
    edit(
        dir,
        "system/controlDict",
        &[
            ("simpleFoam", "pimpleFoam"),
            ("endTime 2000", &format!("endTime {end}")),
            ("deltaT 1", &dt),
            ("writeInterval 2000", &format!("writeInterval {steps}")),
        ],
    );
    edit(
        dir,
        "system/fvSchemes",
        &[("steadyState", "backward"), ("bounded Gauss", "Gauss")],
    );
    edit(
        dir,
        "system/fvSolution",
        &[
            (
                "SIMPLE { consistent yes; pRefCell 0; pRefValue 0; \
                 residualControl { p 1e-7; U 1e-8; } } relaxationFactors { equations { U 0.9; } }",
                "PIMPLE { nOuterCorrectors 2; nCorrectors 2; nNonOrthogonalCorrectors 1; \
                 ddtCoupling full; pRefCell 0; pRefValue 0; }",
            ),
            ("p { solver", "\"(p|pFinal)\" { solver"),
            ("U { solver", "\"(U|UFinal)\" { solver"),
        ],
    );
}

/// The classic cavity's mesh and initial fields: 0.1 m square, one cell
/// deep, the lid moving at 1 m/s. Each test writes its own `system/` and
/// `constant/`.
pub fn cavity_mesh_and_fields(dir: &Path, cells: usize) {
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(0.1, 0.1, 0.01),
    };
    let mut raw = structured_box_raw(bounds, [cells, cells, 1]).unwrap();
    // xMin, xMax, yMin | yMax | zMin, zMax
    let p = &raw.patches;
    let merge = |name: &str, kind: &str, from: &[RawPatch]| RawPatch {
        name: name.into(),
        kind: kind.into(),
        start_face: from[0].start_face,
        n_faces: from.iter().map(|p| p.n_faces).sum(),
        groups: vec![kind.into()],
        dict: Default::default(),
    };
    raw.patches = vec![
        merge("movingWall", "wall", &p[3..4]),
        merge("fixedWalls", "wall", &p[0..3]),
        merge("frontAndBack", "empty", &p[4..6]),
    ];
    // movingWall must come after fixedWalls on disk, as the faces do.
    raw.patches.swap(0, 1);
    raw.write_case(dir).unwrap();

    write(
        &dir.join("0/U"),
        "FoamFile { version 2.0; format ascii; class volVectorField; object U; }\n\
         dimensions [0 1 -1 0 0 0 0]; internalField uniform (0 0 0);\n\
         boundaryField {\n\
           movingWall { type fixedValue; value uniform (1 0 0); }\n\
           fixedWalls { type noSlip; }\n\
           frontAndBack { type empty; }\n\
         }\n",
    );
    write(
        &dir.join("0/p"),
        "FoamFile { version 2.0; format ascii; class volScalarField; object p; }\n\
         dimensions [0 2 -2 0 0 0 0]; internalField uniform 0;\n\
         boundaryField {\n\
           movingWall { type zeroGradient; }\n\
           fixedWalls { type zeroGradient; }\n\
           frontAndBack { type empty; }\n\
         }\n",
    );
}

/// The `system/` and `constant/` files of an inviscid air case for `rhoCentralFoam`: Kurganov
/// fluxes, van Leer reconstruction, explicit Euler steps of `step` seconds up to `end`, and one
/// write at the end.
pub fn rho_central_dictionaries(dir: &Path, end: f64, step: f64) {
    let write_every = (end / step).round() as usize;
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application rhoCentralFoam; startFrom startTime; startTime 0; \
             endTime {end}; deltaT {step}; writeControl timeStep; writeInterval {write_every}; \
             writePrecision 17;"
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
