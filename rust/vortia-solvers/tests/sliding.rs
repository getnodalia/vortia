// SPDX-License-Identifier: MIT OR Apache-2.0
//! A ring of cells that turns in time against another (`constant/dynamicMeshDict`).
//!
//! Where the cells are must not matter to the flow: a swirl between two cylinders has a closed
//! form, and an eddy that crosses the seam is the one of a mesh that stands still.

use std::f64::consts::TAU;
use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::{ScalarField, VectorField};
use vortia_mesh::{MeshGeometry, PolyMesh};
use vortia_solvers::{Case, ico, pimple};

mod common;

use common::rings::{
    AROUND, EDGE, INNER, NU, SPAN, case, dying_swirl, eddy, exact, in_time, last_torque, rings,
    sliding_rings, turning,
};
use common::{HEADER, edit, write};

const STILL: &str = "type noSlip;";
const MOVES: &str = "type movingWallVelocity;";
/// The turn of the inner ring, in rad/s.
const OMEGA: f64 = 4.0;
/// How long it takes to turn one face of the seam.
const FACE: f64 = TAU / (4 * AROUND) as f64 / OMEGA;

/// The rings, the inner one turning, with this `U` on the inner wall.
fn slides(dir: &Path, rotor: &str) {
    sliding_rings(dir);
    case(dir, rotor, STILL, None);
    write(
        &dir.join("constant/dynamicMeshDict"),
        &format!(
            "{HEADER}dynamicFvMesh dynamicMotionSolverFvMesh; motionSolver solidBody; \
             solidBodyCoeffs {{ cellZone rotor; solidBodyMotionFunction rotatingMotion; \
             rotatingMotionCoeffs {{ origin (0 0 0); axis (0 0 1); omega {OMEGA}; }} }}"
        ),
    );
}

/// Where the cells are at the end of the run and the velocity in them.
fn run(dir: &Path) -> Vec<(Vec3, Vec3)> {
    let steps = pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
    at(dir, &steps.last().unwrap().time)
}

fn at(dir: &Path, time: &str) -> Vec<(Vec3, Vec3)> {
    let mesh = PolyMesh::read_case_at(dir, time).unwrap();
    let u = VectorField::read(dir.join(time).join("U")).unwrap();
    let u = u.internal.expand(mesh.n_cells()).unwrap();
    let centres = MeshGeometry::compute(&mesh).cell_centres;
    centres.into_iter().zip(u).collect()
}

/// How far two flows are from each other, over the size of the first.
fn apart(known: &[(Vec3, Vec3)], other: &[(Vec3, Vec3)]) -> f64 {
    let (mut apart, mut size) = (0.0, 0.0);
    for &(at, u) in other {
        let by = |a: &&(Vec3, Vec3)| (a.0 - at).norm();
        let near = known.iter().min_by(|a, b| by(a).total_cmp(&by(b))).unwrap();
        assert!((near.0 - at).norm() < 1e-9, "no cell at {at:?}");
        apart += (near.1 - u).norm();
        size += near.1.norm();
    }
    apart / size
}

#[test]
fn a_swirl_across_the_seam_dies_as_it_must() {
    let (rate, shape) = dying_swirl();
    let steps = (1.2 / (NU * rate * rate) / FACE).round();
    let end = steps * FACE;
    let left = (-NU * rate * rate * end).exp();
    let start = |c: Vec3| {
        let r = c.x.hypot(c.y);
        let v = (exact(r, OMEGA, 0.0) + shape(r)) / r;
        Vec3::new(-c.y * v, c.x * v, 0.0)
    };
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    slides(dir, MOVES);
    in_time(dir, end, steps as usize, start);
    let mut worst: f64 = 0.0;
    for (c, u) in run(dir) {
        let r = c.x.hypot(c.y);
        let v = (c.x * u.y - c.y * u.x) / r;
        worst = worst.max((v - exact(r, OMEGA, 0.0) - left * shape(r)).abs());
    }

    assert!(worst < 4e-3 * OMEGA * INNER, "{worst}");

    // The wall takes the torque it does when a frame turns in place of the cells, and who reads
    // the results finds the same.
    let frame = tempfile::tempdir().unwrap();
    rings(frame.path(), EDGE, 1.0);
    case(
        frame.path(),
        STILL,
        STILL,
        Some(&turning("rotor", OMEGA, "")),
    );
    in_time(frame.path(), end, steps as usize, start);
    run(frame.path());
    let (known, now) = (last_torque(frame.path()), last_torque(dir));
    assert!((now / known - 1.0).abs() < 2e-3, "{now}, not {known}");
    let time = vortia_fields::latest(dir).unwrap().unwrap().name;
    let read = vortia_post::Case::open_at(dir, &time).unwrap();
    let rotors = read.rotors(&time, Some(1000.0)).unwrap();
    let [rotor] = &rotors[..] else {
        panic!("{} rotors", rotors.len());
    };
    assert_eq!((rotor.zone.as_str(), rotor.speed), ("rotor", OMEGA));
    let read = -rotor.torque() * SPAN;
    assert!((read / now - 1.0).abs() < 1e-6, "{read}, not {now}");
}

/// Both walls stand still, so it is only the cells that turn.
#[test]
fn an_eddy_crosses_the_seam_as_if_it_were_not_there() {
    // A quarter of a turn, after which the cells are where others were.
    let steps = 4 * AROUND;
    let end = steps as f64 * FACE / 4.0;
    let still = tempfile::tempdir().unwrap();
    rings(still.path(), EDGE, 1.0);
    case(still.path(), STILL, STILL, None);
    in_time(still.path(), end, AROUND, eddy);
    let known = run(still.path());
    let moving = tempfile::tempdir().unwrap();
    slides(moving.path(), STILL);
    in_time(moving.path(), end, AROUND, eddy);
    let now = run(moving.path());
    let far = apart(&known, &now);

    assert!(far < 1e-2, "{far}");

    // No cell gains or loses anything, those along the seam included.
    let time = vortia_fields::latest(moving.path()).unwrap().unwrap().name;
    let mesh = PolyMesh::read_case_at(moving.path(), &time).unwrap();
    let phi = ScalarField::read(moving.path().join(&time).join("phi")).unwrap();
    let phi = phi.internal.expand(mesh.n_internal_faces()).unwrap();
    let mut left = vec![0.0; mesh.n_cells()];
    let mut most: f64 = 0.0;
    for (f, phi) in phi.iter().enumerate() {
        left[mesh.owner()[f]] += phi;
        left[mesh.neighbour()[f]] -= phi;
        most = most.max(phi.abs());
    }
    for patch in mesh.patches() {
        let seam = ScalarField::read(moving.path().join(&time).join("phi")).unwrap();
        let on = seam
            .patch_field(patch)
            .and_then(|p| p.value.as_ref()?.expand(patch.size));
        for (f, phi) in patch.faces().zip(on.unwrap_or_default()) {
            left[mesh.owner()[f]] += phi;
        }
    }
    let worst = left.iter().fold(0.0_f64, |a, b| a.max(b.abs()));

    assert!(worst < 1e-6 * most, "{worst} of {most}");
}

/// Stopping and going on is the same as never having stopped.
#[test]
fn a_run_goes_on_where_it_was() {
    let end = AROUND as f64 * FACE;
    let go = |stops: bool| {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        slides(dir, MOVES);
        in_time(dir, end, AROUND, eddy);
        if stops {
            let (all, half) = (format!("endTime {end};"), format!("endTime {};", 0.5 * end));
            let every = |n: usize| format!("writeInterval {n}");
            edit(
                dir,
                "system/controlDict",
                &[(&all, &half), (&every(AROUND), &every(AROUND / 2))],
            );
            run(dir);
            assert_eq!(vortia_fields::times(dir).unwrap().len(), 2);
            edit(dir, "system/controlDict", &[(&half, &all)]);
        }
        run(dir)
    };
    let far = apart(&go(false), &go(true));

    assert!(far < 1e-8, "{far}");
}

#[test]
fn a_mesh_that_cannot_slide_is_refused() {
    let refused = |file: &str, swaps: &[(&str, &str)]| {
        let dir = tempfile::tempdir().unwrap();
        slides(dir.path(), MOVES);
        in_time(dir.path(), AROUND as f64 * FACE, AROUND, eddy);
        edit(dir.path(), file, swaps);
        let case = Case::open(dir.path()).unwrap();
        pimple::run(&case, |_| {}).unwrap_err().to_string()
    };
    let moving = "constant/dynamicMeshDict";
    let step = format!("deltaT {FACE};");
    for (file, swaps, says) in [
        (
            "system/controlDict",
            [(step.as_str(), "deltaT 0.03;")],
            "a multiple of it",
        ),
        (
            moving,
            [("cellZone rotor", "cellZone stirrer")],
            "no cell zone 'stirrer'",
        ),
        (
            moving,
            [("rotatingMotion;", "oscillatingLinearMotion;")],
            "rotatingMotion",
        ),
        (
            moving,
            [("solidBodyMotionFunction rotatingMotion;", "")],
            "solid body",
        ),
        (moving, [("(0 0 1)", "(0 1 0)")], "of the 2 faces"),
        ("0/U", [("cyclicAMI", "zeroGradient")], "cyclicAMI"),
    ] {
        let err = refused(file, &swaps);

        assert!(err.contains(says), "{err}");
    }

    // Two at once, and a solver that does not know how to.
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    slides(dir, MOVES);
    in_time(dir, AROUND as f64 * FACE, AROUND, eddy);
    write(
        &dir.join("constant/MRFProperties"),
        &format!("{HEADER}MRF1 {{ cellZone rotor; origin (0 0 0); axis (0 0 1); omega 1; }}"),
    );
    let err = pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap_err();
    assert!(err.to_string().contains("MRFProperties"), "{err}");
    std::fs::remove_file(dir.join("constant/MRFProperties")).unwrap();
    let err = ico::run(&Case::open(dir).unwrap(), |_| {}).unwrap_err();

    assert!(err.to_string().contains("dynamicMeshDict"), "{err}");
}
