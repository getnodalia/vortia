// SPDX-License-Identifier: MIT OR Apache-2.0
//! Stirred tanks the way a user makes them: a case from `vortia-cases`, run by `vortia-solvers`
//! in a frame that turns with the blades and read by `vortia-post`, against the exact flow
//! between two cylinders and the balance of angular momentum.

use std::path::Path;
use std::process::Command;

use vortia_cases::{Geometry, StirredTank};
use vortia_post::{Case, RotorReport};

/// Runs the case, which must end on its own, and reads its rotor.
fn solve(tank: &StirredTank) -> RotorReport {
    let dir = tempfile::tempdir().expect("a folder");
    vortia_cases::create(dir.path(), &Geometry::StirredTank(tank.clone())).expect("it is written");
    let case = vortia_solvers::Case::open(dir.path()).expect("the solver opens it");
    let mut settled = false;
    vortia_solvers::run(&case, |line| {
        settled |= line.contains("SIMPLE solution settled") || line.contains("solution converged");
    })
    .expect("the run finishes");
    assert!(settled, "it did not settle");
    let case = Case::open(dir.path()).expect("the results open");
    let time = case.latest_time().expect("a time was written");
    let mut rotors = case.rotors(&time, None).expect("the rotor is read");
    assert_eq!(rotors.len(), 1);
    rotors.remove(0)
}

/// A tank at the Reynolds number `re`, small enough for a test.
fn at(re: f64) -> StirredTank {
    let mut tank = StirredTank {
        cells: 60,
        ..StirredTank::default()
    };
    tank.viscosity *= tank.reynolds() / re;
    tank
}

#[test]
fn a_smooth_rotor_takes_the_exact_torque_of_two_cylinders() {
    let mut tank = at(20.0);
    (tank.blades, tank.baffles) = (0, 0);
    let rotor = solve(&tank);
    // 4 pi mu omega a^2 b^2 / (b^2 - a^2), for each metre of the cylinders.
    let (a, b) = (0.5 * tank.rotor_diameter, 0.5 * tank.tank_diameter);
    let exact =
        4.0 * std::f64::consts::PI * tank.viscosity * tank.density * tank.omega() * (a * b).powi(2)
            / (b * b - a * a);
    assert!((rotor.torque() / exact - 1.0).abs() < 0.02, "{rotor:?}");
    let told = rotor.exact.expect("two smooth cylinders are known exactly");
    assert!((told / exact - 1.0).abs() < 1.0e-3, "{told} {exact}");
    let off = rotor.imbalance().expect("the tank is closed");
    assert!(off.abs() < 0.03, "{off}");
    assert!((rotor.power() / (rotor.torque() * tank.omega()) - 1.0).abs() < 1.0e-9);
    assert!((rotor.reynolds().expect("it has a viscosity") / 20.0 - 1.0).abs() < 1.0e-6);
}

/// Six blades and four baffles are twice the same half.
#[test]
fn half_a_tank_says_what_the_whole_one_does() {
    let mut tank = at(80.0);
    let all = solve(&tank);
    tank.passage = true;
    let half = solve(&tank);
    assert_eq!((all.passages, half.passages), (1, 2));
    let ratio = half.torque() / all.torque();
    assert!((ratio - 1.0).abs() < 0.01, "{ratio}");
    let off = half.imbalance().expect("the tank is closed");
    assert!(off.abs() < 0.08, "{off}");
}

#[test]
fn blades_and_baffles_balance_and_do_not_mind_which_way_they_turn() {
    let mut tank = at(80.0);
    let rotor = solve(&tank);
    let off = rotor.imbalance().expect("the tank is closed");
    assert!(off.abs() < 0.08, "{off}");
    assert!(rotor.exact.is_none());
    // The blades push the fluid: most of the torque is pressure.
    let turning = &rotor.turning[0];
    assert!(
        turning.pressure.abs() > turning.friction.abs(),
        "{turning:?}"
    );

    tank.rpm = -tank.rpm;
    let back = solve(&tank);
    // Speed and torque are told in the sense the rotor turns.
    assert!(back.speed > 0.0 && back.torque() > 0.0, "{back:?}");
    let ratio = back.torque() / rotor.torque();
    assert!((ratio - 1.0).abs() < 0.01, "{ratio}");
    assert!((back.power() / rotor.power() - 1.0).abs() < 0.01);
}

#[test]
fn a_turbulent_tank_ends_when_the_mean_of_its_torque_is_steady() {
    let rotor = solve(&StirredTank {
        cells: 60,
        ..StirredTank::default()
    });
    let swing = rotor.swinging.expect("its forces were recorded");
    assert!(
        swing.least <= swing.mean && swing.mean <= swing.most,
        "{swing:?}"
    );
    assert!(
        (rotor.torque() - swing.mean).abs() < 1.0e-9 * swing.mean,
        "{rotor:?}"
    );
    assert!(rotor.imbalance().expect("the tank is closed").abs() < 0.1);
}

/// A turbine of its usual proportions takes between 4.2 and 6 on a fine mesh; this one is coarse,
/// and reads less. The section of the same tank takes less than 1.
#[test]
fn a_whole_tank_takes_the_power_of_a_turbine_and_its_walls_hold_it() {
    let mut tank = StirredTank::default();
    tank.set_whole(true);
    (tank.cells, tank.y_plus) = (24, 100.0);
    let rotor = solve(&tank);
    let number = rotor.power_number().expect("it turns in a known fluid");
    assert!((3.2..5.5).contains(&number), "{number}");
    let off = rotor.imbalance().expect("the tank is closed");
    assert!(off.abs() < 0.1, "{off}");
}

#[test]
fn a_tank_made_and_read_in_the_terminal() {
    let vortia = |args: &[&str]| {
        let done = Command::new(env!("CARGO_BIN_EXE_vortia"))
            .args(args)
            .env("LANG", "en")
            .output()
            .expect("the program runs");
        let text = [done.stdout, done.stderr].concat();
        let text = String::from_utf8_lossy(&text).into_owned();
        (done.status.success(), text)
    };
    let folder = tempfile::tempdir().expect("a folder");
    let path = |name: &str| folder.path().join(name).display().to_string();
    let tank = path("tank");
    let (made, said) = vortia(&[
        "new",
        "stirred-tank",
        &tank,
        "cells=40",
        "viscosity=2e-4",
        "blades=4",
        "baffles=3",
    ]);
    assert!(
        made && said.contains("laminar") && said.contains("whole one"),
        "{said}"
    );
    let (read, said) = vortia(&["rotor", &tank]);
    assert!(!read && said.contains("solve it first"), "{said}");
    assert!(vortia(&["solve", &tank]).0);
    let table = path("rotor.csv");
    let (read, said) = vortia(&["rotor", &tank, "-csv", &table]);
    assert!(read, "{said}");
    for word in ["torque", "power number", "stands still"] {
        assert!(said.contains(word), "{word}: {said}");
    }
    let table = std::fs::read_to_string(Path::new(&table)).expect("the table is written");
    assert_eq!(table.lines().count(), 4, "{table}");
    let (read, said) = vortia(&["rotor", &tank, "-density", "0"]);
    assert!(!read && said.contains("positive"), "{said}");
    assert!(!vortia(&["rotor", &tank, "-density", "water"]).0);

    let still = path("cavity");
    assert!(vortia(&["new", "cavity", &still, "cells=8"]).0);
    assert!(vortia(&["solve", &still]).0);
    let (read, said) = vortia(&["rotor", &still]);
    assert!(!read && said.contains("nothing turns"), "{said}");
}
