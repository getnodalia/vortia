//! The engine's central-upwind solver against the isentropic area-Mach relation: air fed at Mach
//! 0.3 into a converging-diverging duct whose throat is exactly the area that chokes that feed,
//! and let out into a supersonic exit. The duct is one cell high, so the flow is the quasi-1-D
//! flow of the textbook (Anderson, *Modern Compressible Flow*, ch. 5): at steady state the Mach
//! number at each station is a function of the local area alone.
//!
//! The walls are `U = 0` with no viscosity, which is an inviscid slip wall. The start is the exact
//! steady solution, so the test is whether the scheme, the area change and the boundaries keep the
//! choked flow where theory puts it. (Started from the uniform feed state instead, the first
//! steps of this choked contraction expand into a near vacuum and the run stops on a negative
//! temperature: a start is needed that the solver can follow.) The tolerances were fixed before
//! the first run.

use std::path::Path;

use vortia_core::{Aabb, Vec3};
use vortia_fields::{ScalarField, VectorField};
use vortia_foamfile::RawPatch;
use vortia_mesh::blocks::structured_box_raw;
use vortia_mesh::{MeshGeometry, PolyMesh};
use vortia_solvers::{Case, rho_central};

mod common;

use common::{rho_central_dictionaries, write};

const GAMMA: f64 = 1.4;
const R_GAS: f64 = 8314.46261815324 / 28.96;
const FEED_MACH: f64 = 0.3;
const P_FEED: f64 = 1.0e5;
const T_FEED: f64 = 300.0;
const LENGTH: f64 = 1.0;
const THROAT_AT: f64 = 0.4;
/// Exit area over throat area.
const EXIT_RATIO: f64 = 2.0;
/// The time step that keeps the Courant number near 0.2 whatever the mesh.
fn step(cells: usize) -> f64 {
    3.0e-6 * 100.0 / cells as f64
}
const END: f64 = 0.012;
/// The inner radius of the ring the wedge duct is a slice of.
const INNER: f64 = 0.5;

/// `A / A*` at a Mach number.
fn area_ratio(m: f64) -> f64 {
    let t = 1.0 + 0.5 * (GAMMA - 1.0) * m * m;
    (1.0 / m) * (2.0 / (GAMMA + 1.0) * t).powf((GAMMA + 1.0) / (2.0 * (GAMMA - 1.0)))
}

/// The Mach number at `A / A*` on the subsonic or the supersonic branch, by bisection.
fn mach(a: f64, supersonic: bool) -> f64 {
    let (mut lo, mut hi) = if supersonic { (1.0, 10.0) } else { (1e-6, 1.0) };
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        // The area ratio falls with the Mach number below 1 and rises above it.
        if (area_ratio(mid) < a) == supersonic {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// The duct's area over its throat's at `x`: smooth, with no slope at the throat.
fn area(x: f64) -> f64 {
    let feed = area_ratio(FEED_MACH);
    if x < THROAT_AT {
        1.0 + (feed - 1.0) * (1.0 - x / THROAT_AT).powi(2)
    } else {
        1.0 + (EXIT_RATIO - 1.0) * ((x - THROAT_AT) / (LENGTH - THROAT_AT)).powi(2)
    }
}

#[test]
fn the_area_mach_relation_reproduces_the_textbook_values() {
    // Anderson's table: A/A* = 2.0351 at M = 0.3, and 1.6875 at M = 2.0 (= 1.6875 supersonic).
    assert!((area_ratio(0.3) - 2.0351).abs() < 1e-3);
    assert!((area_ratio(2.0) - 1.6875).abs() < 1e-3);
    assert!((mach(2.0, true) - 2.197).abs() < 1e-3);
    assert!((mach(2.0351, false) - 0.3).abs() < 1e-3);
}

/// Writes the duct with the exact steady flow, its pressure off by the fraction `disturbance` in
/// one wave along the duct. As a `wedge` the duct is a 5 degree slice of a ring about the x axis
/// with the same areas, which is the mesh `vortiaCentralFoam` asks for.
fn duct(dir: &Path, cells: usize, disturbance: f64, wedge: bool) -> Vec<Vec3> {
    let bounds = Aabb {
        min: Vec3::new(0.0, 0.0, 0.0),
        max: Vec3::new(LENGTH, 1.0, 0.1),
    };
    let mut raw = structured_box_raw(bounds, [cells, 1, 1]).unwrap();
    // The height is the area ratio; the box is as high as the throat (0.1) at its narrowest.
    for p in &mut raw.points {
        if wedge {
            // The area of a ring is that of its outer circle less that of its inner one.
            let outer = (INNER * INNER + 0.1 * area(p.x)).sqrt();
            let r = INNER + (outer - INNER) * p.y;
            let side = if p.z > 0.05 { 1.0 } else { -1.0 };
            (p.y, p.z) = (r, side * r * 2.5_f64.to_radians().tan());
        } else {
            let h = 0.1 * area(p.x);
            p.y = h * (p.y - 0.5);
        }
    }
    let p = raw.patches.clone();
    let part = |name: &str, kind: &str, from: &[RawPatch]| RawPatch {
        name: name.into(),
        kind: kind.into(),
        start_face: from[0].start_face,
        n_faces: from.iter().map(|p| p.n_faces).sum(),
        groups: vec![kind.into()],
        dict: Default::default(),
    };
    // xMin, xMax, yMin, yMax | zMin, zMax
    raw.patches = vec![
        part("inlet", "patch", &p[0..1]),
        part("outlet", "patch", &p[1..2]),
        part("walls", "wall", &p[2..4]),
    ];
    if wedge {
        raw.patches.push(part("front", "wedge", &p[4..5]));
        raw.patches.push(part("back", "wedge", &p[5..6]));
    } else {
        raw.patches.push(part("sides", "empty", &p[4..6]));
    }
    let sides = if wedge {
        "front { type wedge; } back { type wedge; }"
    } else {
        "sides { type empty; }"
    };
    raw.write_case(dir).unwrap();
    let centres = MeshGeometry::compute(&PolyMesh::from_raw(raw).unwrap()).cell_centres;

    // The exact state at each cell: total conditions from the feed, Mach number from the area.
    let total = 1.0 + 0.5 * (GAMMA - 1.0) * FEED_MACH * FEED_MACH;
    let (p0, t0) = (P_FEED * total.powf(GAMMA / (GAMMA - 1.0)), T_FEED * total);
    let state = |x: f64| {
        let m = mach(area(x), x > THROAT_AT);
        let r = 1.0 + 0.5 * (GAMMA - 1.0) * m * m;
        let t = t0 / r;
        (
            p0 / r.powf(GAMMA / (GAMMA - 1.0))
                * (1.0 + disturbance * (std::f64::consts::TAU * x / LENGTH).sin()),
            t,
            m * (GAMMA * R_GAS * t).sqrt(),
        )
    };
    let list = |kind: &str, f: &dyn Fn(f64) -> String| {
        let rows: Vec<String> = centres.iter().map(|c| f(c.x)).collect();
        format!(
            "nonuniform List<{kind}>\n{}\n(\n{}\n)",
            rows.len(),
            rows.join("\n")
        )
    };
    // The feed is the undisturbed one: the wave is zero at both ends.
    let feed = state(0.0);
    for (name, dims, class, internal, feed_type, wall) in [
        (
            "p",
            "[1 -1 -2 0 0 0 0]",
            "Scalar",
            list("scalar", &|x| state(x).0.to_string()),
            // A subsonic feed fixes the speed and the temperature and lets the pressure follow.
            "type zeroGradient;".to_string(),
            "zeroGradient;",
        ),
        (
            "T",
            "[0 0 0 1 0 0 0]",
            "Scalar",
            list("scalar", &|x| state(x).1.to_string()),
            format!("type fixedValue; value uniform {};", feed.1),
            "zeroGradient;",
        ),
        (
            "U",
            "[0 1 -1 0 0 0 0]",
            "Vector",
            list("vector", &|x| format!("({} 0 0)", state(x).2)),
            format!("type fixedValue; value uniform ({} 0 0);", feed.2),
            "fixedValue; value uniform (0 0 0);",
        ),
    ] {
        write(
            &dir.join("0").join(name),
            &format!(
                "FoamFile {{ version 2.0; format ascii; class vol{class}Field; object {name}; }}\n\
                 dimensions {dims}; internalField {internal};\n\
                 boundaryField {{ inlet {{ {feed_type} }} \
                 outlet {{ type zeroGradient; }} walls {{ type {wall} }} \
                 {sides} }}\n"
            ),
        );
    }
    rho_central_dictionaries(dir, END, step(cells));
    centres
}

/// Runs the nozzle on `cells` cells: the largest relative error of the Mach number against the
/// area-Mach relation.
fn mach_error(cells: usize) -> f64 {
    let dir = tempfile::tempdir().unwrap();
    let centres = duct(dir.path(), cells, 0.0, false);
    let case = Case::open(dir.path()).unwrap();
    let steps = rho_central::run(&case, |_| {}).unwrap();
    assert_eq!(steps.len(), (END / step(cells)).round() as usize);

    error_at(dir.path(), &format!("{END}"), &centres)
}

/// The largest relative error of the Mach number written at `time` against the area-Mach relation.
fn error_at(dir: &Path, time: &str, centres: &[Vec3]) -> f64 {
    let cells = centres.len();
    let read = |name: &str| {
        ScalarField::read(dir.join(time).join(name))
            .unwrap()
            .internal
            .expand(cells)
            .unwrap()
    };
    let t = read("T");
    let u = VectorField::read(dir.join(time).join("U"))
        .unwrap()
        .internal
        .expand(cells)
        .unwrap();
    centres
        .iter()
        .zip(u.iter().zip(&t))
        .map(|(c, (u, t))| {
            let want = mach(area(c.x), c.x > THROAT_AT);
            let got = u.x / (GAMMA * R_GAS * t).sqrt();
            (got - want).abs() / want
        })
        .fold(0.0, f64::max)
}

#[test]
fn a_choked_nozzle_follows_the_isentropic_area_mach_relation() {
    // The throat is where the sonic line is: the run must keep the choked flow it started with.
    let error = mach_error(100);
    eprintln!("100 cells: Mach error {error:.5}");
    assert!(error < 0.015, "the Mach number is off by {error}");
}

/// The error of a scheme that is right falls as the mesh is refined.
#[test]
fn the_error_falls_as_the_nozzle_is_refined() {
    let (coarse, medium, fine) = (mach_error(50), mach_error(100), mach_error(200));
    eprintln!("Mach error {coarse:.5} {medium:.5} {fine:.5}");
    assert!(
        medium < 0.8 * coarse && fine < 0.8 * medium,
        "{coarse} {medium} {fine}"
    );
}

/// The duct marched to its steady state with a time step of its own in each cell, by
/// `vortiaCentralFoam`, from a start whose pressure is 5 % off: the error after `iterations`.
fn marched_error(iterations: usize, controls: &str) -> f64 {
    marched_error_with("Kurganov", iterations, controls)
}

/// The same with a flux of one's choice.
fn marched_error_with(flux: &str, iterations: usize, controls: &str) -> f64 {
    let dir = tempfile::tempdir().unwrap();
    let centres = duct(dir.path(), 100, 0.05, true);
    let path = dir.path().join("system/controlDict");
    let text = std::fs::read_to_string(&path).unwrap();
    let head = text.split("application").next().unwrap();
    write(
        &path,
        &format!(
            "{head}application vortiaCentralFoam; startFrom startTime; startTime 0; \
             endTime {iterations}; deltaT 1; writeControl timeStep; writeInterval {iterations}; \
             writePrecision 17; maxDeltaT 1; rDeltaTSmoothingCoeff 0.5; noSwirl true; {controls}"
        ),
    );
    let path = dir.path().join("system/fvSchemes");
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text.replace("default Euler", "default localEuler");
    assert!(text.contains("fluxScheme Kurganov"));
    let text = text.replace("fluxScheme Kurganov", &format!("fluxScheme {flux}"));
    std::fs::write(&path, text).unwrap();
    let case = Case::open(dir.path()).unwrap();
    rho_central::run_vortia(&case, |_| {}).unwrap();
    error_at(dir.path(), &iterations.to_string(), &centres)
}

/// The implicit sweep takes steps the explicit one cannot, and both settle on the same flow: in
/// the iterations that bring the implicit march to the area-Mach relation, the explicit march at
/// the Courant number it can hold is still far from it.
#[test]
fn the_implicit_march_reaches_the_steady_flow_the_explicit_one_does_in_fewer_iterations() {
    let implicit = marched_error(ITERATIONS, "maxCo 5; implicit yes;");
    let explicit = marched_error(ITERATIONS, "maxCo 0.2;");
    let settled = marched_error(SETTLED, "maxCo 0.2;");
    eprintln!("Mach error: implicit {implicit:.5}, explicit {explicit:.5}, settled {settled:.5}");
    assert!(implicit < 0.015, "the implicit march is off by {implicit}");
    assert!(settled < 0.015, "the explicit march is off by {settled}");
    assert!(
        (implicit - settled).abs() < 0.002,
        "the two marches settle apart: {implicit} and {settled}"
    );
    assert!(explicit > 2.0 * implicit, "{explicit} against {implicit}");
}

/// The HLLC flux settles on the exact flow too, through the throat and past it.
#[test]
fn the_implicit_march_reaches_the_steady_flow_with_hllc() {
    let error = marched_error_with("HLLC", ITERATIONS, "maxCo 5; implicit yes;");
    eprintln!("Mach error with HLLC: {error:.5}");
    assert!(error < 0.015, "the march is off by {error}");
}

/// With `localEuler` each cell's step already follows its Courant number and OpenFOAM does not
/// read `adjustTimeStep`. A case that says yes used to end at once, with no step and no error.
#[test]
fn local_time_stepping_ignores_adjust_time_step() {
    let plain = marched_error(40, "maxCo 0.2;");
    let adjusted = marched_error(40, "maxCo 0.2; adjustTimeStep yes;");
    assert_eq!(plain.to_bits(), adjusted.to_bits());
}

/// The iterations given to both marches, and those the explicit one needs to settle.
const ITERATIONS: usize = 400;
const SETTLED: usize = 6000;

#[test]
fn the_implicit_switch_must_be_a_switch() {
    let dir = tempfile::tempdir().unwrap();
    duct(dir.path(), 20, 0.0, true);
    let path = dir.path().join("system/controlDict");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        format!(
            "{} maxCo 0.2; maxDeltaT 1; noSwirl true; implicit maybe;",
            text.replace("rhoCentralFoam", "vortiaCentralFoam")
        ),
    )
    .unwrap();
    let path = dir.path().join("system/fvSchemes");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("default Euler", "default localEuler")).unwrap();
    let case = Case::open(dir.path()).unwrap();
    let e = rho_central::run_vortia(&case, |_| {})
        .unwrap_err()
        .to_string();
    assert!(e.contains("implicit"), "{e}");
}
