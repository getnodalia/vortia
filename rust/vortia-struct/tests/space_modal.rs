// SPDX-License-Identifier: GPL-3.0-or-later
//! Modal analysis of space frames against closed forms and against the plane analysis.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::f64::consts::PI;
use vortia_struct::text::parse;
use vortia_struct::{SpaceModal, modal, parse_space, space_modal};

const E: f64 = 210e9;
const RHO: f64 = 7850.0;
const B: f64 = 0.05;
const H: f64 = 0.1;
const AREA: f64 = B * H;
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

fn run(text: &str, count: usize) -> SpaceModal {
    space_modal(&parse_space(text).unwrap(), count).unwrap()
}

/// `n` equal members from `from` to `to`, nodes `N0..Nn`.
fn line(n: usize, from: [f64; 3], to: [f64; 3], extra: &str) -> String {
    let mut s = String::from(HEAD);
    for i in 0..=n {
        let t = i as f64 / n as f64;
        s.push_str(&format!(
            "node N{i} {} {} {}\n",
            from[0] + t * (to[0] - from[0]),
            from[1] + t * (to[1] - from[1]),
            from[2] + t * (to[2] - from[2])
        ));
    }
    for i in 0..n {
        s.push_str(&format!("member M{i} N{i} N{}\n", i + 1));
    }
    s.push_str(extra);
    s
}

/// The mode whose frequency is closest to `omega`, and how far off it is.
fn nearest(m: &SpaceModal, omega: f64) -> (usize, f64) {
    m.modes
        .iter()
        .enumerate()
        .map(|(i, mode)| (i, (mode.omega - omega).abs() / omega))
        .fold((0, f64::MAX), |best, c| if c.1 < best.1 { c } else { best })
}

#[test]
fn a_cantilever_has_the_bending_axial_and_torsional_frequencies_of_the_closed_forms() {
    let length = 2.0;
    let m = run(
        &line(8, [0.0; 3], [length, 0.0, 0.0], "support N0 fixed\n"),
        40,
    );
    let bending = |i: f64| (E * i / (RHO * AREA * length.powi(4))).sqrt();
    // Euler–Bernoulli: 3.5160, 22.034 and 61.697 over the square root, in each plane.
    for (coefficient, tolerance) in [(3.516_015, 2e-3), (22.034_49, 5e-3)] {
        for i in [I_WEAK, I_STRONG] {
            let (_, off) = nearest(&m, coefficient * bending(i));
            assert!(off < tolerance, "bending {coefficient}: {off}");
        }
    }
    // Axial: (2k − 1) π / 2L √(E/ρ).
    let axial = PI / (2.0 * length) * (E / RHO).sqrt();
    let (_, off) = nearest(&m, axial);
    assert!(off < 2e-3, "axial: {off}");
    // Torsion: π / 2L √(G J / ρ Ip), with the polar inertia of the section.
    let model = parse_space(&line(8, [0.0; 3], [length, 0.0, 0.0], "support N0 fixed\n")).unwrap();
    let j = model.sections[0].j;
    let g = E / (2.0 * (1.0 + model.materials[0].nu));
    let torsion = PI / (2.0 * length) * (g * j / (RHO * (I_STRONG + I_WEAK))).sqrt();
    let (_, off) = nearest(&m, torsion);
    assert!(off < 2e-3, "torsion: {off}");
    close(m.total_mass, RHO * AREA * length, 1e-12, "total mass");
}

#[test]
fn the_weak_plane_of_a_cantilever_is_the_lowest_and_moves_along_z() {
    let m = run(&line(8, [0.0; 3], [2.0, 0.0, 0.0], "support N0 fixed\n"), 4);
    // A member along X has local y = global Y and local z = global Z, so the weak axis bends
    // along Z and the strong one along Y.
    let first = &m.modes[0];
    assert!(first.mass_ratio[2] > 0.55 && first.mass_ratio[1] < 1e-9);
    assert!(first.mass_ratio[0] < 1e-9);
    close(first.mass_ratio[2], 0.6131, 3e-3, "effective mass");
    let second = &m.modes[1];
    assert!(second.mass_ratio[1] > 0.55 && second.mass_ratio[2] < 1e-9);
    close(
        second.omega / first.omega,
        (I_STRONG / I_WEAK).sqrt(),
        2e-3,
        "ratio",
    );
    let tip = first.shape.last().unwrap();
    close(tip[2].abs(), 1.0, 1e-9, "tip");
    assert_eq!(first.shape[0], [0.0; 6]);
}

#[test]
fn a_column_with_a_mass_on_top_follows_the_axes_of_a_vertical_member() {
    let length = 3.0;
    let top = 5000.0;
    let m = run(
        &line(
            4,
            [0.0; 3],
            [0.0, length, 0.0],
            &format!("support N0 fixed\nmass N4 m={top}\n"),
        ),
        6,
    );
    let effective = top + 33.0 / 140.0 * RHO * AREA * length;
    let stiff = |i: f64| (3.0 * E * i / (length.powi(3) * effective)).sqrt();
    // A vertical member has local y towards −X and local z along Z: the weak axis moves along Z.
    let (z, off) = nearest(&m, stiff(I_WEAK));
    assert!(off < 3e-3, "weak: {off}");
    assert!(m.modes[z].mass_ratio[2] > 0.9);
    let (x, off) = nearest(&m, stiff(I_STRONG));
    assert!(off < 3e-3, "strong: {off}");
    assert!(m.modes[x].mass_ratio[0] > 0.9);
    // Along the column: √(E A / L (M + ρAL/3)).
    let axial = (E * AREA / (length * (top + RHO * AREA * length / 3.0))).sqrt();
    let (y, off) = nearest(&m, axial);
    assert!(off < 5e-3, "axial: {off}");
    assert!(m.modes[y].mass_ratio[1] > 0.9);
    close(m.total_mass, top + RHO * AREA * length, 1e-12, "mass");
}

#[test]
fn a_hinged_simply_supported_beam_has_the_sine_frequencies() {
    let length = 4.0;
    let n = 8;
    // Translations held at both ends, the end rotations released by hinges in the outer members.
    let mut text = line(
        n,
        [0.0; 3],
        [length, 0.0, 0.0],
        &format!("support N0 ux uy uz rx\nsupport N{n} uy uz rx\n"),
    );
    text = text.replacen("member M0 N0 N1", "member M0 N0 N1 hinge=start", 1);
    text = text.replacen(
        &format!("member M{} N{} N{n}", n - 1, n - 1),
        &format!("member M{} N{} N{n} hinge=end", n - 1, n - 1),
        1,
    );
    let hinged = run(&text, 8);
    let unit = |i: f64| (E * i / (RHO * AREA * length.powi(4))).sqrt();
    for (k, tolerance) in [(1.0, 3e-3), (2.0, 8e-3)] {
        let (_, off) = nearest(&hinged, (k * PI).powi(2) * unit(I_WEAK));
        assert!(off < tolerance, "hinged mode {k}: {off}");
    }
    // The same beam with free rotations at the supports (no hinge) agrees to a fraction of a
    // per cent: condensing the hinge statically changes only the shape functions of the end
    // members.
    let free = run(
        &line(
            n,
            [0.0; 3],
            [length, 0.0, 0.0],
            &format!("support N0 ux uy uz rx\nsupport N{n} uy uz rx\n"),
        ),
        8,
    );
    close(
        hinged.modes[0].omega,
        free.modes[0].omega,
        3e-3,
        "hinge against free",
    );
}

#[test]
fn a_frame_in_a_plane_has_the_frequencies_of_the_plane_analysis() {
    let plane = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n\
        node A 0 0\nnode B 0 4\nnode C 5 4\nnode D 5 0\n\
        member AB A B\nmember BC B C\nmember DC D C\n\
        support A fixed\nsupport D fixed\nmass B m=800\nmass C m=800\n";
    let space = "material Steel e=210 fy=0 rho=7850\nsection S rect b=50 h=100\n\
        node A 0 0 0\nnode B 0 4 0\nnode C 5 4 0\nnode D 5 0 0\n\
        member AB A B\nmember BC B C\nmember DC D C\n\
        support A fixed\nsupport D fixed\nmass B m=800\nmass C m=800\n";
    let flat = modal(&parse(plane).unwrap(), 4).unwrap();
    let full = space_modal(&parse_space(space).unwrap(), 40).unwrap();
    // Members drawn upwards or left to right bend about their strong axis in the plane of the
    // frame, as in the plane model. Every plane frequency must appear in the space spectrum,
    // with the same participation along x.
    for mode in &flat.modes {
        let (i, off) = nearest(&full, mode.omega);
        assert!(off < 1e-9, "mode {}: {off}", mode.number);
        close(
            full.modes[i].mass_ratio[0],
            mode.mass_ratio[0],
            1e-6,
            "effective mass",
        );
    }
    close(full.total_mass, flat.total_mass, 1e-12, "mass");
}

#[test]
fn bad_requests_say_what_is_wrong() {
    let held = parse_space(&line(2, [0.0; 3], [2.0, 0.0, 0.0], "support N0 fixed\n")).unwrap();
    assert!(space_modal(&held, 0).is_err());
    assert!(space_modal(&held, 41).is_err());
    // No density, no mass.
    let light = parse_space(
        "material Steel e=210 fy=0\nsection S rect b=50 h=100\nnode A 0 0 0\nnode B 2 0 0\n\
         member AB A B\nsupport A fixed\n",
    )
    .unwrap();
    let e = space_modal(&light, 3).unwrap_err().to_string();
    assert!(e.contains("no mass"), "{e}");
    // Nothing holds the structure.
    let loose = parse_space(&line(2, [0.0; 3], [2.0, 0.0, 0.0], "")).unwrap();
    assert!(space_modal(&loose, 3).is_err());
}

#[test]
fn turning_a_three_dimensional_frame_about_the_vertical_keeps_its_frequencies() {
    // An arm, a bend and a column with a mass at the tip, drawn as given and turned 37°. The
    // section is square, because a turned vertical member keeps its local axes and a rectangle
    // would turn its weak axis with them.
    let square = "material Steel e=210 fy=0 rho=7850\nsection S rect b=80 h=80\n";
    let build = |angle: f64| {
        let (s, c) = angle.sin_cos();
        let turn = |x: f64, z: f64| (c * x + s * z, -s * x + c * z);
        let points = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 0.0, 3.0],
            [4.0, 2.0, 3.0],
        ];
        let mut text = String::from(square);
        for (i, p) in points.iter().enumerate() {
            let (x, z) = turn(p[0], p[2]);
            text.push_str(&format!("node N{i} {x} {} {z}\n", p[1]));
        }
        text.push_str("member A N0 N1\nmember B N1 N2\nmember C N2 N3\n");
        text.push_str("support N0 fixed\nmass N3 m=600\nmass N1 m=200\n");
        run(&text, 12)
    };
    let (a, b) = (build(0.0), build(37.0_f64.to_radians()));
    assert_eq!(a.modes.len(), b.modes.len());
    for (p, q) in a.modes.iter().zip(&b.modes) {
        close(q.omega, p.omega, 1e-9, &format!("mode {}", p.number));
        close(
            q.mass_ratio.iter().sum::<f64>(),
            p.mass_ratio.iter().sum::<f64>(),
            1e-6,
            "effective mass",
        );
    }
}
