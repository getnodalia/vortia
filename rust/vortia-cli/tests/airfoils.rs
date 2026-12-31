// SPDX-License-Identifier: MIT OR Apache-2.0
//! Airfoils in air that is compressed, the way a user makes them: a case from `vortia-cases`, run
//! by `vortia-solvers` and read by `vortia-post`, and the same through the `vortia` command.

use std::path::Path;
use std::process::Command;

use vortia_cases::{Airfoil, GasModel, Geometry, TransonicAirfoil};
use vortia_post::{AirfoilReport, Case};

fn solve(foil: &TransonicAirfoil) -> AirfoilReport {
    let dir = tempfile::tempdir().expect("a folder");
    vortia_cases::create(dir.path(), &Geometry::TransonicAirfoil(foil.clone()))
        .expect("the airfoil is written");
    let case = vortia_solvers::Case::open(dir.path()).expect("the solver opens it");
    vortia_solvers::run(&case, |_| {}).expect("the run finishes");
    let case = Case::open(dir.path()).expect("the results open");
    let time = case.latest_time().expect("a time was written");
    let read = case.airfoil(&time).expect("the coefficients are read");
    eprintln!(
        "C_L {:.4}, C_D {:.5} ({:.5} + {:.5}), C_m {:.4}",
        read.cl, read.cd, read.cd_pressure, read.cd_viscous, read.cm
    );
    // What the run recorded as it went ends on what is read from its last fields.
    let record =
        std::fs::read_to_string(dir.path().join("postProcessing/forces/0/coefficient.dat"))
            .expect("the coefficients were recorded");
    let last: Vec<f64> = record
        .lines()
        .last()
        .expect("a line")
        .split_whitespace()
        .map(|w| w.parse().expect("a number"))
        .collect();
    let [_, cd, _, cl, cm] = last[..] else {
        panic!("{last:?}");
    };
    for (recorded, read) in [(cd, read.cd), (cl, read.cl), (cm, read.cm)] {
        assert!((recorded / read - 1.0).abs() < 0.005, "{recorded} {read}");
    }
    read
}

/// The AGARD 01 case of an Euler solver: NACA 0012 at Mach 0.8 and 1.25 degrees. Seven codes on
/// their finest meshes agree on a lift coefficient of 0.348 to 0.356 and a drag coefficient of
/// 0.0224 to 0.0227 (Vassberg and Jameson, AIAA 2009-4114).
#[test]
fn an_inviscid_naca_0012_at_mach_0_8_has_its_published_forces() {
    let read = solve(&TransonicAirfoil {
        foil: Airfoil {
            naca: 12,
            profile: None,
            alpha: 1.25,
            cells_chord: 80,
            cells_normal: 48,
            cells_wake: 24,
            ..TransonicAirfoil::default().foil
        },
        mach: 0.8,
        model: GasModel::Inviscid,
        iterations: 800,
        ..TransonicAirfoil::default()
    });
    assert!((read.cl / 0.352 - 1.0).abs() < 0.04, "C_L {}", read.cl);
    assert!((read.cd / 0.0226 - 1.0).abs() < 0.10, "C_D {}", read.cd);
    assert!(read.cd_viscous.abs() < 1.0e-12, "{}", read.cd_viscous);
    // A shock at three fifths of the chord above, and a weak one below.
    let sonic = read.settings.gas.expect("a gas").sonic_cp().expect("Mach");
    assert!(read.suction_peak().expect("a surface") < 1.5 * sonic);
}

/// Case VMFL017 of the Ansys Fluent verification manual: RAE 2822 at Mach 0.73 and 2.79 degrees
/// with k-ω SST. Measured: lift 0.803 and drag 0.0168; Fluent gives 0.78 and 0.016. Wall functions
/// on this many cells along the nose went wrong before the gradient of the momentum was limited.
#[test]
fn a_rae_2822_with_wall_functions_lifts_as_measured() {
    let read = solve(&TransonicAirfoil {
        foil: Airfoil {
            cells_chord: 80,
            cells_normal: 48,
            cells_wake: 24,
            yplus: 30.0,
            ..TransonicAirfoil::default().foil
        },
        iterations: 700,
        ..TransonicAirfoil::default()
    });
    assert!((read.cl / 0.803 - 1.0).abs() < 0.06, "C_L {}", read.cl);
    assert!((read.cd / 0.0168 - 1.0).abs() < 0.12, "C_D {}", read.cd);
    // Its load is behind the quarter chord, so it turns the nose down.
    assert!((-0.11..-0.07).contains(&read.cm), "C_m {}", read.cm);
}

#[test]
fn the_command_makes_solves_and_reads_a_compressible_airfoil() {
    let vortia = |args: &[&str]| {
        let done = Command::new(env!("CARGO_BIN_EXE_vortia"))
            .args(args)
            .env("VORTIA_LANG", "en")
            .output()
            .expect("vortia runs");
        let text = [done.stdout, done.stderr].concat();
        (
            done.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        )
    };
    let folder = tempfile::tempdir().expect("a folder");
    let path = |name: &str| folder.path().join(name).display().to_string();
    let short = [
        "cells-chord=24",
        "cells-normal=24",
        "cells-wake=10",
        "iterations=20",
    ];
    let foil = path("foil");
    let (made, said) = vortia(&[&["new", "airfoil-compressible", &foil], &short[..]].concat());
    assert!(made, "{said}");
    assert!(vortia(&["solve", &foil]).0);
    let (read, said) = vortia(&["history", &foil, "forces"]);
    assert!(read && said.contains("Cl"), "{said}");
    let table = path("foil.csv");
    let (read, said) = vortia(&["airfoil", &foil, "-csv", &table]);
    assert!(read, "{said}");
    for word in ["RAE 2822", "Mach 0.73", "Re 6.5e6", "sonic", "Lift"] {
        assert!(said.contains(word), "{word}: {said}");
    }
    assert!(Path::new(&table).is_file());

    // A profile from a file of coordinates, of an incompressible airfoil too.
    let list = path("wedge.dat");
    let sides: Vec<(f64, f64)> = (0..=20)
        .map(|i| f64::from(i) / 20.0)
        .map(|s| (1.0 - s, 0.4 * s * (1.0 - s)))
        .collect();
    let upper = sides.iter().map(|(x, y)| format!("{x} {y}"));
    let lower = sides.iter().rev().skip(1).map(|(x, y)| format!("{x} -{y}"));
    let text: Vec<String> = std::iter::once("A \"lens\"".into())
        .chain(upper)
        .chain(lower)
        .collect();
    std::fs::write(&list, text.join("\n")).expect("the list is written");
    let profile = format!("profile={list}");
    let lens = path("lens");
    let (made, said) = vortia(&["new", "airfoil", &lens, &profile, "cells-chord=24"]);
    assert!(made, "{said}");
    let settings = std::fs::read_to_string(Path::new(&lens).join("constant/airfoilProperties"))
        .expect("the settings are written");
    assert!(settings.contains("\"A 'lens'\""), "{settings}");

    let (made, said) = vortia(&["new", "cavity", &path("cavity"), &profile]);
    assert!(!made && said.contains("only an airfoil"), "{said}");
    let (made, said) = vortia(&["new", "airfoil", &path("none"), "profile=nothing.dat"]);
    assert!(!made && said.contains("could not read"), "{said}");
    let (made, said) = vortia(&["new", "airfoil-compressible", &path("no"), "speed=3"]);
    assert!(
        !made && said.contains("not a setting of a compressible airfoil"),
        "{said}"
    );
}
