// SPDX-License-Identifier: GPL-3.0-or-later
//! Modal analysis against the closed-form frequencies of beams, rods and a mass on a spring.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::PI;
use vortia_struct::text::{parse, to_text};
use vortia_struct::{Error, Modal, modal};

const E: f64 = 210e9;
const RHO: f64 = 7850.0;
const B: f64 = 0.05;
const H: f64 = 0.1;
const AREA: f64 = B * H;
const EI: f64 = E * B * H * H * H / 12.0;
const HEAD: &str = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n";

/// `n` equal members along x from 0 to `length`, nodes `N0..Nn`.
fn beam(n: usize, length: f64, tail: &str, member_extra: &str) -> String {
    let mut s = String::from(HEAD);
    for i in 0..=n {
        s.push_str(&format!("node N{i} {} 0\n", length * i as f64 / n as f64));
    }
    for i in 0..n {
        let extra = if i == 0 { member_extra } else { "" };
        s.push_str(&format!("member M{i} N{i} N{} {extra}\n", i + 1));
    }
    s.push_str(tail);
    s
}

fn run(text: &str, count: usize) -> Modal {
    modal(&parse(text).unwrap(), count).unwrap()
}

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!(
        (a - b).abs() <= rel * b.abs().max(1e-12),
        "{what}: {a} against {b}"
    );
}

#[test]
fn a_cantilever_has_the_euler_bernoulli_frequencies() {
    let length = 2.0;
    let m = run(&beam(8, length, "support N0 fixed\n", ""), 3);
    let unit = (EI / (RHO * AREA * length.powi(4))).sqrt();
    for (mode, coefficient, tolerance) in [
        (0, 3.516015, 1e-3),
        (1, 22.03449, 3e-3),
        (2, 61.69721, 5e-3),
    ] {
        close(
            m.modes[mode].omega,
            coefficient * unit,
            tolerance,
            &format!("mode {}", mode + 1),
        );
    }
    close(
        m.modes[0].frequency,
        m.modes[0].omega / (2.0 * PI),
        1e-12,
        "Hz",
    );
    close(
        m.modes[0].period * m.modes[0].frequency,
        1.0,
        1e-12,
        "period",
    );
    close(m.total_mass, RHO * AREA * length, 1e-12, "total mass");
    // The first mode moves 61 % of the mass for a vertical base motion, none horizontally.
    close(m.modes[0].mass_ratio[1], 0.6131, 3e-3, "effective mass");
    assert!(m.modes[0].mass_ratio[0] < 1e-9);
    // The shape is scaled to a metre at the tip and flipped to point up.
    let tip = m.modes[0].shape.last().unwrap();
    close(tip[1], 1.0, 1e-9, "tip");
    assert_eq!(m.modes[0].shape[0], [0.0; 3]);
}

#[test]
fn a_simply_supported_beam_has_the_sine_modes_and_their_effective_masses() {
    let length = 4.0;
    let m = run(
        &beam(8, length, "support N0 pin\nsupport N8 roller\n", ""),
        3,
    );
    let unit = (EI / (RHO * AREA * length.powi(4))).sqrt();
    for (k, tolerance) in [(0, 1e-3), (1, 3e-3), (2, 8e-3)] {
        let n = (k + 1) as f64;
        close(
            m.modes[k].omega,
            (n * PI).powi(2) * unit,
            tolerance,
            &format!("mode {}", k + 1),
        );
    }
    // Effective mass of the sine modes: 8/π² of the total, nothing, then 8/(9π²).
    close(m.modes[0].mass_ratio[1], 8.0 / (PI * PI), 5e-3, "mode 1");
    assert!(m.modes[1].mass_ratio[1] < 1e-9, "the antisymmetric mode");
    close(
        m.modes[2].mass_ratio[1],
        8.0 / (9.0 * PI * PI),
        2e-2,
        "mode 3",
    );
    assert!(m.cumulative[1] > 0.9 && m.cumulative[1] <= 1.0 + 1e-9);
}

#[test]
fn a_rod_fixed_at_one_end_has_the_axial_frequencies() {
    let length = 3.0;
    let n = 10;
    let mut tail = String::from("support N0 pin\n");
    for i in 1..=n {
        tail.push_str(&format!("support N{i} uy\n"));
    }
    let mut text = String::from(HEAD);
    for i in 0..=n {
        text.push_str(&format!("node N{i} {} 0\n", length * i as f64 / n as f64));
    }
    for i in 0..n {
        text.push_str(&format!("member M{i} N{i} N{} truss\n", i + 1));
    }
    text.push_str(&tail);
    let m = run(&text, 2);
    let speed = (E / RHO).sqrt();
    close(m.modes[0].omega, PI / 2.0 * speed / length, 2e-3, "mode 1");
    close(
        m.modes[1].omega,
        3.0 * PI / 2.0 * speed / length,
        1.5e-2,
        "mode 2",
    );
    // The rod moves horizontally and not vertically.
    assert!(m.modes[0].mass_ratio[0] > 0.8);
    assert!(m.modes[0].mass_ratio[1] < 1e-9);
}

#[test]
fn a_tip_mass_on_a_massless_column_is_a_one_degree_oscillator() {
    let text = "material Light e=210 rho=0\nsection S rect b=50 h=100\n\
                node A 0 0\nnode B 2 0\nmember AB A B\nsupport A fixed\nmass B m=100\n";
    let m = run(text, 1);
    let k = 3.0 * EI / 8.0;
    close(m.modes[0].omega, (k / 100.0).sqrt(), 1e-9, "ω");
    close(m.total_mass, 100.0, 1e-12, "total mass");
    close(m.modes[0].mass_ratio[1], 1.0, 1e-9, "all the mass");
    assert!(m.notes.is_empty(), "{:?}", m.notes);
}

#[test]
fn a_hinge_at_the_pinned_end_gives_the_propped_cantilever() {
    let length = 3.0;
    let text = beam(
        8,
        length,
        "support N0 pin\nsupport N8 fixed\n",
        "hinge=start",
    );
    let m = run(&text, 1);
    let unit = (EI / (RHO * AREA * length.powi(4))).sqrt();
    close(m.modes[0].omega, 15.41821 * unit, 2e-3, "mode 1");
}

#[test]
fn a_beam_on_two_springs_bounces_at_the_spring_frequency() {
    // Springs of 100 kN/m at both ends of a stiff 1 m beam: the bounce is √(2k/m).
    let k = 100e3;
    let text = beam(4, 1.0, "support N0 ux ky=100\nsupport N4 ky=100\n", "");
    let m = run(&text, 2);
    close(
        m.modes[0].omega,
        (2.0 * k / (RHO * AREA)).sqrt(),
        5e-3,
        "bounce",
    );
    // The rocking mode comes next, √(6k/m) for a rigid bar.
    close(
        m.modes[1].omega,
        (6.0 * k / (RHO * AREA)).sqrt(),
        1e-2,
        "rocking",
    );
}

#[test]
fn modal_input_is_checked() {
    let free = parse(&beam(2, 1.0, "support N0 pin\nsupport N2 roller\n", "")).unwrap();
    assert!(matches!(modal(&free, 0), Err(Error::Invalid(_))));
    assert!(matches!(modal(&free, 1000), Err(Error::Invalid(_))));
    // No density and no masses: nothing to vibrate.
    let massless = parse(
        "material Light e=210\nsection S rect b=50 h=100\nnode A 0 0\nnode B 2 0\n\
         member AB A B\nsupport A fixed\n",
    )
    .unwrap();
    let e = modal(&massless, 1).unwrap_err();
    assert!(matches!(e, Error::Invalid(_)), "{e}");
    // A structure nothing holds is a mechanism, not a frequency of zero.
    let loose = parse(&beam(2, 1.0, "", "")).unwrap();
    assert!(matches!(modal(&loose, 1), Err(Error::Mechanism(_))));
    // Every statement of the new syntax is checked.
    assert!(parse(&format!("{HEAD}node A 0 0\nmass A m=-1\n")).is_err());
    assert!(parse(&format!("{HEAD}node A 0 0\nmass B m=1\n")).is_err());
    assert!(parse(&format!("{HEAD}node A 0 0\nmass A\n")).is_err());
}

#[test]
fn densities_and_masses_survive_a_round_trip_through_text() {
    let text =
        format!("{HEAD}node A 0 0\nnode B 2 0\nmember AB A B\nsupport A fixed\nmass B m=125.5\n");
    let model = parse(&text).unwrap();
    assert_eq!(model.materials[0].density, RHO);
    assert_eq!(model.node_masses.len(), 1);
    let again = parse(&to_text(&model)).unwrap();
    assert_eq!(again.materials[0].density, RHO);
    assert_eq!(again.node_masses, model.node_masses);
    // A known material brings its density unless the model overrides it.
    let known =
        parse("material S355\nsection S rect b=50 h=100\nnode A 0 0\nnode B 1 0\nmember AB A B\n")
            .unwrap();
    assert_eq!(known.materials[0].density, 7850.0);
    let own = parse(
        "material S355 rho=7000\nsection S rect b=50 h=100\nnode A 0 0\nnode B 1 0\nmember AB A B\n",
    )
    .unwrap();
    assert_eq!(own.materials[0].density, 7000.0);
}

#[test]
fn the_storeys_example_sways_in_a_first_mode_that_moves_most_of_the_mass() {
    let example = vortia_struct::examples::find("storeys").unwrap();
    let model = parse(example.text).unwrap();
    let m = modal(&model, 6).unwrap();
    assert_eq!(m.modes.len(), 6);
    // Frequencies rise, and the first is the sway of a three-storey frame.
    for pair in m.modes.windows(2) {
        assert!(pair[0].omega < pair[1].omega);
    }
    let first = &m.modes[0];
    assert!(
        (0.5..5.0).contains(&first.frequency),
        "{} Hz",
        first.frequency
    );
    assert!(first.mass_ratio[0] > 0.7, "{:?}", first.mass_ratio);
    // Six modes of a symmetric frame hold most of its horizontal mass, and the storeys rise
    // together in the first shape.
    assert!(m.cumulative[0] > 0.9, "{:?}", m.cumulative);
    let sway: Vec<f64> = [2, 4, 6].iter().map(|&i| first.shape[i][0]).collect();
    assert!(sway[0] < sway[1] && sway[1] < sway[2], "{sway:?}");
    let text = vortia_struct::report::render_modes(&model, &m);
    assert!(
        text.contains("Frequency (Hz)") && text.contains("Cumulative"),
        "{text}"
    );
}
