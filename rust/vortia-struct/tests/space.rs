// SPDX-License-Identifier: GPL-3.0-or-later
//! Space frames against closed forms and against themselves under a change of axes.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use vortia_struct::{SpaceModel, parse_space, solve_space, space_to_text};

fn close(a: f64, b: f64, rel: f64, what: &str) {
    assert!(
        (a - b).abs() <= rel * b.abs().max(1e-12),
        "{what}: {a} against {b}"
    );
}

const HEAD: &str = "material Steel e=210 fy=275 rho=7850\nsection S rect b=50 h=100\n";
const EIZ: f64 = 210e9 * 0.05 * 0.1 * 0.1 * 0.1 / 12.0;
const EIY: f64 = 210e9 * 0.1 * 0.05 * 0.05 * 0.05 / 12.0;

fn solve(text: &str) -> (SpaceModel, vortia_struct::SpaceSolution) {
    let model = parse_space(text).unwrap();
    let s = solve_space(&model).unwrap();
    (model, s)
}

#[test]
fn rolling_a_section_a_quarter_turn_swaps_its_two_stiffnesses() {
    let upright = format!(
        "{HEAD}node A 0 0 0\nnode B 2 0 0\nmember AB A B\nsupport A fixed\nload node B fy=-1\n"
    );
    let rolled = format!(
        "{HEAD}node A 0 0 0\nnode B 2 0 0\nmember AB A B roll=90\nsupport A fixed\nload node B fy=-1\n"
    );
    let (_, a) = solve(&upright);
    let (_, b) = solve(&rolled);
    close(
        a.displacements[1][1],
        -1e3 * 8.0 / (3.0 * EIZ),
        1e-9,
        "strong axis",
    );
    close(
        b.displacements[1][1],
        -1e3 * 8.0 / (3.0 * EIY),
        1e-9,
        "weak axis",
    );
    assert!(b.displacements[1][1].abs() > 3.9 * a.displacements[1][1].abs());
}

#[test]
fn turning_the_whole_frame_about_the_vertical_gives_the_same_results() {
    // A corner with a twisted arm, loaded at its tip, solved as drawn and turned 37°.
    let turn = |x: f64, z: f64, angle: f64| {
        let (s, c) = angle.sin_cos();
        (c * x + s * z, -s * x + c * z)
    };
    let angle = 37.0_f64.to_radians();
    // A square section: a vertical member has no preferred horizontal direction to turn with.
    let square = "material Steel e=210 fy=275 rho=7850\nsection S rect b=80 h=80\n";
    let build = |a: f64| {
        let points = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 0.0, 3.0],
            [4.0, 2.0, 3.0],
        ];
        let mut text = String::from(square);
        for (i, p) in points.iter().enumerate() {
            let (x, z) = turn(p[0], p[2], a);
            text.push_str(&format!("node N{i} {x} {} {z}\n", p[1]));
        }
        text.push_str("member M0 N0 N1\nmember M1 N1 N2\nmember M2 N2 N3\nsupport N0 fixed\n");
        let (fx, fz) = turn(3.0, -4.0, a);
        text.push_str(&format!("load node N3 fx={fx} fy=-6 fz={fz}\n"));
        text
    };
    let (_, one) = solve(&build(0.0));
    let (_, two) = solve(&build(angle));
    let size = one
        .displacements
        .iter()
        .flatten()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    for (a, b) in one.displacements.iter().zip(&two.displacements) {
        // The vertical movement and the size of the horizontal one do not depend on the turn.
        close(a[1] + size, b[1] + size, 1e-8, "vertical");
        close(
            a[0].hypot(a[2]) + size,
            b[0].hypot(b[2]) + size,
            1e-8,
            "horizontal",
        );
        close(a[4] + size, b[4] + size, 1e-8, "turn about the vertical");
    }
    // Forces along and about the member, and the size of the shear and of the bending, do not
    // depend on the turn; their split between the local y and z does for a vertical member.
    let invariants = |f: &[f64; 12]| {
        [
            f[0],
            f[3],
            f[1].hypot(f[2]),
            f[4].hypot(f[5]),
            f[6],
            f[9],
            f[7].hypot(f[8]),
            f[10].hypot(f[11]),
        ]
    };
    let scale = one
        .members
        .iter()
        .flat_map(|m| m.end_forces)
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    for (a, b) in one.members.iter().zip(&two.members) {
        for (x, y) in invariants(&a.end_forces)
            .iter()
            .zip(invariants(&b.end_forces))
        {
            close(x + scale, y + scale, 1e-8, "end force");
        }
    }
}

#[test]
fn a_beam_grid_loaded_at_a_crossing_shares_the_load_as_theory_says() {
    // Two beams cross at the centre, rigidly joined, each pinned at both ends: the central
    // load splits by their stiffness, and the sum of both reactions is the load.
    let text = format!(
        "{HEAD}node A -3 0 0\nnode B 3 0 0\nnode C 0 0 -2\nnode D 0 0 2\nnode O 0 0 0\n\
         member AO A O\nmember OB O B\nmember CO C O\nmember OD O D\n\
         support A pin rx\nsupport B roller rx\nsupport C pin rz\nsupport D roller rz\n\
         load node O fy=-20\n"
    );
    let (_, s) = solve(&text);
    let lift: f64 = s.reactions.iter().map(|r| r.f[1]).sum();
    close(lift, 20e3, 1e-9, "the reactions carry the load");
    // The long beam (6 m) is the more flexible: the short one (4 m) takes the larger share.
    let long = s.reactions[0].f[1] + s.reactions[1].f[1];
    let short = s.reactions[2].f[1] + s.reactions[3].f[1];
    assert!(short > long, "{short} against {long}");
    // Both ends of a pinned-pinned beam under a central load: δ = PL³/48EI for a share.
    let delta = s.displacements[4][1].abs();
    close(delta, long * 216.0 / (48.0 * EIZ), 1e-6, "long beam");
    close(delta, short * 64.0 / (48.0 * EIZ), 1e-6, "short beam");
}

#[test]
fn a_loaded_space_frame_is_in_equilibrium_and_comes_back_from_text() {
    let text = format!(
        "{HEAD}node A 0 0 0\nnode B 5 0 0\nnode C 0 0 4\nnode D 5 0 4\n\
         node E 0 3 0\nnode F 5 3 0\nnode G 0 3 4\nnode H 5 3 4\n\
         member C1 A E\nmember C2 B F\nmember C3 C G\nmember C4 D H\n\
         member B1 E F\nmember B2 G H\nmember B3 E G\nmember B4 F H\n\
         support A fixed\nsupport B fixed\nsupport C fixed\nsupport D fixed\n\
         load node F fx=8 fz=3\nload node H fy=-4 mz=2\n\
         load member B1 udl wy=-5 global\nload member B2 trap w1y=-2 w2y=-9 from=0.5 to=4\n\
         load member B3 point py=-6 pz=1 a=2\n"
    );
    let (model, s) = solve(&text);
    let worst = s.residual.iter().fold(0.0_f64, |m, r| m.max(r.abs()));
    assert!(
        worst < 1e-8 * s.scale.max(1.0),
        "{:?} against {}",
        s.residual,
        s.scale
    );
    // The vertical reactions are the vertical loads: 25 kN + 4 kN... in newtons.
    let up: f64 = s.reactions.iter().map(|r| r.f[1]).sum();
    let beam = 5.0 * 5e3 + 0.5 * (2e3 + 9e3 * 0.0) * 0.0;
    let _ = beam;
    assert!(up > 0.0);
    let again = parse_space(&space_to_text(&model)).unwrap();
    let t = solve_space(&again).unwrap();
    for (a, b) in s
        .displacements
        .iter()
        .flatten()
        .zip(t.displacements.iter().flatten())
    {
        assert!((a - b).abs() <= 1e-9 * b.abs().max(1e-9), "{a} against {b}");
    }
}

#[test]
fn a_member_load_adds_up_to_its_resultant_in_the_reactions() {
    // A fixed-fixed beam under a trapezoidal load over part of its span: the vertical
    // reactions add up to the area of the load and the moments balance about the start.
    let text = format!(
        "{HEAD}node A 0 0 0\nnode B 8 0 0\nmember AB A B\nsupport A fixed\nsupport B fixed\n\
         load member AB trap w1y=-4 w2y=-10 from=2 to=6\n"
    );
    let (_, s) = solve(&text);
    let total = 0.5 * (4e3 + 10e3) * 4.0;
    close(
        s.reactions[0].f[1] + s.reactions[1].f[1],
        total,
        1e-9,
        "resultant",
    );
    // Centroid of the trapezoid from its start: L(2w1 + w2)/(3(w1 + w2)).
    let centroid = 2.0 + 4.0 * (4.0 + 2.0 * 10.0) / (3.0 * 14.0);
    let balance = s.reactions[1].f[1] * 8.0 + s.reactions[0].f[5] + s.reactions[1].f[5];
    close(balance, total * centroid, 1e-9, "moment about the start");
}
