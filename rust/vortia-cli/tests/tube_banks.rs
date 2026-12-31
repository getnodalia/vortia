//! Banks of tubes the way a user makes them: a case from `vortia-cases`, run by `vortia-solvers`
//! and read by `vortia-post`, against the numerical study of Beale and Spalding (Transactions of
//! the CSME 22, 1998) in laminar flow and the correlations of heat exchangers in turbulent flow.

use std::path::Path;
use std::process::Command;

use vortia_cases::{Geometry, InTime, TubeArrangement, TubeBank, TubeWall};
use vortia_post::{Case, FieldValues, TubeBankRead, TubeBankReport, TubePoint};

/// Runs the case and reads it; it must settle on its own.
fn solve_in(dir: &Path, bank: &TubeBank) -> TubeBankReport {
    vortia_cases::create(dir, &Geometry::TubeBank(bank.clone())).expect("the bank is written");
    let case = vortia_solvers::Case::open(dir).expect("the solver opens it");
    let mut settled = false;
    vortia_solvers::run(&case, |line| settled |= line.contains("solution converged"))
        .expect("the run finishes");
    assert!(settled || bank.in_time.is_some(), "it did not settle");
    let case = Case::open(dir).expect("the results open");
    let time = case.latest_time().expect("a time was written");
    let tubes = case.tube_bank_wall().expect("it is a bank of tubes");
    case.tube_bank(&time, tubes).expect("the bank is read")
}

fn solve(bank: &TubeBank) -> TubeBankReport {
    let dir = tempfile::tempdir().expect("a folder");
    solve_in(dir.path(), bank)
}

#[track_caller]
fn near(what: &str, found: f64, reference: f64, percent: f64) {
    let off = 100.0 * (found / reference - 1.0);
    assert!(
        off.abs() < percent,
        "{what}: {found} is {off:+.2} % from {reference}"
    );
}

/// A bank at the Reynolds number `re` on the speed between the tubes, with the pitches in
/// diameters and a mesh coarse enough for a test.
fn at(arrangement: TubeArrangement, re: f64, pitches: (f64, f64)) -> TubeBank {
    let mut bank = TubeBank::new(arrangement);
    bank.transverse_pitch = pitches.0 * bank.diameter;
    bank.longitudinal_pitch = pitches.1 * bank.diameter;
    bank.cells_around = 64;
    bank.speed *= re / bank.reynolds();
    bank
}

/// Where a quantity is greatest around the first tube, and how much it is.
fn greatest(report: &TubeBankReport, what: impl Fn(&TubePoint) -> f64) -> (f64, f64) {
    report
        .points
        .iter()
        .filter(|p| p.row == 0)
        .map(|p| (p.angle, what(p)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .expect("the tube has faces")
}

#[test]
fn a_laminar_bank_drags_and_heats_where_the_published_one_does() {
    // A square bank of 1.5 diameters turned by 45°.
    let (across, along) = (1.5 * 2.0_f64.sqrt(), 1.5 / 2.0_f64.sqrt());
    let turned = solve(&at(TubeArrangement::Staggered, 100.0, (across, along)));
    let (angle, friction) = greatest(&turned, |p| p.friction);
    assert!((angle - 45.0).abs() < 4.0, "{angle}");
    near("the friction", friction, 0.6, 7.0);
    assert!(turned.staggered && turned.rows == 2);
    near("Re", turned.reynolds, 100.0, 0.5);

    // The same square bank with the flow along its rows, and a fluid of Prandtl number 1.
    let mut square = at(TubeArrangement::InLine, 30.0, (1.5, 1.5));
    square.prandtl = 1.0;
    let square = solve(&square);
    let mean = {
        let all: Vec<f64> = square.points.iter().filter_map(|p| p.nusselt).collect();
        all.iter().sum::<f64>() / all.len() as f64
    };
    let (angle, heat) = greatest(&square, |p| p.nusselt.unwrap_or(0.0));
    assert!((angle - 70.0).abs() < 4.0, "{angle}");
    near("the greatest heat over the mean", heat / mean, 1.8, 7.0);
    assert!(!square.staggered && square.rows == 1);
}

#[test]
fn every_row_of_a_bank_is_the_same_and_the_heat_adds_up() {
    let mut bank = at(TubeArrangement::Staggered, 100.0, (2.0, 2.0));
    bank.cells_around = 96;
    let held = solve(&bank);
    let (first, second): (Vec<&TubePoint>, Vec<&TubePoint>) =
        held.points.iter().partition(|p| p.row == 0);
    assert_eq!(first.len(), second.len());
    for (a, b) in first.iter().zip(&second) {
        assert!((a.angle - b.angle).abs() < 1.0e-6);
        assert!((a.friction - b.friction).abs() < 1.0e-3, "{a:?} {b:?}");
        let (a, b) = (a.nusselt.unwrap(), b.nusselt.unwrap());
        assert!((a - b).abs() < 1.0e-2 * b.abs(), "{a} {b}");
    }
    // This is Fluent's tutorial, which prints no numbers; on finer meshes it tends to 10.5.
    let heat = held.heat.expect("it carries heat");
    near("Nu", heat.nusselt, 10.5, 4.0);
    assert!(heat.isothermal && heat.bulk.1 > heat.bulk.0);

    // With a fixed heat flux the fluid warms by what the tubes give it.
    let q = 2000.0;
    bank.wall = TubeWall::HeatFlux(q);
    let flux = solve(&bank);
    let heat = flux.heat.expect("it carries heat");
    let tubes = std::f64::consts::PI * bank.diameter;
    let rise = q * tubes / (bank.rho_cp * bank.speed * 0.5 * bank.transverse_pitch);
    near("the rise", heat.bulk.1 - heat.bulk.0, rise, 0.2);
    assert!(!heat.isothermal);
}

#[test]
fn a_flow_too_slow_to_carry_its_heat_far_still_settles() {
    // Almost all the heat is taken in one period and what is left travels by conduction as much as
    // with the flow: taking each new ratio whole swung between two states for ever.
    let mut bank = at(TubeArrangement::InLine, 10.0, (1.5, 1.5));
    bank.prandtl = 1.0;
    let report = solve(&bank);
    let heat = report.heat.expect("it carries heat");
    assert!(heat.bulk.1 < heat.wall_temperature && heat.nusselt > 1.0);
    let csv = report.csv();
    assert_eq!(csv.lines().count(), report.points.len() + 1);
    assert!(csv.lines().all(|l| l.split(',').count() == 5));
}

#[test]
fn a_turbulent_bank_follows_the_correlations_and_can_be_read_back() {
    let bank = at(TubeArrangement::Staggered, 1.0e4, (2.0, 2.0));
    let dir = tempfile::tempdir().expect("a folder");
    let report = solve_in(dir.path(), &bank);
    let known = vortia_eng::tube_bank::tube_bank(
        report.reynolds,
        bank.prandtl,
        report.pitch_ratios(),
        report.staggered,
    );
    let heat = report.heat.expect("it carries heat");
    near("Nu", heat.nusselt, known.zukauskas.expect("in range"), 20.0);
    near(
        "the pressure drop",
        report.pressure_drop,
        known.pressure.expect("in range"),
        15.0,
    );
    assert!(report.y_plus < 2.0, "{}", report.y_plus);
    // What is written on the periodic sides can be read again.
    let case = Case::open(dir.path()).expect("the results open");
    let time = case.latest_time().expect("a time was written");
    assert!(matches!(
        case.field(&time, "alphat"),
        Ok(FieldValues::Scalar(_))
    ));
}

#[test]
fn a_flow_that_does_not_swing_gives_the_same_in_time() {
    // At this Reynolds number the flow is steady, and whole tubes, two rows of them, the forces
    // and the heat of each step and the means over time have to end at the same numbers.
    for (arrangement, wall) in [
        (TubeArrangement::InLine, TubeWall::Temperature(400.0)),
        (TubeArrangement::Staggered, TubeWall::HeatFlux(500.0)),
    ] {
        let mut bank = at(arrangement, 30.0, (1.5, 1.5));
        bank.prandtl = 1.0;
        bank.cells_around = 32;
        bank.wall = wall;
        let steady = solve(&bank);
        assert_eq!(steady.read, TubeBankRead::Steady);
        bank.in_time = Some(InTime {
            duration: Some(150.0 * bank.diameter / bank.greatest_speed()),
            ..InTime::default()
        });
        let averaged = solve(&bank);
        let TubeBankRead::Mean(time) = averaged.read else {
            panic!("{:?}", averaged.read);
        };
        near("the time", time, 0.6 * bank.duration().unwrap(), 1.0);
        assert_eq!((averaged.rows, averaged.staggered), (2, steady.staggered));
        near("Re", averaged.reynolds, steady.reynolds, 0.1);
        near(
            "the drop",
            averaged.pressure_drop,
            steady.pressure_drop,
            0.5,
        );
        let heat = |r: &TubeBankReport| r.heat.expect("it carries heat");
        near("Nu", heat(&averaged).nusselt, heat(&steady).nusselt, 0.5);
        // What the fluid of a row takes, as a share of what it could when the tubes are held.
        let taken = |r: &TubeBankReport| {
            let (h, rows) = (heat(r), r.rows as f64);
            if h.isothermal {
                let left = (h.wall_temperature - h.bulk.1) / (h.wall_temperature - h.bulk.0);
                left.powf(1.0 / rows)
            } else {
                (h.bulk.1 - h.bulk.0) / rows
            }
        };
        // The heat is the last to settle.
        near("the heat taken", taken(&averaged), taken(&steady), 1.0);
        // Both halves of a tube are one line.
        for row in 0..2 {
            let angles = |r: &TubeBankReport, row| {
                let points = r.points.iter().filter(move |p| p.row == row);
                points.map(|p| p.angle).collect::<Vec<_>>()
            };
            let (found, expected) = (angles(&averaged, row), angles(&steady, 0));
            assert_eq!(found.len(), expected.len());
            for (a, b) in found.iter().zip(&expected) {
                assert!((a - b).abs() < 1.0e-6, "{a} {b}");
            }
        }
    }
}

#[test]
fn the_command_says_what_a_bank_gives_and_refuses_what_is_not_one() {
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
    let bank = path("bank");
    let (made, said) = vortia(&["new", "tube-bank-inline", &bank, "cells-around=32"]);
    assert!(made && said.contains("half of what is measured"), "{said}");
    let (read, said) = vortia(&["tube-bank", &bank]);
    assert!(!read && said.contains("solve it first"), "{said}");
    assert!(vortia(&["solve", &bank]).0);
    let table = path("around.csv");
    let (read, said) = vortia(&["tube-bank", &bank, "-csv", &table]);
    assert!(read, "{said}");
    for word in ["in line", "Nu ", "Zukauskas", "ESDU", "Gaddis"] {
        assert!(said.contains(word), "{word}: {said}");
    }
    assert!(Path::new(&table).is_file());

    // One followed in time says so, and that it has no means yet.
    let swinging = path("swinging");
    let short = ["unsteady=1", "duration=0.5", "cells-around=32"];
    let (made, said) = vortia(&[&["new", "tube-bank-inline", &swinging], &short[..]].concat());
    assert!(made && said.contains("follows 0.5"), "{said}");
    assert!(!said.contains("half of what is measured"), "{said}");
    assert!(vortia(&["solve", &swinging]).0);
    let (read, said) = vortia(&["tube-bank", &swinging]);
    assert!(read && said.contains("Mean over 0.3"), "{said}");
    let (read, said) = vortia(&["tube-bank", &swinging, "0.0125"]);
    assert!(read && said.contains("one moment"), "{said}");

    // Fast enough, time does not mend it either.
    let fast = ["unsteady=1", "speed=5", "cells-around=32"];
    let (made, said) = vortia(&[&["new", "tube-bank-inline", &path("fast")], &fast[..]].concat());
    assert!(made && said.contains("a third low"), "{said}");

    let cavity = path("cavity");
    assert!(vortia(&["new", "cavity", &cavity, "cells=8"]).0);
    assert!(vortia(&["solve", &cavity]).0);
    let (read, said) = vortia(&["tube-bank", &cavity]);
    assert!(!read && said.contains("not one period"), "{said}");
}
