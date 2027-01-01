// SPDX-License-Identifier: MIT OR Apache-2.0
//! One passage of something that repeats around an axis, its two sides turned into each other
//! (`cyclic` with `transform rotational`).
//!
//! Between two porous cylinders, with fluid blown through both and the inner one turning, there is
//! a closed form: the flow is a spiral that leaves through one side of the passage and comes back
//! through the other.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::{Entry, RawCellZone, Value};
use vortia_mesh::blocks::structured_box_raw;
use vortia_mesh::{MeshGeometry, PolyMesh};
use vortia_solvers::{Case, pimple, simple};

mod common;

use common::{HEADER, march, write};

const INNER: f64 = 0.5;
const OUTER: f64 = 1.0;
const NU: f64 = 0.02;
/// Of the inner cylinder, in rad/s.
const TURN: f64 = 2.0;
/// The speed along the radius times the radius, over the viscosity.
const BLOWN: f64 = 3.0;
const PASSAGES: usize = 6;

/// `v = A r^(1 + s) + B / r`, which is `TURN r` at the inner cylinder and nothing at the outer.
fn around(r: f64) -> f64 {
    let m = 1.0 + BLOWN;
    let a = TURN * INNER / (INNER.powf(m) - OUTER.powf(m + 1.0) / INNER);
    a * (r.powf(m) - OUTER.powf(m + 1.0) / r)
}

fn along(r: f64) -> f64 {
    BLOWN * NU / r
}

/// The pressure over that at the outer cylinder.
fn pressure(r: f64) -> f64 {
    let n = 400;
    let h = (OUTER - r) / f64::from(n);
    let pull = |i: i32| {
        let r = r + h * (f64::from(i) + 0.5);
        around(r).powi(2) / r
    };
    -(0..n).map(pull).sum::<f64>() * h + 0.5 * (along(OUTER).powi(2) - along(r).powi(2))
}

fn velocity(at: Vec3) -> Vec3 {
    let r = at.x.hypot(at.y);
    let (u, v) = (along(r), around(r));
    Vec3::new((u * at.x - v * at.y) / r, (u * at.y + v * at.x) / r, 0.0)
}

/// One passage of `n` by `n` cells that lean, with the exact velocity on both cylinders.
fn passage(dir: &Path, n: usize, frame: bool) {
    let bounds = Aabb {
        min: Vec3::new(INNER, 0.0, 0.0),
        max: Vec3::new(OUTER, 2.0 * PI / PASSAGES as f64, 0.1),
    };
    let mut raw = structured_box_raw(bounds, [n, n, 1]).unwrap();
    for p in &mut raw.points {
        let angle = p.y + 0.8 * (p.x - INNER);
        *p = Vec3::new(p.x * angle.cos(), p.x * angle.sin(), p.z);
    }
    let word = |w: &str| Entry::Values(vec![Value::Word(w.into())]);
    let vector = |v: [f64; 3]| Entry::Values(vec![Value::List(v.map(Value::Scalar).to_vec())]);
    let names = ["inner", "outer", "low", "high", "back", "front"];
    for (i, (patch, name)) in raw.patches.iter_mut().zip(names).enumerate() {
        patch.name = name.into();
        patch.groups = vec![];
        patch.kind = ["patch", "cyclic", "empty"][i / 2].into();
        if i / 2 == 1 {
            let other = if i == 2 { "high" } else { "low" };
            patch.dict.set("neighbourPatch", word(other));
            patch.dict.set("transform", word("rotational"));
            patch.dict.set("rotationAxis", vector([0.0, 0.0, 1.0]));
            patch.dict.set("rotationCentre", vector([0.0, 0.0, 0.0]));
        }
    }
    raw.cell_zones = vec![RawCellZone {
        name: "all".into(),
        cells: (0..n * n).collect(),
    }];
    raw.write_case(dir).unwrap();

    let mesh = PolyMesh::read_case(dir).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    let on = |name: &str| {
        let mut out = format!("type fixedValue; value nonuniform List<vector> {n} (");
        for f in mesh.patch(name).unwrap().faces() {
            let v = velocity(geo.face_centres[f]);
            write!(out, "({} {} 0) ", v.x, v.y).unwrap();
        }
        out + ");"
    };
    let field = |name: &str, class: &str, dims: &str, value: &str, sides: [&str; 2]| {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class {class}; object {name}; }}\n\
                 dimensions {dims}; internalField uniform {value};\n\
                 boundaryField {{ inner {{ {} }} outer {{ {} }} \
                 \"(low|high)\" {{ type cyclic; }} \"(back|front)\" {{ type empty; }} }}\n",
                sides[0], sides[1]
            ),
        );
    };
    let (inner, outer) = (on("inner"), on("outer"));
    field(
        "U",
        "volVectorField",
        "[0 1 -1 0 0 0 0]",
        "(0 0 0)",
        [&inner, &outer],
    );
    let free = "type zeroGradient;";
    field("p", "volScalarField", "[0 2 -2 0 0 0 0]", "0", [free, free]);
    write(
        &dir.join("system/controlDict"),
        &format!(
            "{HEADER}application simpleFoam; startFrom latestTime; startTime 0; stopAt endTime; \
             endTime 2000; deltaT 1; writeControl timeStep; writeInterval 2000; \
             writeFormat ascii; writePrecision 12;"
        ),
    );
    write(
        &dir.join("system/fvSchemes"),
        &format!(
            "{HEADER}ddtSchemes {{ default steadyState; }} gradSchemes {{ default Gauss linear; }} \
             divSchemes {{ default none; div(phi,U) bounded Gauss linearUpwind grad(U); \
             div((nuEff*dev2(T(grad(U))))) Gauss linear; }} \
             laplacianSchemes {{ default Gauss linear corrected; }} \
             interpolationSchemes {{ default linear; }} snGradSchemes {{ default corrected; }}"
        ),
    );
    write(
        &dir.join("system/fvSolution"),
        &format!(
            "{HEADER}solvers {{ p {{ solver PCG; preconditioner DIC; tolerance 1e-12; \
             relTol 0.01; }} U {{ solver PBiCGStab; preconditioner DILU; tolerance 1e-12; \
             relTol 0.01; }} }} SIMPLE {{ consistent yes; pRefCell 0; pRefValue 0; \
             residualControl {{ p 1e-7; U 1e-8; }} }} relaxationFactors {{ equations {{ U 0.9; }} }}"
        ),
    );
    write(
        &dir.join("constant/transportProperties"),
        &format!("{HEADER}transportModel Newtonian; nu {NU};"),
    );
    write(
        &dir.join("constant/turbulenceProperties"),
        &format!("{HEADER}simulationType laminar;"),
    );
    if frame {
        write(
            &dir.join("constant/MRFProperties"),
            &format!(
                "{HEADER}wheel {{ cellZone all; active yes; nonRotatingPatches (inner outer); \
                 origin (0 0 0); axis (0 0 1); omega {TURN}; }}"
            ),
        );
    }
}

/// The mean error of the velocity over the speed of the inner cylinder, that of the pressure over
/// what it changes by, and the steps it took.
fn errors(n: usize, frame: bool) -> (f64, f64, usize) {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    passage(dir, n, frame);
    let steps = simple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
    let (u, p) = off_by(&dir.join(&steps.last().unwrap().time), dir, n);
    (u, p, steps.len())
}

/// The two errors of what is in `time`.
fn off_by(time: &Path, dir: &Path, n: usize) -> (f64, f64) {
    let mesh = PolyMesh::read_case(dir).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    let cells = mesh.n_cells();
    let u = VectorField::read(time.join("U")).unwrap();
    let u = u.internal.expand(cells).unwrap();
    let p = ScalarField::read(time.join("p")).unwrap();
    let p = p.internal.expand(cells).unwrap();
    // Nothing tells one place around the axis from another.
    for c in n..cells {
        let round = |c: usize| {
            let at: Vec3 = geo.cell_centres[c];
            let r = at.x.hypot(at.y);
            let v: Vec3 = u[c];
            [at.x * v.x + at.y * v.y, at.x * v.y - at.y * v.x, p[c]].map(|x| x / r)
        };
        for (a, b) in round(c).iter().zip(round(c % n)) {
            assert!((a - b).abs() < 1e-5, "cell {c}: {a} and {b}");
        }
    }
    let mean = |of: &dyn Fn(usize) -> f64| (0..cells).map(of).sum::<f64>() / cells as f64;
    let centres = &geo.cell_centres;
    let off = |c: usize| (u[c] - velocity(centres[c])).norm();
    let exact = |c: usize| pressure(centres[c].x.hypot(centres[c].y));
    let level = mean(&|c| p[c] - exact(c));
    (
        mean(&off) / (TURN * INNER),
        mean(&|c| (p[c] - exact(c) - level).abs()) / -pressure(INNER),
    )
}

#[test]
fn a_spiral_through_one_passage_is_the_exact_one() {
    for frame in [false, true] {
        let [coarse, fine] = [10, 20].map(|n| errors(n, frame));
        assert!(fine.2 < 2000, "it did not converge");
        assert!(fine.0 < 2e-3 && fine.1 < 1e-2, "{fine:?}");
        // Second order; the pressure less, for what is taken for it on the walls.
        assert!(
            fine.0 < 0.3 * coarse.0 && fine.1 < 0.45 * coarse.1,
            "{coarse:?} {fine:?}"
        );
    }
}

/// Followed in time from rest it ends in the same flow, and on the way there who turns with the
/// passage sees what who stands still does.
#[test]
fn the_spiral_sets_in_with_time() {
    const N: usize = 16;
    let run = |frame: bool, end: f64, steps: usize| {
        let dir = tempfile::tempdir().unwrap();
        passage(dir.path(), N, frame);
        march(dir.path(), end, steps);
        let done = pimple::run(&Case::open(dir.path()).unwrap(), |_| {}).unwrap();
        let time = dir.path().join(&done.last().unwrap().time);
        let off = off_by(&time, dir.path(), N);
        let u = VectorField::read(time.join("U")).unwrap();
        (off, u.internal.expand(N * N).unwrap())
    };
    for frame in [false, true] {
        let ((u, p), _) = run(frame, 10.0, 200);
        assert!(u < 3e-3 && p < 1.2e-2, "{u} {p}");
    }
    let [(off, still), (_, turning)] = [false, true].map(|frame| run(frame, 0.4, 40));
    assert!(off.0 > 0.1, "it is there already: {off:?}");
    let apart = still.iter().zip(&turning).map(|(a, b)| (*a - *b).norm());
    let apart = apart.fold(0.0, f64::max) / (TURN * INNER);
    assert!(apart < 2e-3, "{apart}");
}
