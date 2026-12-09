// SPDX-License-Identifier: GPL-3.0-or-later
//! Response-spectrum analysis of space frames against closed forms.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use vortia_struct::spectral::{Combination, Spectrum};
use vortia_struct::{SpaceDirection, SpaceSeismic, examples, parse_space, space_seismic};

const E: f64 = 210e9;
/// A square 80 mm section, so every horizontal direction is alike.
const HEAD: &str = "material Steel e=210 fy=0 rho=7850\nsection S rect b=80 h=80\n";
const SIDE: f64 = 0.08;
const AREA: f64 = SIDE * SIDE;
const INERTIA: f64 = SIDE * SIDE * SIDE * SIDE / 12.0;
const LENGTH: f64 = 3.0;
const TOP: f64 = 50_000.0;
/// A constant ground acceleration (m/s²) at every period.
const SA: f64 = 3.0;

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!(
        (a - b).abs() <= rel * b.abs().max(1e-12),
        "{what}: {a} against {b}"
    );
}

fn flat() -> Spectrum {
    Spectrum::Table(vec![[0.0, SA], [10.0, SA]])
}

/// A column along Y, fixed at the base and carrying a large mass at the top.
fn column(extra: &str) -> vortia_struct::SpaceModel {
    parse_space(&format!(
        "{HEAD}node A 0 0 0\nnode B 0 {LENGTH} 0\nmember AB A B\nsupport A fixed\nmass B m={TOP}\n{extra}"
    ))
    .unwrap()
}

fn run(direction: SpaceDirection) -> SpaceSeismic {
    space_seismic(&column(""), &flat(), direction, Combination::Srss, 6).unwrap()
}

#[test]
fn a_column_with_a_mass_on_top_sways_as_the_static_load_of_its_mass_times_the_spectrum() {
    // One mode carries nearly everything, so the answer is the static one: the top mass times
    // the acceleration as a force, against the stiffness 3EI/L³ of the cantilever.
    let s = run(SpaceDirection::X);
    let force = TOP * SA;
    close(
        s.displacements[1][0],
        force * LENGTH.powi(3) / (3.0 * E * INERTIA),
        0.01,
        "tip displacement",
    );
    close(s.base_shear, force, 0.01, "base shear");
    // The base moment is the force times the height.
    close(s.reactions[0].1[5], force * LENGTH, 0.01, "base moment");
    assert!(s.mass_captured > 0.99, "{}", s.mass_captured);
    // The first mode's base shear is its effective mass times Sa.
    close(
        s.modes[0].base_shear,
        s.modes[0].effective_mass * SA,
        1e-12,
        "m_eff Sa",
    );
    // The members' envelope carries the same end moment.
    let m = &s.members[0];
    close(m.largest[5], force * LENGTH, 0.01, "member moment");
    close(m.largest[1], force, 0.01, "member shear");
    assert!(m.largest[4] < 1e-6 * m.largest[5], "no moment about y");
}

#[test]
fn a_square_column_answers_the_same_along_x_and_along_z() {
    let x = run(SpaceDirection::X);
    let z = run(SpaceDirection::Z);
    close(z.displacements[1][2], x.displacements[1][0], 1e-9, "tip");
    close(z.base_shear, x.base_shear, 1e-9, "shear");
    // Each only moves along its own axis.
    assert!(x.displacements[1][2] < 1e-9 * x.displacements[1][0]);
    assert!(z.displacements[1][0] < 1e-9 * z.displacements[1][2]);
    // The moment sits about the other horizontal axis.
    close(
        z.reactions[0].1[3],
        x.reactions[0].1[5],
        1e-9,
        "base moment",
    );
}

#[test]
fn a_vertical_ground_motion_shortens_the_column_by_force_over_stiffness() {
    let s = run(SpaceDirection::Y);
    let force = TOP * SA;
    close(
        s.displacements[1][1],
        force * LENGTH / (E * AREA),
        0.01,
        "shortening",
    );
    close(s.base_shear, force, 0.01, "vertical reaction");
    close(s.members[0].largest[0], force, 0.01, "axial force");
    close(s.weight, s.total_mass * 9.806_65, 1e-12, "weight");
}

#[test]
fn srss_and_cqc_agree_when_one_mode_moves_along_the_axis() {
    let model = column("");
    let a = space_seismic(&model, &flat(), SpaceDirection::X, Combination::Srss, 6).unwrap();
    let b = space_seismic(
        &model,
        &flat(),
        SpaceDirection::X,
        Combination::Cqc { damping: 0.05 },
        6,
    )
    .unwrap();
    // The two horizontal bending modes of a square column are equal in frequency, but only one
    // moves along X: both rules agree to a fraction of a per cent.
    close(b.base_shear, a.base_shear, 5e-3, "base shear");
    assert!(
        space_seismic(
            &model,
            &flat(),
            SpaceDirection::X,
            Combination::Cqc { damping: 2.0 },
            6
        )
        .is_err()
    );
}

#[test]
fn bad_spectra_and_massless_models_are_refused() {
    let model = column("");
    assert!(
        space_seismic(
            &model,
            &Spectrum::Table(vec![]),
            SpaceDirection::X,
            Combination::Srss,
            3
        )
        .is_err()
    );
    let light = parse_space(
        "material Steel e=210 fy=0\nsection S rect b=80 h=80\nnode A 0 0 0\nnode B 0 3 0\n\
         member AB A B\nsupport A fixed\n",
    )
    .unwrap();
    let e = space_seismic(&light, &flat(), SpaceDirection::X, Combination::Srss, 3)
        .unwrap_err()
        .to_string();
    assert!(e.contains("no mass"), "{e}");
}

#[test]
fn the_base_shear_of_a_braced_tower_is_the_srss_of_the_modal_effective_masses_times_sa() {
    // The reactions come out of a static solution per mode, so they must add up to exactly the
    // effective mass times the spectral acceleration, mode by mode, in every direction.
    let tower = parse_space(examples::find_space("tower").unwrap().text).unwrap();
    for direction in [SpaceDirection::X, SpaceDirection::Y, SpaceDirection::Z] {
        let s = space_seismic(&tower, &flat(), direction, Combination::Srss, 20).unwrap();
        let expected = s
            .modes
            .iter()
            .map(|m| m.base_shear * m.base_shear)
            .sum::<f64>()
            .sqrt();
        close(s.base_shear, expected, 1e-6, &format!("{direction:?}"));
        assert!(s.base_shear > 0.0);
    }
}
