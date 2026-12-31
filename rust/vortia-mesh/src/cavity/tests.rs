// SPDX-License-Identifier: GPL-3.0-or-later
//! Blocks made of unit cubes, whose passages have a volume that can be counted.

use super::*;

const SIZE: [i32; 3] = [7, 7, 10];

/// The surface of the cubes of a box of `SIZE` that `solid` says are there.
fn cubes(solid: impl Fn(i32, i32, i32) -> bool) -> Stl {
    let full = |[x, y, z]: [i32; 3]| {
        let within = [x, y, z].iter().zip(SIZE).all(|(&i, n)| i >= 0 && i < n);
        within && solid(x, y, z)
    };
    let mut out = Stl::default();
    let mut index: HashMap<[i32; 3], u32> = HashMap::new();
    for z in 0..SIZE[2] {
        for y in 0..SIZE[1] {
            for x in 0..SIZE[0] {
                let at = [x, y, z];
                if !full(at) {
                    continue;
                }
                for axis in 0..3 {
                    for far in [0, 1] {
                        let mut next = at;
                        next[axis] += 2 * far - 1;
                        if full(next) {
                            continue;
                        }
                        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                        let mut quad = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[i, j]| {
                            let mut p = at;
                            p[axis] += far;
                            p[u] += i;
                            p[v] += j;
                            *index.entry(p).or_insert_with(|| {
                                out.vertices.push(p.map(f64::from));
                                (out.vertices.len() - 1) as u32
                            })
                        });
                        if far == 0 {
                            quad.reverse();
                        }
                        let [a, b, c, d] = quad;
                        out.triangles.extend([[a, b, c], [a, c, d]]);
                    }
                }
            }
        }
    }
    assert!(out.summary().closed(), "{:?}", out.summary());
    out
}

/// Whether a cube is within `r` of the middle of the block, seen along z.
fn bore(r: i32, x: i32, y: i32) -> bool {
    (x - 3).abs() <= r && (y - 3).abs() <= r
}

fn check(passage: &Passage, volume: f64, areas: &[f64]) {
    let summary = passage.surface.summary();
    assert!(summary.closed(), "{summary:?}");
    assert_eq!(summary.degenerate, 0);
    assert!((passage.volume - volume).abs() < 1e-9, "{}", passage.volume);
    assert!(
        (summary.volume.unwrap() - volume).abs() < 1e-9,
        "{summary:?}"
    );
    assert_eq!(passage.openings, areas.len());
    for (n, (part, (area, _))) in passage
        .surface
        .parts
        .iter()
        .zip(passage.surface.part_places())
        .enumerate()
    {
        match areas.get(n) {
            Some(due) => {
                assert_eq!(part.name, format!("opening-{}", n + 1));
                assert!((area - due).abs() < 1e-9, "{}: {area}", part.name);
            }
            None => assert_eq!(part.name, format!("wall-{}", n + 1 - areas.len())),
        }
    }
}

fn only(solid: &Stl) -> Passage {
    let found = cavities(solid, 30.0).unwrap();
    assert_eq!((found.passages.len(), found.not_flat), (1, 0));
    found.passages[0].clone()
}

#[test]
fn a_straight_hole_is_a_passage_with_a_lid_at_each_end() {
    let passage = only(&cubes(|x, y, _| !bore(0, x, y)));
    check(&passage, 10.0, &[1.0, 1.0]);
    assert_eq!(passage.surface.parts.len(), 2 + 4);
}

#[test]
fn a_step_inside_does_not_cut_a_passage_in_two() {
    let passage = only(&cubes(|x, y, z| {
        !bore(if z < 4 { 2 } else { i32::from(z > 7) }, x, y)
    }));
    check(&passage, 4.0 * 25.0 + 4.0 + 2.0 * 9.0, &[25.0, 9.0]);
}

#[test]
fn a_branch_is_part_of_the_same_passage() {
    let passage = only(&cubes(|x, y, z| {
        !(bore(1, x, y) || (y == 3 && z == 5 && x > 3))
    }));
    check(&passage, 90.0 + 2.0, &[9.0, 9.0, 1.0]);
}

#[test]
fn holes_that_go_nowhere_and_closed_voids_are_not_passages() {
    let found = cavities(
        &cubes(|x, y, z| {
            let through = x == 1 && y == 1;
            let wide = (4..6).contains(&x) && y == 4;
            let blind = x == 1 && y == 5 && z > 3;
            let void = x == 3 && y == 1 && z == 4;
            !(through || wide || blind || void)
        }),
        30.0,
    )
    .unwrap();
    assert_eq!((found.passages.len(), found.not_flat), (2, 0));
    check(&found.passages[0], 20.0, &[2.0, 2.0]);
    check(&found.passages[1], 10.0, &[1.0, 1.0]);
}

#[test]
fn what_stands_in_a_passage_is_left_out_of_it() {
    // A rod as long as the hole, so that its ends are in the mouths.
    let rod = only(&cubes(|x, y, _| !bore(2, x, y) || bore(0, x, y)));
    check(&rod, 240.0, &[24.0, 24.0]);
    // A shorter one, held by a web.
    let held = only(&cubes(|x, y, z| {
        !bore(2, x, y) || (bore(0, x, y) && (2..8).contains(&z)) || (z == 5 && y == 3)
    }));
    check(&held, 250.0 - 6.0 - 4.0, &[25.0, 25.0]);
    // One that touches nothing.
    let loose = only(&cubes(|x, y, z| {
        !bore(2, x, y) || (bore(0, x, y) && z == 5)
    }));
    check(&loose, 249.0, &[25.0, 25.0]);
}

#[test]
fn a_groove_round_a_mouth_stays_out_of_the_passage() {
    let passage = only(&cubes(|x, y, z| {
        !(bore(0, x, y) || (z == 9 && bore(2, x, y) && !bore(1, x, y)))
    }));
    check(&passage, 10.0, &[1.0, 1.0]);
}

#[test]
fn a_mouth_that_is_not_flat_is_counted_and_left_out() {
    // The hole comes out at the edge of the block, half on the top and half on a side.
    let found = cavities(
        &cubes(|x, y, z| {
            !(x == 3 && y < 2 && z > 7 || bore(0, x, y) && z < 9 || x == 3 && y < 4 && z == 8)
        }),
        30.0,
    )
    .unwrap();
    assert_eq!((found.passages.len(), found.not_flat), (0, 1));
}

#[test]
fn an_open_surface_is_refused() {
    let mut open = cubes(|x, y, _| !bore(0, x, y));
    open.triangles.pop();
    let refused = cavities(&open, 30.0).unwrap_err();
    assert!(refused.to_string().contains("has to be closed"));
}
