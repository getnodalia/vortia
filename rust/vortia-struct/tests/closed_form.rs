// SPDX-License-Identifier: GPL-3.0-or-later
//! The solver against the closed-form results of structural analysis.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use vortia_struct::text::{parse, to_text};
use vortia_struct::{Error, Solution, solve};

const EI: f64 = 210e9 * 8356e-8;
const HEAD: &str = "material S355 e=210 fy=355\nsection S a=53.8 i=8356 h=300\n";

fn run(body: &str) -> (vortia_struct::Model, Solution) {
    let model = parse(&format!("{HEAD}{body}")).unwrap();
    let solution = solve(&model).unwrap();
    assert!(
        solution
            .residual
            .iter()
            .all(|r| r.abs() <= 1e-9 * solution.scale.max(1.0) * 10.0),
        "global equilibrium: residual {:?} against {}",
        solution.residual,
        solution.scale
    );
    (model, solution)
}

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!(
        (a - b).abs() <= rel * b.abs().max(1e-9),
        "{what}: {a} against {b}"
    );
}

#[test]
fn a_simply_supported_beam_under_a_uniform_load() {
    let (_, s) = run(
        "node A 0 0\nnode B 6 0\nmember AB A B\nsupport A pin\nsupport B roller\nload member AB udl w=-10\n",
    );
    for r in &s.reactions {
        close(r.f[1], 30e3, 1e-9, "reaction");
    }
    let m = &s.members[0];
    close(
        m.extremes.m_max.value,
        10e3 * 36.0 / 8.0,
        1e-6,
        "midspan moment",
    );
    close(m.extremes.m_max.at, 3.0, 1e-6, "where");
    let mid = m
        .diagram
        .x
        .iter()
        .position(|&x| (x - 3.0).abs() < 1e-9)
        .unwrap();
    close(
        m.diagram.defl[mid],
        -5.0 * 10e3 * 6.0_f64.powi(4) / (384.0 * EI),
        1e-4,
        "midspan deflection",
    );
    close(m.extremes.v_max.value, 30e3, 1e-9, "end shear");
    close(m.extremes.v_min.value, -30e3, 1e-9, "end shear");
}

#[test]
fn a_cantilever_with_a_tip_load() {
    let (_, s) =
        run("node A 0 0\nnode B 3 0\nmember AB A B\nsupport A fixed\nload node B fy=-20\n");
    let r = &s.reactions[0];
    close(r.f[1], 20e3, 1e-9, "reaction");
    close(r.f[2], 60e3, 1e-9, "fixing moment");
    close(
        s.displacements[1][1],
        -20e3 * 27.0 / (3.0 * EI),
        1e-9,
        "tip deflection",
    );
    close(
        s.displacements[1][2],
        -20e3 * 9.0 / (2.0 * EI),
        1e-9,
        "tip rotation",
    );
    close(
        s.members[0].extremes.m_min.value,
        -60e3,
        1e-9,
        "hogging moment at the wall",
    );
    close(
        s.members[0].diagram.defl.last().copied().unwrap(),
        -20e3 * 27.0 / (3.0 * EI),
        1e-6,
        "diagram meets the node",
    );
}

#[test]
fn a_fixed_fixed_beam_with_a_point_load_at_the_middle() {
    let (_, s) = run(
        "node A 0 0\nnode B 8 0\nmember AB A B\nsupport A fixed\nsupport B fixed\nload member AB point p=-40 a=4\n",
    );
    let m = &s.members[0];
    close(
        m.extremes.m_min.value,
        -40e3 * 8.0 / 8.0,
        1e-9,
        "end moment",
    );
    close(
        m.extremes.m_max.value,
        40e3 * 8.0 / 8.0,
        1e-9,
        "midspan moment",
    );
    close(
        m.extremes.defl.value,
        -40e3 * 512.0 / (192.0 * EI),
        1e-4,
        "deflection",
    );
    // The shear jumps at the load: two stations at the same position.
    let at: Vec<f64> = m.diagram.x.iter().copied().filter(|&x| x == 4.0).collect();
    assert_eq!(at.len(), 2);
}

#[test]
fn a_propped_cantilever_and_a_hinge_at_its_roller_agree() {
    let (_, a) = run(
        "node A 0 0\nnode B 5 0\nmember AB A B\nsupport A fixed\nsupport B roller\nload member AB udl w=-12\n",
    );
    close(
        a.reactions[1].f[1],
        3.0 * 12e3 * 5.0 / 8.0,
        1e-9,
        "prop reaction",
    );
    close(a.reactions[0].f[2], 12e3 * 25.0 / 8.0, 1e-9, "wall moment");
    let (_, b) = run(
        "node A 0 0\nnode B 5 0\nmember AB A B hinge=end\nsupport A fixed\nsupport B roller\nload member AB udl w=-12\n",
    );
    close(
        b.reactions[1].f[1],
        a.reactions[1].f[1],
        1e-9,
        "same prop reaction",
    );
    assert!(b.members[0].end_forces[5].abs() < 1e-6);
}

#[test]
fn a_two_span_continuous_beam_has_five_eighths_at_the_middle_support() {
    let (_, s) = run(
        "node A 0 0\nnode B 5 0\nnode C 10 0\nmember AB A B\nmember BC B C\nsupport A pin\nsupport B roller\nsupport C roller\nload member AB udl w=-10\nload member BC udl w=-10\n",
    );
    let w = 10e3;
    close(
        s.reactions[0].f[1],
        3.0 * w * 5.0 / 8.0,
        1e-9,
        "end reaction",
    );
    close(
        s.reactions[1].f[1],
        10.0 * w * 5.0 / 8.0,
        1e-9,
        "middle reaction",
    );
    close(
        s.members[0].extremes.m_min.value,
        -w * 25.0 / 8.0,
        1e-9,
        "moment over the support",
    );
}

#[test]
fn a_hinged_beam_carries_no_moment_at_its_hinge() {
    let (_, s) = run(
        "node A 0 0\nnode B 4 0\nnode C 8 0\nmember AB A B\nmember BC B C hinge=start\nsupport A fixed\nsupport C roller\nload member AB udl w=-5\nload member BC udl w=-5\n",
    );
    assert!(s.members[1].end_forces[2].abs() < 1e-6);
    assert!(
        s.members[0].end_forces[5].abs() < 1e-6,
        "the joint cannot carry the moment the hinge refuses"
    );
    assert!(
        s.members[0].end_forces[2].abs() > 1.0,
        "the fixed support does"
    );
}

#[test]
fn a_support_that_settles_makes_the_moment_six_ei_delta_over_l_squared() {
    let (_, s) =
        run("node A 0 0\nnode B 6 0\nmember AB A B\nsupport A fixed\nsupport B fixed dy=-10\n");
    let expected = 6.0 * EI * 0.010 / 36.0;
    close(
        s.members[0]
            .extremes
            .m_max
            .value
            .abs()
            .max(s.members[0].extremes.m_min.value.abs()),
        expected,
        1e-9,
        "settlement moment",
    );
}

#[test]
fn a_spring_support_takes_the_load_it_is_stiff_enough_for() {
    // A rigid-ish beam on a spring at one end and a pin at the other: the spring takes half.
    let (_, s) = run(
        "node A 0 0\nnode B 4 0\nmember AB A B\nsupport A pin\nsupport B ky=1e6\nload member AB udl w=-10\n",
    );
    close(s.reactions[1].f[1], 20e3, 1e-3, "spring force");
}

#[test]
fn a_triangular_truss_has_the_forces_of_the_method_of_joints() {
    let (_, s) = run(
        "node A 0 0\nnode B 4 0\nnode C 2 2\nmember AB A B truss\nmember AC A C truss\nmember BC B C truss\nsupport A pin\nsupport B roller\nload node C fy=-10\n",
    );
    close(
        s.members[0].extremes.n_max.value,
        5e3,
        1e-9,
        "chord in tension",
    );
    close(
        s.members[1].extremes.n_min.value,
        -10e3 / 2.0 / std::f64::consts::FRAC_1_SQRT_2,
        1e-9,
        "rafter in compression",
    );
    assert!(
        s.notes.iter().any(|n| n.contains("rotation")),
        "the free rotations of a truss are held and said so"
    );
}

#[test]
fn a_portal_frame_is_in_equilibrium_and_sways_with_the_load() {
    let (_, s) = run(
        "node A 0 0\nnode B 0 4\nnode C 6 4\nnode D 6 0\nmember AB A B\nmember BC B C\nmember CD C D\nsupport A fixed\nsupport D fixed\nload node B fx=20\nload member BC udl w=-10\n",
    );
    close(
        s.reactions[0].f[0] + s.reactions[1].f[0],
        -20e3,
        1e-9,
        "horizontal reactions",
    );
    close(
        s.reactions[0].f[1] + s.reactions[1].f[1],
        60e3,
        1e-9,
        "vertical reactions",
    );
    assert!(s.displacements[1][0] > 0.0 && s.displacements[2][0] > 0.0);
}

#[test]
fn a_mechanism_is_reported_where_it_is() {
    let model = parse(&format!("{HEAD}node A 0 0\nnode B 4 0\nnode C 8 0\nmember AB A B hinge=end\nmember BC B C hinge=start\nsupport A pin\nsupport C pin\n")).unwrap();
    match solve(&model) {
        Err(Error::Mechanism(what)) => assert!(what.contains("not stable"), "{what}"),
        other => panic!("expected a mechanism, got {other:?}"),
    }
    let loose = parse(&format!("{HEAD}node A 0 0\nnode B 4 0\nmember AB A B\n")).unwrap();
    assert!(matches!(solve(&loose), Err(Error::Mechanism(_))));
}

#[test]
fn a_model_survives_being_written_and_read_again() {
    let body = "node A 0 0\nnode B 5 0\nmember AB A B hinge=end\nsupport A fixed\nsupport B roller\nload member AB trap w1=-5 w2=-15 from=1 to=4\nload member AB point p=-8 a=2\nload member AB moment m=3 a=3\n";
    let (model, first) = run(body);
    let again = parse(&to_text(&model)).unwrap();
    let second = solve(&again).unwrap();
    for (a, b) in first.reactions.iter().zip(&second.reactions) {
        for d in 0..3 {
            close(a.f[d], b.f[d], 1e-9, "reaction after a round trip");
        }
    }
}

#[test]
fn partial_and_triangular_loads_balance() {
    let (_, s) = run(
        "node A 0 0\nnode B 6 0\nmember AB A B\nsupport A pin\nsupport B roller\nload member AB trap w1=0 w2=-12 from=0 to=6\n",
    );
    close(
        s.reactions[0].f[1],
        12e3 * 6.0 / 2.0 / 3.0,
        1e-9,
        "triangular load, near end",
    );
    close(
        s.reactions[1].f[1],
        12e3 * 6.0 / 2.0 * 2.0 / 3.0,
        1e-9,
        "triangular load, far end",
    );
    close(
        s.members[0].extremes.m_max.value,
        12e3 * 36.0 / (9.0 * 3.0_f64.sqrt()),
        1e-4,
        "maximum moment of a triangular load",
    );
}

#[test]
fn hostile_text_is_refused_not_panicked_on() {
    for text in [
        "",
        "node A 0 0",
        "node A x y",
        "member AB A B",
        &format!("{HEAD}node A 0 0\nmember AB A B"),
        &format!("{HEAD}node A 0 0\nnode B 0 0\nmember AB A B"),
        &format!("{HEAD}node A 0 0\nnode B 1 0\nmember AB A B\nload member AB udl w=nan"),
        &format!("{HEAD}node A 0 0\nnode B 1 0\nmember AB A B\nload member AB point p=1 a=5"),
        &format!("{HEAD}node A 0 0\nnode B 1 0\nmember AB A B truss\nload member AB udl w=1"),
        &format!("{HEAD}node A 1e300 0\nnode B 1 0\nmember AB A B"),
        "material X e=-5\nsection S rect b=0 h=0",
        "frobnicate everything",
        "load node Z fy=1",
        "support Q pin",
    ] {
        let parsed = parse(text);
        if let Ok(model) = parsed {
            let _ = solve(&model);
        }
    }
}
