// SPDX-License-Identifier: GPL-3.0-or-later
//! Buckling load factors against Euler's critical loads, and the second-order analysis against
//! the closed forms of the beam-column.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::PI;
use vortia_struct::text::parse;
use vortia_struct::{Buckling, Error, buckling, second_order};

const E: f64 = 210e9;
const B: f64 = 0.05;
const H: f64 = 0.1;
const EI: f64 = E * B * H * H * H / 12.0;
const HEAD: &str = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n";

/// `n` equal members up the y axis from 0 to `length`, nodes `N0..Nn`.
fn column(n: usize, length: f64, tail: &str) -> String {
    let mut s = String::from(HEAD);
    for i in 0..=n {
        s.push_str(&format!("node N{i} 0 {}\n", length * i as f64 / n as f64));
    }
    for i in 0..n {
        s.push_str(&format!("member M{i} N{i} N{}\n", i + 1));
    }
    s.push_str(tail);
    s
}

fn run(text: &str, count: usize) -> Buckling {
    buckling(&parse(text).unwrap(), count).unwrap()
}

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!(
        (a - b).abs() <= rel * b.abs().max(1e-12),
        "{what}: {a} against {b}"
    );
}

/// The critical load of a column of 3 m in kilonewtons for a coefficient `c` in `c EI / L²`.
fn critical(c: f64, length: f64) -> f64 {
    c * EI / (length * length) / 1e3
}

#[test]
fn a_column_buckles_at_the_euler_load_for_each_end_condition() {
    let length = 3.0;
    let p = 100.0; // kN, the reference load
    let top = |extra: &str| format!("load node N8 fy=-{p}\n{extra}");
    // (supports, coefficient of EI/L² in the critical load)
    let cases = [
        (
            "pinned at both ends",
            "support N0 pin\nsupport N8 ux\n",
            PI * PI,
        ),
        ("cantilever", "support N0 fixed\n", PI * PI / 4.0),
        (
            "fixed and pinned",
            "support N0 fixed\nsupport N8 ux\n",
            20.190729,
        ),
        (
            "fixed at both ends",
            "support N0 fixed\nsupport N8 ux rz\n",
            4.0 * PI * PI,
        ),
    ];
    for (name, supports, coefficient) in cases {
        let b = run(&column(8, length, &top(supports)), 1);
        close(
            b.modes[0].factor * p,
            critical(coefficient, length),
            1e-3,
            name,
        );
    }
}

#[test]
fn the_higher_modes_of_a_pinned_column_are_the_integer_multiples() {
    let length = 3.0;
    let b = run(
        &column(
            16,
            length,
            "support N0 pin\nsupport N16 ux\nload node N16 fy=-50\n",
        ),
        3,
    );
    assert_eq!(b.modes.len(), 3);
    for (i, mode) in b.modes.iter().enumerate() {
        let k = (i + 1) as f64;
        close(
            mode.factor * 50.0,
            critical(PI * PI * k * k, length),
            5e-3,
            &format!("mode {}", i + 1),
        );
        assert_eq!(mode.number, i + 1);
    }
}

#[test]
fn the_buckled_shape_of_a_pinned_column_is_a_half_sine() {
    let length = 3.0;
    let b = run(
        &column(
            8,
            length,
            "support N0 pin\nsupport N8 ux\nload node N8 fy=-10\n",
        ),
        1,
    );
    let shape = &b.modes[0].shape;
    // The largest sideways movement is one metre, at the middle.
    close(shape[4][0].abs(), 1.0, 1e-9, "mid-height");
    for (i, s) in shape.iter().enumerate() {
        let want = (PI * i as f64 / 8.0).sin();
        assert!((s[0].abs() - want).abs() < 2e-3, "node {i}: {:?}", s);
    }
}

#[test]
fn the_critical_load_scales_with_the_reference_load() {
    let supports = "support N0 fixed\n";
    let one = run(
        &column(4, 3.0, &format!("{supports}load node N4 fy=-10\n")),
        1,
    );
    let two = run(
        &column(4, 3.0, &format!("{supports}load node N4 fy=-20\n")),
        1,
    );
    close(
        one.modes[0].factor,
        2.0 * two.modes[0].factor,
        1e-9,
        "factor",
    );
    // The reference axial force and the Euler load of every member are reported.
    for m in &one.members {
        close(m.axial, -10e3, 1e-9, "axial force");
        close(
            m.euler.unwrap(),
            PI * PI * EI / (0.75 * 0.75),
            1e-9,
            "Euler load",
        );
    }
}

#[test]
fn a_column_in_tension_does_not_buckle() {
    let b = run(&column(4, 3.0, "support N0 fixed\nload node N4 fy=50\n"), 2);
    assert!(b.modes.is_empty());
    assert!(b.notes.iter().any(|n| n.contains("compression")));
}

#[test]
fn bad_requests_and_unstable_models_are_errors() {
    let m = parse(&column(4, 3.0, "support N0 fixed\nload node N4 fy=-10\n")).unwrap();
    assert!(matches!(buckling(&m, 0), Err(Error::Invalid(_))));
    assert!(matches!(buckling(&m, 41), Err(Error::Invalid(_))));
    let free = parse(&column(4, 3.0, "load node N4 fy=-10\n")).unwrap();
    assert!(matches!(buckling(&free, 1), Err(Error::Mechanism(_))));
}

#[test]
fn a_truss_bar_is_told_to_use_its_euler_load() {
    let text = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n\
        node A 0 0\nnode B 0 3\nnode C 3 0\nmember AB A B truss\nmember CB C B truss\n\
        support A pin\nsupport C pin\nload node B fy=-10\n";
    let b = run(text, 1);
    assert!(b.notes.iter().any(|n| n.contains("Euler")), "{:?}", b.notes);
}

/// The tip deflection of a cantilever with a lateral load `h` and the compression `p`.
fn cantilever_tip(h: f64, p: f64, length: f64) -> f64 {
    let k = (p / EI).sqrt();
    h / (p * k) * ((k * length).tan() - k * length)
}

#[test]
fn second_order_analysis_matches_the_cantilever_beam_column() {
    let length = 3.0;
    let pcr = critical(PI * PI / 4.0, length) * 1e3; // N
    for fraction in [0.2, 0.5, 0.8] {
        let p = fraction * pcr;
        let text = column(
            8,
            length,
            &format!("support N0 fixed\nload node N8 fx=1 fy={}\n", -p / 1e3),
        );
        let r = second_order(&parse(&text).unwrap()).unwrap();
        let tip = r.solution.displacements[8][0];
        close(tip, cantilever_tip(1e3, p, length), 1e-3, "tip deflection");
        // The base moment is the lateral load's plus the axial load on the deflection.
        let base = r.solution.reactions[0].f[2].abs();
        close(base, 1e3 * length + p * tip, 1e-3, "base moment");
        // It is more than the first-order solution, by about 1/(1 − P/Pcr).
        let ratio = r.solution.max_displacement().1 / r.first.max_displacement().1;
        close(r.amplification, ratio, 1e-12, "amplification");
        assert!(r.amplification > 1.0);
        assert!(r.iterations > 1);
        // Equilibrium holds on the deformed geometry, so the check does not raise an alarm.
        let sol = &r.solution;
        let worst = sol.residual.iter().fold(0.0_f64, |a, v| a.max(v.abs()));
        assert!(
            worst <= sol.tolerance * sol.scale.max(1.0),
            "residual {worst} of {}",
            sol.scale
        );
    }
}

#[test]
fn a_tensioned_cantilever_is_stiffer_than_the_first_order_one() {
    let length = 3.0;
    let p = 200e3;
    let text = column(8, length, "support N0 fixed\nload node N8 fx=1 fy=200\n");
    let r = second_order(&parse(&text).unwrap()).unwrap();
    let k = (p / EI).sqrt();
    let want = 1e3 / (p * k) * (k * length - (k * length).tanh());
    close(r.solution.displacements[8][0], want, 1e-3, "tip deflection");
    assert!(r.amplification < 1.0);
}

#[test]
fn second_order_analysis_matches_the_pinned_beam_column_with_a_central_load() {
    let length = 4.0;
    let q = 2e3;
    let pcr = PI * PI * EI / (length * length);
    let p = 0.4 * pcr;
    let mut s = String::from(HEAD);
    for i in 0..=8 {
        s.push_str(&format!("node N{i} {} 0\n", length * i as f64 / 8.0));
    }
    for i in 0..8 {
        s.push_str(&format!("member M{i} N{i} N{}\n", i + 1));
    }
    s.push_str(&format!(
        "support N0 pin\nsupport N8 uy\nload node N8 fx={}\nload node N4 fy=-{}\n",
        -p / 1e3,
        q / 1e3
    ));
    let r = second_order(&parse(&s).unwrap()).unwrap();
    let u = 0.5 * length * (p / EI).sqrt();
    let want = q * length.powi(3) / (48.0 * EI) * 3.0 * (u.tan() - u) / u.powi(3);
    close(r.solution.displacements[4][1].abs(), want, 1e-3, "mid-span");
}

#[test]
fn a_load_beyond_the_buckling_load_has_no_second_order_solution() {
    let length = 3.0;
    let pcr = critical(PI * PI / 4.0, length);
    let text = column(
        8,
        length,
        &format!("support N0 fixed\nload node N8 fx=1 fy={}\n", -1.2 * pcr),
    );
    let err = second_order(&parse(&text).unwrap()).unwrap_err();
    assert!(matches!(err, Error::Mechanism(_)), "{err:?}");
    assert!(err.to_string().contains("buckling"), "{err}");
}

#[test]
fn without_axial_force_the_second_order_solution_is_the_first_order_one() {
    let text = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n\
        node A 0 0\nnode B 4 0\nmember AB A B\nsupport A pin\nsupport B roller\nload member AB udl w=-5\n";
    let r = second_order(&parse(text).unwrap()).unwrap();
    close(r.amplification, 1.0, 1e-9, "amplification");
    for (a, b) in r.solution.displacements.iter().zip(&r.first.displacements) {
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() < 1e-12);
        }
    }
}
