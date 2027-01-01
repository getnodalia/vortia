// SPDX-License-Identifier: MIT OR Apache-2.0
//! Centrifugal wheels the way a user makes them: a case from `vortia-cases`, run by
//! `vortia-solvers` in a frame that turns with the blades and read by `vortia-post`, against
//! Euler's equation of the turbomachines and the balance of what the shaft gives.

use std::process::Command;

use vortia_cases::{Geometry, Impeller};
use vortia_post::{Case, RotorReport};

fn solve(wheel: &Impeller) -> RotorReport {
    solve_with_inlet(wheel).0
}

/// Runs the case, which must end on its own, and reads its rotor and the total pressure the fluid
/// comes in with, over that of the exit, in Pa.
fn solve_with_inlet(wheel: &Impeller) -> (RotorReport, f64) {
    let dir = tempfile::tempdir().expect("a folder");
    vortia_cases::create(dir.path(), &Geometry::Impeller(wheel.clone())).expect("it is written");
    let case = vortia_solvers::Case::open(dir.path()).expect("the solver opens it");
    let mut settled = false;
    vortia_solvers::run(&case, |line| {
        settled |= line.contains("SIMPLE solution settled") || line.contains("solution converged");
    })
    .expect("the run finishes");
    assert!(settled, "it did not settle");
    let case = Case::open(dir.path()).expect("the results open");
    let time = case.latest_time().expect("a time was written");
    let mut rotors = case
        .rotors(&time, Some(wheel.density))
        .expect("the rotor is read");
    assert_eq!(rotors.len(), 1);
    let openings = case.openings(&time).expect("the openings are read");
    let inlet = (openings.openings.iter())
        .find(|o| o.name == "inlet")
        .and_then(|o| o.total_pressure)
        .expect("the fluid comes in");
    (rotors.remove(0), inlet * wheel.density)
}

/// The pump wheel of the default case, coarse enough for a test.
fn pump() -> Impeller {
    Impeller {
        cells: 60,
        ..Impeller::default()
    }
}

/// What the wheel does to the fluid by Euler's equation, `u2 c_u2 / g`, with the slip of Wiesner
/// (1967).
fn euler_head(wheel: &Impeller) -> f64 {
    let angle = wheel.outlet_angle.to_radians();
    let tip = wheel.tip_speed();
    let slip = 1.0 - angle.sin().sqrt() / (wheel.blades as f64).powf(0.7);
    let out = wheel.flow / (std::f64::consts::PI * wheel.outlet_diameter * wheel.outlet_height);
    tip * (slip * tip - out / angle.tan()) / 9.806_65
}

#[test]
fn a_wheel_lifts_the_fluid_by_what_its_shaft_gives() {
    let wheel = pump();
    let rotor = solve(&wheel);
    let through = rotor.through.expect("the fluid goes through it");
    assert!(
        (through.flow / wheel.flow - 1.0).abs() < 1.0e-3,
        "{through:?}"
    );
    // The fluid comes in without turning: the torque over the flow is all the head it is given.
    let given = rotor.power() / (wheel.density * through.flow * 9.806_65);
    // The blades of this one guide the fluid better than the correlation says: by 7 % of the speed
    // of the wheel, which is 13 % of the head.
    let expected = euler_head(&wheel);
    assert!((given / expected - 1.0).abs() < 0.15, "{given} {expected}");
    let part = rotor.efficiency().expect("the wheel pushes");
    assert!((0.85..1.0).contains(&part), "{part}");
    assert!((through.head() / given - part).abs() < 1.0e-6);

    // The mirror image, which turns the other way.
    let back = solve(&Impeller {
        rpm: -wheel.rpm,
        ..wheel
    });
    assert!(back.speed > 0.0 && back.torque() > 0.0, "{back:?}");
    let ratio = back.torque() / rotor.torque();
    assert!((ratio - 1.0).abs() < 0.01, "{ratio}");
}

/// What leaves by one side of a passage comes in by the other, turned.
#[test]
fn one_passage_says_what_the_whole_wheel_does() {
    let all = solve(&pump());
    let one = solve(&Impeller {
        passage: true,
        ..pump()
    });
    assert_eq!((all.passages, one.passages), (1, pump().blades));
    let near = |a: f64, b: f64, most: f64| assert!((a / b - 1.0).abs() < most, "{a} {b}");
    near(one.torque(), all.torque(), 0.01);
    let [one, all] = [one, all].map(|r| r.through.expect("the fluid goes through it"));
    near(one.flow, all.flow, 1.0e-3);
    near(one.head(), all.head(), 0.01);
}

/// The flow a pressure drives through a wheel is the one that needs that pressure.
#[test]
fn a_wheel_finds_the_flow_of_the_pressure_it_is_given() {
    let mut wheel = pump();
    let (fixed, pressure) = solve_with_inlet(&wheel);
    let fixed = fixed.through.expect("the fluid goes through it");
    // Started from a flow a fifth too large.
    wheel.flow *= 1.2;
    wheel
        .set("inlet-pressure", pressure)
        .expect("it is a setting");
    let (driven, given) = solve_with_inlet(&wheel);
    assert!((given / pressure - 1.0).abs() < 0.01, "{given} {pressure}");
    let driven = driven.through.expect("the fluid goes through it");
    assert!(
        (driven.rise / fixed.rise - 1.0).abs() < 0.02,
        "{driven:?} {fixed:?}"
    );
    assert!(
        (driven.flow / fixed.flow - 1.0).abs() < 0.04,
        "{driven:?} {fixed:?}"
    );
}

#[test]
fn a_casing_takes_some_of_what_the_wheel_gives() {
    let mut wheel = pump();
    let alone = solve(&wheel).efficiency().expect("it pushes");
    wheel.set("casing", 1.0).expect("it has room");
    let housed = solve(&wheel).efficiency().expect("it pushes");
    assert!((0.8..alone).contains(&housed), "{housed} {alone}");
}

#[test]
fn a_wheel_made_and_read_in_the_terminal() {
    let vortia = |args: &[&str]| {
        let done = Command::new(env!("CARGO_BIN_EXE_vortia"))
            .args(args)
            .env("LANG", "en")
            .output()
            .expect("the program runs");
        let text = [done.stdout, done.stderr].concat();
        (
            done.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        )
    };
    let folder = tempfile::tempdir().expect("a folder");
    let path = |name: &str| folder.path().join(name).display().to_string();
    let fan = path("fan");
    let (made, said) = vortia(&["new", "impeller", &fan, "cells=40", "blades=5", "rpm=600"]);
    assert!(
        made && said.contains("5.97 m/s") && said.contains("whole=1"),
        "{said}"
    );
    assert!(said.contains("5 times in a turn"), "{said}");
    assert!(vortia(&["solve", &fan]).0);
    let (read, said) = vortia(&["rotor", &fan]);
    assert!(read, "{said}");
    for word in ["go through", "rises", "a head of", "hydraulic efficiency"] {
        assert!(said.contains(word), "{word}: {said}");
    }
    let (made, said) = vortia(&["new", "impeller", &path("no"), "casing-end=1"]);
    assert!(!made && said.contains("casing-end"), "{said}");
    let one = path("one");
    let (made, said) = vortia(&["new", "impeller", &one, "cells=40", "passage=1"]);
    assert!(made && said.contains("One part of 6"), "{said}");
    assert!(vortia(&["solve", &one]).0);
    let (read, said) = vortia(&["rotor", &one]);
    assert!(read && said.contains("one part of 6 is solved"), "{said}");
}
