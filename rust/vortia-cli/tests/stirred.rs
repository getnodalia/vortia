// SPDX-License-Identifier: MIT OR Apache-2.0
//! Stirred tanks the way a user makes them: a case from `vortia-cases`, run by `vortia-solvers`
//! in a frame that turns with the blades and read by `vortia-post`, against the exact flow
//! between two cylinders and the balance of angular momentum.

use std::path::Path;
use std::process::Command;

use vortia_cases::{Geometry, Moving, StirredTank};
use vortia_core::Vec3;
use vortia_fields::{Data, Field};
use vortia_post::{Case, Over, RotorReport, Way};

/// Runs the case, which must end on its own.
fn solved(tank: &StirredTank) -> (tempfile::TempDir, Case, String) {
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
    (dir, case, time)
}

/// The one rotor of a case.
fn rotor(case: &Case, time: &str) -> RotorReport {
    let mut rotors = case.rotors(time, None).expect("the rotor is read");
    assert_eq!(rotors.len(), 1);
    rotors.remove(0)
}

/// Runs the case and reads its rotor.
fn solve(tank: &StirredTank) -> RotorReport {
    let (_dir, case, time) = solved(tank);
    rotor(&case, &time)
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

/// The tank of Alonzo-García et al. (2019), on a coarse mesh. They measured a power number of 1.26
/// and a flow number of 0.82, downwards.
#[test]
fn pitched_blades_push_as_much_as_measured_and_to_the_side_they_look() {
    let mut tank = StirredTank::default();
    tank.set_whole(true);
    tank.set_pitched(true);
    for (name, value) in [
        ("tank-diameter", 0.25),
        ("rotor-diameter", 0.25 / 3.0),
        ("blade-thickness", 0.0015),
        ("blade-height", 0.0202),
        ("baffle-width", 0.025),
        ("baffle-thickness", 0.0035),
        ("rpm", 500.0),
        ("cells", 24.0),
        ("y-plus", 100.0),
        ("passage", 1.0),
    ] {
        tank.set(name, value).expect("a tank has it");
    }
    let down = solve(&tank);
    let (power, flow) = (down.power_number(), down.flow_number());
    let near = |v: Option<f64>, measured: f64, part: f64| {
        let v = v.expect("it is a whole turbine");
        assert!((v / measured - 1.0).abs() < part, "{v} {measured}");
    };
    near(power, 1.26, 0.15);
    near(flow, 0.82, 0.15);
    assert_eq!(down.pumped.map(|p| p.way), Some(Way::Down));

    // The other way round, and leaning the other way: the liquid goes up.
    tank.rpm = -tank.rpm;
    tank.set("blade-pitch", -45.0).expect("a whole tank has it");
    let dir = tempfile::tempdir().expect("a folder");
    vortia_cases::create(dir.path(), &Geometry::StirredTank(tank)).expect("it is written");
    let control = dir.path().join("system/controlDict");
    let text = std::fs::read_to_string(&control).expect("it has one");
    // Soon enough to see which way the liquid goes.
    let soon: Vec<&str> = (text.lines())
        .map(|l| match l.split_whitespace().next() {
            Some("endTime") => "endTime 60;",
            Some("writeInterval") => "writeInterval 60;",
            _ => l,
        })
        .collect();
    std::fs::write(&control, soon.join("\n")).expect("it is written");
    let case = vortia_solvers::Case::open(dir.path()).expect("the solver opens it");
    vortia_solvers::run(&case, |_| {}).expect("the run finishes");
    let case = Case::open(dir.path()).expect("the results open");
    let up = case
        .rotors("60", None)
        .expect("the rotor is read")
        .remove(0);
    assert_eq!(up.pumped.map(|p| p.way), Some(Way::Up));
    assert!(up.torque() > 0.0);
}

/// A turbine of its usual proportions takes between 4.2 and 6 on a fine mesh; this one is coarse,
/// and reads less. The section of the same tank takes less than 1. On average around the axis what
/// leaves its blades goes at 0.5 to 0.98 of the speed of their tips in the measurements of seven
/// authors that chapter 4 of A. Rammohan's thesis gathers.
#[test]
fn a_whole_tank_takes_the_power_of_a_turbine_and_its_walls_hold_it() {
    let mut tank = StirredTank::default();
    tank.set_whole(true);
    (tank.cells, tank.y_plus) = (24, 100.0);
    let (_dir, case, time) = solved(&tank);
    let rotor = rotor(&case, &time);
    let number = rotor.power_number().expect("it turns in a known fluid");
    assert!((3.2..5.5).contains(&number), "{number}");
    let off = rotor.imbalance().expect("the tank is closed");
    assert!(off.abs() < 0.1, "{off}");

    let (radius, level) = (0.5 * tank.rotor_diameter, tank.tank_diameter / 3.0);
    let on = |z: f64| Vec3::new(1.1 * radius, 0.0, z);
    let jet = case
        .around_axis(&time, "U", on(level - 0.03), on(level + 0.03), 31)
        .expect("the tank has an axis");
    let peak = (jet.rings.iter())
        .max_by(|a, b| a.value[0].total_cmp(&b.value[0]))
        .expect("there is fluid");
    let speed = peak.value[0] / (tank.omega() * radius);
    assert!((0.5..0.98).contains(&speed), "{speed}");
    assert!((peak.height - level).abs() < 0.01, "{peak:?}");
    // Away from the blades it comes back towards them, or stands.
    assert!(jet.rings[0].value[0] < 0.1 * peak.value[0], "{jet:?}");
}

/// The blades go past the baffles in time, starting from the steady flow of the same tank: where
/// inertia counts for little, the mean of a turn is what the blades take standing still.
#[test]
fn blades_that_go_past_the_baffles_take_what_they_do_standing_still() {
    let folder = tempfile::tempdir().expect("a folder");
    let [still, moving] = ["still", "moving"].map(|name| folder.path().join(name));
    let mut tank = at(40.0);
    let run = |dir: &Path, tank: &StirredTank| {
        let case = vortia_solvers::Case::open(dir).expect("the solver opens it");
        vortia_solvers::run(&case, |_| {}).expect("the run finishes");
        let case = Case::open(dir).expect("the results open");
        let time = case.latest_time().expect("a time was written");
        let case = Case::open_at(dir, &time).expect("the mesh is where it was left");
        let rotor = case.rotors(&time, None).expect("the rotor is read");
        assert_eq!(rotor.len(), 1, "{tank:?}");
        (rotor.into_iter().next().expect("one"), case, time)
    };
    let create = |dir: &Path, tank: &StirredTank| {
        vortia_cases::create(dir, &Geometry::StirredTank(tank.clone())).expect("it is written");
    };
    create(&still, &tank);
    let (steady, ..) = run(&still, &tank);

    tank.moving = Some(Moving {
        revolutions: 1.25,
        faces: 2,
    });
    create(&moving, &tank);
    let done = vortia_post::carry(&still, None, &moving).expect("it starts from the other");
    assert_eq!(done.fields, ["U", "p"]);
    assert!(done.outside * 50 < done.cells, "{done:?}");
    let (turned, case, time) = run(&moving, &tank);
    let swing = turned.swinging.expect("its forces were recorded");
    assert_eq!(swing.over, Over::Turn);
    let ratio = turned.torque() / steady.torque();
    assert!((ratio - 1.0).abs() < 0.015, "{ratio}");
    assert!((turned.speed / steady.speed - 1.0).abs() < 1.0e-9);

    // The same face of a blade, where it is now and where it was drawn.
    let drawn = Case::open(&moving).expect("it opens");
    let patch = case.mesh().patch("rotor").expect("it has blades");
    let angle = |case: &Case, face: usize| {
        let at = case.geometry().face_centres[face];
        at.y.atan2(at.x).to_degrees()
    };
    // 120 rpm are 720 degrees a second.
    let gone = 720.0 * time.parse::<f64>().expect("a time");
    for face in patch.start..patch.start + patch.size {
        let off = (angle(&case, face) - angle(&drawn, face) - gone).rem_euclid(360.0);
        assert!(off.min(360.0 - off) < 1.0e-3, "{off} past {gone}");
    }

    let again = vortia_post::carry(&still, None, &moving).expect_err("it is solved");
    assert!(again.to_string().contains("already solved"), "{again}");
}

/// A flow known at every point, with a part that comes and goes around the axis and adds up to
/// nothing: its means are what was put there, of half a tank as of a whole one.
#[test]
fn the_mean_around_the_axis_is_that_of_every_angle() {
    let mut tank = StirredTank::default();
    tank.set_whole(true);
    (tank.cells, tank.y_plus) = (24, 100.0);
    for passage in [false, true] {
        tank.passage = passage;
        let dir = tempfile::tempdir().expect("a folder");
        vortia_cases::create(dir.path(), &Geometry::StirredTank(tank.clone())).expect("it is made");
        let case = Case::open(dir.path()).expect("it opens");
        let mut flow = Field::<Vec3>::read(dir.path().join("0/U")).expect("it has a flow");
        let at = |c: &Vec3| {
            let r = c.x.hypot(c.y);
            let out = Vec3::new(c.x / r, c.y / r, 0.0);
            let wave = (2.0 * c.y.atan2(c.x)).cos();
            out * (c.z + wave) + Vec3::new(-out.y, out.x, 0.0) * (3.0 * r) + Vec3::new(0.0, 0.0, -r)
        };
        let centres = &case.geometry().cell_centres;
        flow.internal = Data::NonUniform(centres.iter().map(at).collect());
        flow.write(dir.path(), "1").expect("it is written");

        // On a line that goes up from a point at 0.08 of the axis, wherever around it.
        let (radius, high) = (0.08, 0.35);
        let on = |z: f64| Vec3::new(-0.064, 0.048, z);
        let means = case
            .around_axis("1", "U", on(0.0), on(high), 8)
            .expect("the tank has an axis");
        for ring in &means.rings[1..6] {
            let [out, around, along] = ring.value[..] else {
                panic!("{ring:?}");
            };
            // As far off as half a cell.
            let near = |a: f64, b: f64| (a - b).abs() < 0.012;
            assert!((ring.radius - radius).abs() < 1.0e-12, "{ring:?}");
            assert!(near(out, ring.height), "{passage}: {ring:?}");
            assert!(near(around, 3.0 * radius), "{passage}: {ring:?}");
            assert!(near(along, -radius), "{passage}: {ring:?}");
        }
        // Past the surface there is nothing, and the table says so.
        assert!(means.rings[7].value.is_empty());
        let table = means.csv("U");
        assert!(table.starts_with("distance,radius,height,U_radial,U_around,U_axial\n"));
        assert!(table.ends_with("e-1,,,\n"), "{table}");
    }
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
    let (read, said) = vortia(&[
        "around", &tank, "p", "0.08", "0", "0", "0.09", "0", "0", "2",
    ]);
    assert!(
        read && said.starts_with("distance,radius,height,p\n") && !said.ends_with(",\n"),
        "{said}"
    );
    let line = ["0.08", "0", "0", "0.09", "0"];
    let asked = [&["around", &tank, "U"], &line[..], &["up", "2"]].concat();
    assert!(!vortia(&asked).0);

    let moving = path("moving");
    let (made, said) = vortia(&[
        "new",
        "stirred-tank",
        &moving,
        "cells=40",
        "viscosity=2e-4",
        "blades=4",
        "baffles=3",
        "revolutions=0.05",
    ]);
    assert!(made && said.contains("mapfields"), "{said}");
    let (carried, said) = vortia(&["mapfields", &tank, &moving]);
    assert!(
        carried && said.contains("U, p in") && said.ends_with('\n'),
        "{said}"
    );
    assert!(vortia(&["solve", &moving]).0);
    let (read, said) = vortia(&["rotor", &moving]);
    assert!(read && said.contains("torque"), "{said}");
    let (carried, said) = vortia(&["mapfields", &tank, &moving]);
    assert!(!carried && said.contains("already solved"), "{said}");

    let still = path("cavity");
    assert!(vortia(&["new", "cavity", &still, "cells=8"]).0);
    assert!(vortia(&["solve", &still]).0);
    let (read, said) = vortia(&["rotor", &still]);
    assert!(!read && said.contains("nothing turns"), "{said}");
    let (read, said) = vortia(&["around", &still, "U", "0", "0", "0", "0.01", "0", "0", "2"]);
    assert!(!read && said.contains("no axis"), "{said}");
}
