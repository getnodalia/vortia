// SPDX-License-Identifier: MIT OR Apache-2.0
//! Zones that turn with a rotor (`constant/MRFProperties`).
//!
//! Between two cylinders about one axis there is a closed form to compare with, and the flow does
//! not care where the zone that turns ends.

use std::f64::consts::PI;
use std::fmt::Write as _;
use std::path::Path;

use vortia_core::Vec3;
use vortia_fields::VectorField;
use vortia_mesh::{MeshGeometry, PolyMesh};
use vortia_post::ForceReference;
use vortia_solvers::{Case, pimple, simple};

mod common;

use common::rings::{
    AROUND, EDGE, INNER, NU, OUTER, SPAN, TURN, case, dying_swirl, eddy, exact, in_time,
    last_torque, rings, turning,
};

/// The velocity along the circles about the axis, by radius, and the last torque on the rotor.
fn solve(dir: &Path) -> (Vec<(f64, f64)>, f64, String) {
    let steps = simple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
    assert!(steps.len() < 2000, "it did not converge");
    let time = &steps.last().unwrap().time;
    let mesh = PolyMesh::read_case(dir).unwrap();
    let centres = MeshGeometry::compute(&mesh).cell_centres;
    let u = VectorField::read(dir.join(time).join("U")).unwrap();
    let u = u.internal.expand(mesh.n_cells()).unwrap();
    let out = (centres.iter().zip(&u))
        .map(|(c, u)| {
            let r = c.x.hypot(c.y);
            (r, (c.x * u.y - c.y * u.x) / r)
        })
        .collect();
    (out, last_torque(dir), time.clone())
}

fn compare(flow: &[(f64, f64)], inner: f64, outer: f64, within: f64) {
    let fastest = TURN * INNER;
    for &(r, v) in flow {
        let known = exact(r, inner, outer);
        assert!(
            (v - known).abs() < within * fastest,
            "v({r}) = {v}, not {known}"
        );
    }
}

/// The torque a fluid between two cylinders takes to turn one of them, `4 π μ Ω a² b² / (b² - a²)`
/// per metre.
fn exact_torque() -> f64 {
    let (a2, b2) = (INNER * INNER, OUTER * OUTER);
    4.0 * PI * 1000.0 * NU * TURN * a2 * b2 / (b2 - a2) * SPAN
}

#[test]
fn a_shaft_turning_in_a_cup_gives_the_exact_flow_and_torque() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    rings(dir, EDGE, 1.0);
    let still = "type noSlip;";
    case(dir, still, still, Some(&turning("rotor", TURN, "")));
    let (flow, torque, end) = solve(dir);
    compare(&flow, TURN, 0.0, 5e-3);
    let known = -exact_torque();
    assert!((torque / known - 1.0).abs() < 0.02, "{torque}, not {known}");

    // Who reads the results finds the wall turning, and the same torque.
    let reference = ForceReference::default();
    let read = vortia_post::Case::open(dir).unwrap();
    let forces = read.forces(&end, &["rotor".to_owned()], &reference);
    let read = forces.unwrap();
    let read = (read.pressure_moment + read.viscous_moment).z * 1000.0;
    assert!((read / torque - 1.0).abs() < 1e-6, "{read}, not {torque}");
    let u = VectorField::read(dir.join(end).join("U"));
    let mesh = PolyMesh::read_case(dir).unwrap();
    let u = u.unwrap();
    let wall = u.patch_field(mesh.patches().first().unwrap()).unwrap();
    assert_eq!(wall.kind, "fixedValue");
    let v: Vec<Vec3> = wall.value.as_ref().unwrap().expand(4 * AROUND).unwrap();
    assert!(
        v.iter()
            .all(|v| (v.norm() / (TURN * INNER) - 1.0).abs() < 2e-3)
    );
}

/// The zone may end anywhere, or be the whole of the fluid, with a wall in it that stands still, or
/// not be there: the wall can be given its velocity instead.
#[test]
fn where_the_turning_zone_ends_does_not_matter() {
    let still = "type noSlip;";
    let run = |zone: Option<String>, edge: f64, rotor: &str| {
        let dir = tempfile::tempdir().unwrap();
        rings(dir.path(), edge, 1.0);
        case(dir.path(), rotor, still, zone.as_deref());
        solve(dir.path())
    };
    let (part, torque, _) = run(Some(turning("rotor", TURN, "")), EDGE, still);
    let (all, of_all, _) = run(Some(turning("all", TURN, "vessel")), EDGE, still);
    let mut values = String::new();
    let dir = tempfile::tempdir().unwrap();
    rings(dir.path(), EDGE, 1.0);
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    for f in mesh.patches().first().unwrap().faces() {
        let c = geo.face_centres[f];
        write!(values, "({} {} 0) ", -TURN * c.y, TURN * c.x).unwrap();
    }
    let wall = format!(
        "type fixedValue; value nonuniform List<vector> {} ({values});",
        4 * AROUND
    );
    let (none, ..) = run(None, EDGE, &wall);
    assert!(
        (of_all / torque - 1.0).abs() < 2e-3,
        "{of_all} and {torque}"
    );
    for other in [all, none] {
        for (a, b) in part.iter().zip(&other) {
            assert!(
                (a.1 - b.1).abs() < 2e-3 * TURN * INNER,
                "at {}: {} {}",
                a.0,
                a.1,
                b.1
            );
        }
    }
}

/// The same with the wall told that it turns by itself, whose value is worked out.
#[test]
fn a_wall_that_turns_by_itself_needs_no_zone() {
    let wall =
        format!("type rotatingWallVelocity; origin (0 0 0); axis (0 0 2); omega constant {TURN};");
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    rings(dir, EDGE, 1.0);
    case(dir, &wall, "type noSlip;", None);
    let read = vortia_post::Case::open(dir).unwrap();
    let speed = |time: &str| {
        let vortia_post::FieldValues::Vector(v) = read.patch_field(time, "U", "rotor").unwrap()
        else {
            panic!("not a vector");
        };
        v.iter().map(|v| v.norm()).sum::<f64>() / v.len() as f64
    };
    // Before anything is solved too, though the file has no value.
    assert!((speed("0") / (TURN * INNER) - 1.0).abs() < 2e-3);
    let (flow, torque, end) = solve(dir);
    compare(&flow, TURN, 0.0, 5e-3);
    let known = -exact_torque();
    assert!((torque / known - 1.0).abs() < 0.02, "{torque}, not {known}");
    assert!((speed(&end) / (TURN * INNER) - 1.0).abs() < 2e-3);
    let rotors = read.rotors(&end, Some(1000.0)).unwrap();
    let [rotor] = &rotors[..] else {
        panic!("{} rotors", rotors.len());
    };
    assert_eq!((rotor.zone.as_str(), rotor.speed), ("rotor", TURN));
    assert!((rotor.torque() * SPAN / -torque - 1.0).abs() < 1e-6);
    let known = rotor.exact.unwrap() * SPAN;
    assert!((known / exact_torque() - 1.0).abs() < 1e-2, "{known}");
}

/// What is left of a swirl on top of the steady flow at the end is what the exact solution has,
/// with a zone that turns, with the wall turning by itself and with the zone around a vessel that
/// turns whole.
#[test]
fn a_swirl_between_cylinders_that_turn_dies_as_it_must() {
    let (rate, shape) = dying_swirl();
    let end = 1.2 / (NU * rate * rate);
    let left = (-1.2_f64).exp();
    let wall = format!("type rotatingWallVelocity; origin (0 0 0); axis (0 0 1); omega {TURN};");
    let still = "type noSlip;";
    for (zone, rotor, outer) in [
        (Some(turning("rotor", TURN, "")), still, 0.0),
        (Some(turning("all", TURN, "vessel")), still, 0.0),
        (Some(turning("all", TURN, "")), still, TURN),
        (None, wall.as_str(), 0.0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        rings(dir, EDGE, 1.0);
        case(dir, rotor, still, zone.as_deref());
        in_time(dir, end, 60, |c| {
            let r = c.x.hypot(c.y);
            let v = (exact(r, TURN, outer) + 0.5 * shape(r)) / r;
            Vec3::new(-c.y * v, c.x * v, 0.0)
        });
        let steps = pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
        let time = &steps.last().unwrap().time;
        let mesh = PolyMesh::read_case(dir).unwrap();
        let u = VectorField::read(dir.join(time).join("U")).unwrap();
        let u = u.internal.expand(mesh.n_cells()).unwrap();
        let mut worst: f64 = 0.0;
        for (c, u) in MeshGeometry::compute(&mesh).cell_centres.iter().zip(&u) {
            let r = c.x.hypot(c.y);
            let v = (c.x * u.y - c.y * u.x) / r;
            worst = worst.max((v - exact(r, TURN, outer) - 0.5 * left * shape(r)).abs());
        }
        assert!(worst < 4e-3, "{zone:?}: {worst}");
    }
}

/// What moves in a vessel that stands still is the same flow for who turns with a frame: the frame
/// sees it a quarter of a turn back when it has turned a quarter.
#[test]
fn a_flow_that_moves_is_the_same_from_a_frame_that_turns() {
    let still = "type noSlip;";
    let run = |omega: f64, zone: Option<String>| {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        rings(dir, EDGE, 1.0);
        case(dir, still, still, zone.as_deref());
        in_time(dir, PI / 2.0 / omega, 80, eddy);
        let steps = pimple::run(&Case::open(dir).unwrap(), |_| {}).unwrap();
        let time = &steps.last().unwrap().time;
        let mesh = PolyMesh::read_case(dir).unwrap();
        let u = VectorField::read(dir.join(time).join("U")).unwrap();
        let u = u.internal.expand(mesh.n_cells()).unwrap();
        let centres = MeshGeometry::compute(&mesh).cell_centres;
        centres.into_iter().zip(u).collect::<Vec<_>>()
    };
    let omega = 4.0;
    let known = run(omega, None);
    let seen = run(omega, Some(turning("all", omega, "rotor vessel")));
    let (mut apart, mut size, mut moved) = (0.0, 0.0, 0.0);
    for &(c, u) in &seen {
        // Where the frame is by then.
        let turned = |v: Vec3| Vec3::new(-v.y, v.x, v.z);
        let (at, u) = (turned(c), turned(u));
        let near = |p: Vec3| {
            let by = |a: &&(Vec3, Vec3)| (a.0 - p).norm();
            known.iter().min_by(|a, b| by(a).total_cmp(&by(b))).unwrap()
        };
        assert!((near(at).0 - at).norm() < 1e-9);
        apart += (near(at).1 - u).norm();
        moved += (turned(near(c).1) - u).norm();
        size += u.norm();
    }
    assert!(apart < 5e-3 * size, "{} of it", apart / size);
    assert!(moved > 0.2 * size, "it hardly moved: {}", moved / size);
}

/// Fluid and walls that all turn together have no friction, however the frame is told.
#[test]
fn a_cup_that_turns_with_all_that_is_in_it_turns_as_a_solid() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    rings(dir, EDGE, 1.0);
    let still = "type noSlip;";
    let frame = turning("all", TURN, "").replace("omega 2", "omega constant 2");
    case(dir, still, still, Some(&frame));
    let (flow, torque, _) = solve(dir);
    compare(&flow, TURN, TURN, 2e-3);
    assert!(torque.abs() < 2e-3 * exact_torque(), "{torque}");
}

#[test]
fn a_zone_that_cannot_turn_is_refused() {
    let still = "type noSlip;";
    let refused = |frames: &str, oval: f64, rotor: &str| {
        let dir = tempfile::tempdir().unwrap();
        rings(dir.path(), EDGE, oval);
        case(dir.path(), rotor, still, Some(frames));
        let case = Case::open(dir.path()).unwrap();
        simple::run(&case, |_| {}).unwrap_err().to_string()
    };
    let good = turning("rotor", TURN, "");
    for (frames, oval, says) in [
        (turning("stator", TURN, ""), 1.0, "no cell zone 'stator'"),
        (turning("rotor", TURN, "bottom"), 1.0, "no patch 'bottom'"),
        (good.replace("(0 0 1)", "(0 0 0)"), 1.0, "axis"),
        (good.replace("origin (0 0 0)", "origin 0"), 1.0, "origin"),
        (
            good.replace("omega 2", "omega table ((0 0) (1 2))"),
            1.0,
            "omega",
        ),
        (good.replace("cellZone rotor;", ""), 1.0, "cellZone"),
        (good.clone(), 1.6, "not round"),
        (turning("all", TURN, "vessel"), 1.6, "not round"),
        (
            format!("{good} {}", good.replace("MRF1", "MRF2")),
            1.0,
            "some of its cells",
        ),
    ] {
        let err = refused(&frames, oval, still);
        assert!(err.contains(says), "{err}");
    }
    let err = refused(&good, 1.0, "type zeroGradient;");
    assert!(err.contains("noSlip or fixedValue"), "{err}");
}
