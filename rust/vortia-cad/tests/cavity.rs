// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
//! The space inside a part modelled with the kernel and written as STEP: a flanged pipe with bolt
//! holes, a wider chamber in the middle, and a square branch.

use vortia_cad::part::{Feature, Join, Part, Shape};
use vortia_mesh::cavity::cavities;

fn feature(shape: Shape, join: Join) -> Feature {
    Feature { shape, join }
}

fn cylinder(radius: f64, from: f64, to: f64) -> Shape {
    Shape::Cylinder {
        origin: [0.0, 0.0, from],
        radius,
        height: to - from,
    }
}

const PI: f64 = std::f64::consts::PI;

#[test]
fn the_bore_of_a_flanged_pipe_is_found_with_its_volume_and_its_mouths() {
    let part = Part {
        features: vec![
            feature(cylinder(0.030, 0.0, 0.2), Join::Add),
            feature(cylinder(0.050, 0.0, 0.012), Join::Add),
            feature(cylinder(0.050, 0.188, 0.2), Join::Add),
            // A flat pad on the side for the branch.
            feature(
                Shape::Box {
                    origin: [0.0, -0.015, 0.045],
                    size: [0.045, 0.030, 0.030],
                },
                Join::Add,
            ),
            feature(cylinder(0.020, 0.0, 0.2), Join::Cut),
            feature(cylinder(0.025, 0.1, 0.15), Join::Cut),
            feature(
                Shape::Box {
                    origin: [0.0, -0.005, 0.055],
                    size: [0.045, 0.010, 0.010],
                },
                Join::Cut,
            ),
            feature(
                Shape::Cylinder {
                    origin: [-0.040, 0.0, 0.0],
                    radius: 0.004,
                    height: 0.2,
                },
                Join::Cut,
            ),
        ],
    };
    let step = part.to_step("pipe").unwrap();
    let solid = vortia_cad::step::parse(step.as_bytes(), 2.0e-5)
        .unwrap()
        .surface;
    let found = cavities(&solid, 30.0).unwrap();
    assert_eq!(found.not_flat, 0);
    // The bore, and a bolt hole through each flange.
    assert_eq!(found.passages.len(), 3);
    for bolt in &found.passages[1..] {
        let due = PI * 0.004 * 0.004 * 0.012;
        assert!((bolt.volume / due - 1.0).abs() < 0.01, "{}", bolt.volume);
        assert_eq!(bolt.openings, 2);
    }
    let bore = &found.passages[0];
    assert_eq!(bore.openings, 3);
    let areas: Vec<f64> = bore.surface.part_places().iter().map(|p| p.0).collect();
    for (area, due) in areas.iter().zip([PI * 4.0e-4, PI * 4.0e-4, 1.0e-4]) {
        assert!((area / due - 1.0).abs() < 0.002, "{area} against {due}");
    }
    // The branch, from the round wall of the bore out to its flat end.
    let steps = 1000;
    let branch: f64 = (0..steps)
        .map(|i| {
            let y = -0.005 + 0.010 * (f64::from(i) + 0.5) / f64::from(steps);
            (0.045 - (4.0e-4 - y * y).sqrt()) * 0.010 * 0.010 / f64::from(steps)
        })
        .sum();
    let due = PI * (4.0e-4 * 0.15 + 6.25e-4 * 0.05) + branch;
    assert!(
        (bore.volume / due - 1.0).abs() < 0.002,
        "{} against {due}",
        bore.volume
    );
    assert!(bore.surface.summary().closed());
}

#[test]
fn a_rounded_mouth_is_closed_where_its_rounding_starts() {
    let (r, f, long) = (0.020, 0.004, 0.1);
    let part = Part {
        features: vec![
            feature(cylinder(0.030, 0.0, long), Join::Add),
            feature(cylinder(r, 0.0, long), Join::Cut),
            feature(
                Shape::Round {
                    points: vec![[-r, 0.0, 0.0]],
                    size: f,
                },
                Join::Add,
            ),
        ],
    };
    let found = cavities(&part.surface(1.0e-5).unwrap(), 30.0).unwrap();
    assert_eq!((found.passages.len(), found.not_flat), (1, 0));
    let bore = &found.passages[0];
    let areas: Vec<f64> = bore.surface.part_places().iter().map(|p| p.0).collect();
    assert!((areas[0] / (PI * (r + f) * (r + f)) - 1.0).abs() < 0.002);
    assert!((areas[1] / (PI * r * r) - 1.0).abs() < 0.002);
    let steps = 1000;
    let flare: f64 = (0..steps)
        .map(|i| {
            let left = f * (f64::from(i) + 0.5) / f64::from(steps);
            let wide = r + f - (f * f - left * left).sqrt();
            PI * wide * wide * f / f64::from(steps)
        })
        .sum();
    let due = flare + PI * r * r * (long - f);
    assert!(
        (bore.volume / due - 1.0).abs() < 0.002,
        "{} against {due}",
        bore.volume
    );
}
