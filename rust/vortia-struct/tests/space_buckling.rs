// SPDX-License-Identifier: GPL-3.0-or-later
//! Buckling of space frames against Euler's critical loads, about both axes, and against the
//! plane analysis.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::PI;
use vortia_struct::text::parse;
use vortia_struct::{SpaceBuckling, buckling, parse_space, space_buckling};

const E: f64 = 210e9;
const B: f64 = 0.05;
const H: f64 = 0.1;
/// Strong and weak second moments of area of the 50 × 100 mm section.
const I_STRONG: f64 = B * H * H * H / 12.0;
const I_WEAK: f64 = H * B * B * B / 12.0;
const HEAD: &str = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n";

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!(
        (a - b).abs() <= rel * b.abs().max(1e-12),
        "{what}: {a} against {b}"
    );
}

fn run(text: &str, count: usize) -> SpaceBuckling {
    space_buckling(&parse_space(text).unwrap(), count).unwrap()
}

/// `n` equal members along the x axis from 0 to `length`, nodes `N0..Nn`.
fn column(n: usize, length: f64, tail: &str) -> String {
    let mut s = String::from(HEAD);
    for i in 0..=n {
        s.push_str(&format!("node N{i} {} 0 0\n", length * i as f64 / n as f64));
    }
    for i in 0..n {
        s.push_str(&format!("member M{i} N{i} N{}\n", i + 1));
    }
    s.push_str(tail);
    s
}

/// The critical load in kilonewtons for `c · E I / L²`.
fn critical(c: f64, i: f64, length: f64) -> f64 {
    c * E * i / (length * length) / 1e3
}

#[test]
fn a_column_buckles_about_its_weak_axis_first_at_the_euler_load() {
    let length = 3.0;
    let b = run(
        &column(
            8,
            length,
            "support N0 pin rx\nsupport N8 uy uz rx\nload node N8 fx=-100\n",
        ),
        4,
    );
    close(
        b.modes[0].factor * 100.0,
        critical(PI * PI, I_WEAK, length),
        2e-4,
        "weak axis",
    );
    // The strong axis is four times stiffer, and so is the second weak-axis mode: both come
    // together at four times the first load.
    close(b.modes[1].factor, 4.0 * b.modes[0].factor, 5e-3, "second");
    close(b.modes[2].factor, 4.0 * b.modes[0].factor, 5e-3, "third");
    close(b.members[0].axial, -100e3, 1e-9, "axial force");
    let [strong, weak] = b.members[0].euler.unwrap();
    close(
        strong,
        E * I_STRONG * PI * PI / (length / 8.0).powi(2),
        1e-9,
        "member Euler",
    );
    close(
        weak,
        E * I_WEAK * PI * PI / (length / 8.0).powi(2),
        1e-9,
        "member Euler",
    );
}

#[test]
fn holding_the_weak_plane_leaves_the_strong_axis_to_buckle() {
    let length = 3.0;
    let mut tail = String::from("support N0 pin rx\nsupport N8 uy uz rx\nload node N8 fx=-100\n");
    for i in 1..8 {
        tail.push_str(&format!("support N{i} uz\n"));
    }
    let b = run(&column(8, length, &tail), 2);
    close(
        b.modes[0].factor * 100.0,
        critical(PI * PI, I_STRONG, length),
        2e-4,
        "strong axis",
    );
}

#[test]
fn a_cantilever_column_buckles_at_a_quarter_of_the_pinned_load() {
    let length = 2.0;
    let b = run(
        &column(8, length, "support N0 fixed\nload node N8 fx=-10\n"),
        1,
    );
    close(
        b.modes[0].factor * 10.0,
        critical(PI * PI / 4.0, I_WEAK, length),
        5e-4,
        "cantilever",
    );
    // The mode is a bend about the weak axis: the tip moves along z.
    let tip = b.modes[0].shape[8];
    assert!((tip[2].abs() - 1.0).abs() < 1e-9, "{tip:?}");
    assert!(tip[1].abs() < 1e-6, "{tip:?}");
}

#[test]
fn a_fixed_pinned_column_and_a_fixed_fixed_column_have_their_effective_lengths() {
    let length = 3.0;
    let fixed_pinned = run(
        &column(
            8,
            length,
            "support N0 fixed\nsupport N8 uy uz rx\nload node N8 fx=-1\n",
        ),
        1,
    );
    // The root of tan x = x gives (4.4934)² E I / L².
    close(
        fixed_pinned.modes[0].factor * 1e3,
        4.493_409_457_9_f64.powi(2) * E * I_WEAK / (length * length),
        1e-3,
        "fixed-pinned",
    );
    let fixed_fixed = run(
        &column(
            8,
            length,
            "support N0 fixed\nsupport N8 uy uz rx ry rz\nload node N8 fx=-1\n",
        ),
        1,
    );
    close(
        fixed_fixed.modes[0].factor * 1e3,
        4.0 * PI * PI * E * I_WEAK / (length * length),
        1e-3,
        "fixed-fixed",
    );
}

#[test]
fn a_planar_portal_frame_buckles_as_in_the_plane_analysis() {
    let body = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n";
    let plane = format!(
        "{body}node A 0 0\nnode B 0 3\nnode C 4 3\nnode D 4 0\n\
         member AB A B\nmember BC B C\nmember CD C D\n\
         support A fixed\nsupport D fixed\nload node B fy=-50\nload node C fy=-50\n"
    );
    let space = format!(
        "{body}node A 0 0 0\nnode B 0 3 0\nnode C 4 3 0\nnode D 4 0 0\n\
         member AB A B\nmember BC B C\nmember CD C D\n\
         support A fixed\nsupport D fixed\n\
         support B uz rx ry\nsupport C uz rx ry\n\
         load node B fy=-50\nload node C fy=-50\n"
    );
    let flat = buckling(&parse(&plane).unwrap(), 3).unwrap();
    let spatial = run(&space, 3);
    for (a, b) in flat.modes.iter().zip(&spatial.modes) {
        close(b.factor, a.factor, 1e-6, "portal frame factor");
    }
}

#[test]
fn a_column_in_tension_does_not_buckle_and_the_reversed_load_does() {
    let pushed = run(
        &column(
            4,
            3.0,
            "support N0 pin rx\nsupport N4 uy uz rx\nload node N4 fx=-100\n",
        ),
        1,
    );
    assert_eq!(pushed.modes.len(), 1);
    let tension = run(
        &column(
            4,
            3.0,
            "support N0 pin rx\nsupport N4 uy uz rx\nload node N4 fx=100\n",
        ),
        3,
    );
    assert!(tension.modes.is_empty());
    assert!(tension.notes.iter().any(|n| n.contains("nothing buckles")));
    assert!(tension.members[0].axial > 0.0);
}

#[test]
fn a_truss_bar_is_reported_but_its_euler_load_is_not_invented() {
    let text = format!(
        "{HEAD}node A 0 0 0\nnode B 3 0 0\nmember AB A B truss\nsupport A pin rx\n\
         support B uy uz rx\nload node B fx=-10\n"
    );
    let b = run(&text, 1);
    assert!(b.members[0].euler.is_none());
    assert!(b.notes.iter().any(|n| n.contains("truss bar")));
}

#[test]
fn hostile_requests_are_refused_with_a_message() {
    let model = parse_space(&column(
        2,
        1.0,
        "support N0 pin rx\nsupport N2 uy uz rx\nload node N2 fx=-1\n",
    ))
    .unwrap();
    for count in [0, 1_000_000] {
        assert!(space_buckling(&model, count).is_err());
    }
    let loose = parse_space(&column(2, 1.0, "load node N2 fx=-1\n")).unwrap();
    assert!(space_buckling(&loose, 1).is_err());
}
