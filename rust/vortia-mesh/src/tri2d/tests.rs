use super::*;
use crate::check::check;
use crate::geometry::MeshGeometry;
use crate::polymesh::PolyMesh;

fn seg(points: &[[f64; 2]], patch: &str) -> Segment {
    Segment {
        points: points.to_vec(),
        patch: patch.to_owned(),
        kind: "patch".to_owned(),
        size: None,
    }
}

/// A `w × h` rectangle, counter-clockwise from the lower left: the bottom is the wall, the right
/// the outlet, the top the wall and the left the inlet.
fn rectangle(w: f64, h: f64) -> Region {
    Region {
        loops: vec![vec![
            seg(&[[0.0, 0.0], [w, 0.0]], "bottom"),
            seg(&[[w, 0.0], [w, h]], "outlet"),
            seg(&[[w, h], [0.0, h]], "top"),
            seg(&[[0.0, h], [0.0, 0.0]], "inlet"),
        ]],
    }
}

fn planar(size: f64) -> Options {
    Options::new(size, Extrusion::Planar { thickness: 1.0 })
}

fn built(raw: RawPolyMesh) -> (PolyMesh, MeshGeometry) {
    let mesh = PolyMesh::from_raw(raw).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    (mesh, geo)
}

/// The smallest and largest angle of the triangles of a planar mesh, in degrees, read from the
/// front faces.
fn angles(mesh: &PolyMesh) -> (f64, f64) {
    let front = mesh.patch("frontAndBack").unwrap();
    let (mut lo, mut hi) = (f64::MAX, 0.0_f64);
    for f in front.faces() {
        let ids = mesh.face(f);
        if ids.len() != 3 || mesh.points().get(ids[0]).map_or(0.0, |p| p.z) < 0.5 {
            continue;
        }
        let p: Vec<_> = ids.iter().map(|&i| mesh.points()[i]).collect();
        for k in 0..3 {
            let (a, b, c) = (p[k], p[(k + 1) % 3], p[(k + 2) % 3]);
            let (u, v) = ((b.x - a.x, b.y - a.y), (c.x - a.x, c.y - a.y));
            let cos = (u.0 * v.0 + u.1 * v.1) / (u.0.hypot(u.1) * v.0.hypot(v.1));
            let angle = cos.clamp(-1.0, 1.0).acos().to_degrees();
            lo = lo.min(angle);
            hi = hi.max(angle);
        }
    }
    (lo, hi)
}

#[test]
fn a_rectangle_is_meshed_exactly_and_with_good_triangles() {
    let raw = mesh(&rectangle(2.0, 1.0), &planar(0.1)).unwrap();
    let (m, geo) = built(raw);
    let report = check(&m, &geo);
    assert!(report.is_ok(), "{:?}", report.failed_checks());
    // The prisms fill the rectangle, one unit thick.
    assert!(
        (geo.total_volume() - 2.0).abs() < 1e-9,
        "{}",
        geo.total_volume()
    );
    assert!(m.n_cells() > 300 && m.n_cells() < 1200, "{}", m.n_cells());
    let (lo, _) = angles(&m);
    assert!(lo > 19.0, "the thinnest triangle has a {lo}° angle");
    // Each side is its own patch, and the ends are empty.
    for name in ["bottom", "outlet", "top", "inlet"] {
        let p = m.patch(name).unwrap_or_else(|| panic!("no '{name}'"));
        assert!(p.size >= 10, "{name} has {} faces", p.size);
    }
    assert_eq!(m.patches().last().unwrap().name, "frontAndBack");
    assert_eq!(m.patches().last().unwrap().kind.name(), "empty");
    // The outlet has the faces of a length-1 side cut in tenths.
    let outlet = m.patch("outlet").unwrap();
    let mut area = 0.0_f64;
    for f in outlet.faces() {
        area += geo.face_areas[f].norm();
    }
    assert!((area - 1.0).abs() < 1e-9, "{area}");
}

#[test]
fn a_hole_is_left_out_and_its_wall_is_a_patch() {
    let mut region = rectangle(2.0, 1.0);
    // A square hole in the middle, 0.4 wide.
    region.loops.push(vec![
        seg(&[[0.8, 0.3], [0.8, 0.7]], "cylinder"),
        seg(&[[0.8, 0.7], [1.2, 0.7]], "cylinder"),
        seg(&[[1.2, 0.7], [1.2, 0.3]], "cylinder"),
        seg(&[[1.2, 0.3], [0.8, 0.3]], "cylinder"),
    ]);
    let (m, geo) = built(mesh(&region, &planar(0.08)).unwrap());
    assert!(check(&m, &geo).is_ok());
    assert!((geo.total_volume() - (2.0 - 0.16)).abs() < 1e-9);
    let wall = m.patch("cylinder").unwrap();
    assert!(wall.size >= 20);
    let mut length = 0.0_f64;
    for f in wall.faces() {
        length += geo.face_areas[f].norm();
    }
    assert!((length - 1.6).abs() < 1e-9, "{length}");
}

#[test]
fn a_finer_segment_gets_finer_cells_and_the_mesh_grades_away_from_it() {
    let uniform = mesh(&rectangle(2.0, 1.0), &planar(0.1)).unwrap();
    let mut graded = rectangle(2.0, 1.0);
    if let Some(bottom) = graded.loops.first_mut().and_then(|l| l.first_mut()) {
        bottom.size = Some(0.02);
    }
    let raw = mesh(&graded, &planar(0.1)).unwrap();
    let (m, geo) = built(raw);
    assert!(check(&m, &geo).is_ok());
    assert!((geo.total_volume() - 2.0).abs() < 1e-9);
    let n_uniform = built(uniform).0.n_cells();
    assert!(
        m.n_cells() > n_uniform,
        "{} against {n_uniform}",
        m.n_cells()
    );
    // The cells at the bottom are smaller than the ones at the top.
    let (mut near, mut far) = ((0.0, 0), (0.0, 0));
    for c in 0..m.n_cells() {
        let y = geo.cell_centres[c].y;
        let v = geo.cell_volumes[c];
        if y < 0.15 {
            near = (near.0 + v, near.1 + 1);
        } else if y > 0.85 {
            far = (far.0 + v, far.1 + 1);
        }
    }
    let (near, far) = (near.0 / near.1 as f64, far.0 / far.1 as f64);
    assert!(near * 4.0 < far, "{near} against {far}");
    let (lo, _) = angles(&m);
    assert!(lo > 19.0, "{lo}");
}

#[test]
fn an_arc_boundary_is_followed_by_its_chords() {
    // A half disc of radius 1 on the axis: the chords of the arc are the curved wall.
    let n = 40;
    let arc: Vec<[f64; 2]> = (0..=n)
        .map(|i| {
            let a = std::f64::consts::PI * i as f64 / n as f64;
            [a.cos(), a.sin()]
        })
        .collect();
    let region = Region {
        loops: vec![vec![
            seg(&arc, "wall"),
            seg(&[[-1.0, 0.0], [1.0, 0.0]], "floor"),
        ]],
    };
    let (m, geo) = built(mesh(&region, &planar(0.1)).unwrap());
    assert!(check(&m, &geo).is_ok());
    // The polygon's area, from the chords: (n/2) sin(π/n).
    let polygon = (n as f64 / 2.0) * (std::f64::consts::PI / n as f64).sin();
    assert!(
        (geo.total_volume() - polygon).abs() < 1e-9,
        "{}",
        geo.total_volume()
    );
}

#[test]
fn the_wedge_of_a_duct_has_its_axis_collapsed() {
    // A duct 1 long and 0.2 in radius about the x axis.
    let region = Region {
        loops: vec![vec![
            seg(&[[0.0, 0.0], [1.0, 0.0]], "axis"),
            seg(&[[1.0, 0.0], [1.0, 0.2]], "outlet"),
            seg(&[[1.0, 0.2], [0.0, 0.2]], "wall"),
            seg(&[[0.0, 0.2], [0.0, 0.0]], "inlet"),
        ]],
    };
    let options = Options::new(0.02, Extrusion::Wedge { degrees: 5.0 });
    let (m, geo) = built(mesh(&region, &options).unwrap());
    let report = check(&m, &geo);
    assert!(report.is_ok(), "{:?}", report.failed_checks());
    // The axis has no faces, so there is no patch for it.
    assert!(m.patch("axis").is_none());
    assert_eq!(m.patch("wedgeFront").unwrap().kind.name(), "wedge");
    assert_eq!(m.patch("wedgeBack").unwrap().kind.name(), "wedge");
    // The volume of the 5° wedge of a cylinder: (5/360) π r² L.
    let exact = 5.0 / 360.0 * std::f64::consts::PI * 0.2 * 0.2;
    assert!(
        (geo.total_volume() - exact).abs() < 0.01 * exact,
        "{}",
        geo.total_volume()
    );
}

#[test]
fn a_region_that_cannot_be_meshed_is_refused_not_panicked_on() {
    let ok = rectangle(1.0, 1.0);
    // Bad numbers.
    for size in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(mesh(&ok, &planar(size)).is_err(), "{size}");
    }
    assert!(
        mesh(
            &ok,
            &Options::new(0.1, Extrusion::Planar { thickness: 0.0 })
        )
        .is_err()
    );
    assert!(mesh(&ok, &Options::new(0.1, Extrusion::Wedge { degrees: 9.0 })).is_err());
    let mut o = planar(0.1);
    o.min_angle = 40.0;
    assert!(mesh(&ok, &o).is_err());
    // No loops, no segments, one point, not a number, a gap in the loop.
    assert!(mesh(&Region::default(), &planar(0.1)).is_err());
    assert!(
        mesh(
            &Region {
                loops: vec![vec![]]
            },
            &planar(0.1)
        )
        .is_err()
    );
    assert!(
        mesh(
            &Region {
                loops: vec![vec![seg(&[[0.0, 0.0]], "x")]]
            },
            &planar(0.1)
        )
        .is_err()
    );
    let mut nan = rectangle(1.0, 1.0);
    nan.loops[0][0].points[1] = [f64::NAN, 0.0];
    assert!(mesh(&nan, &planar(0.1)).is_err());
    let mut gap = rectangle(1.0, 1.0);
    gap.loops[0][1].points[0] = [1.0, 0.3];
    let err = mesh(&gap, &planar(0.1)).unwrap_err().to_string();
    assert!(err.contains("meet end to end"), "{err}");
    // A boundary that crosses itself (a bow tie).
    let bow = Region {
        loops: vec![vec![
            seg(&[[0.0, 0.0], [1.0, 1.0]], "a"),
            seg(&[[1.0, 1.0], [1.0, 0.0]], "b"),
            seg(&[[1.0, 0.0], [0.0, 1.0]], "c"),
            seg(&[[0.0, 1.0], [0.0, 0.0]], "d"),
        ]],
    };
    let err = mesh(&bow, &planar(0.1)).unwrap_err().to_string();
    assert!(err.contains("crosses itself"), "{err}");
    // So many cells that the limit stops it.
    let mut big = planar(0.001);
    big.max_cells = 5_000;
    assert!(mesh(&rectangle(1.0, 1.0), &big).is_err());
    // Two points on top of each other.
    let twice = Region {
        loops: vec![vec![
            seg(&[[0.0, 0.0], [1.0, 0.0], [1.0, 0.0]], "a"),
            seg(&[[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]], "b"),
        ]],
    };
    let _ = mesh(&twice, &planar(0.2));
}

#[test]
fn a_long_thin_duct_is_meshed() {
    let (m, geo) = built(mesh(&rectangle(578.0, 50.0), &planar(6.0)).unwrap());
    assert!(check(&m, &geo).is_ok());
    assert!(m.n_cells() < 5000, "{}", m.n_cells());
}

/// The flat triangulation fills the region exactly and names its boundary edges.
#[test]
fn triangulate_fills_the_region_and_names_its_edges() {
    let t = triangulate(&rectangle(2.0, 1.0), &planar(0.25)).unwrap();
    let area: f64 = t
        .triangles
        .iter()
        .map(|tri| {
            let p = |i: usize| t.points[tri[i]];
            0.5 * ((p(1)[0] - p(0)[0]) * (p(2)[1] - p(0)[1])
                - (p(2)[0] - p(0)[0]) * (p(1)[1] - p(0)[1]))
        })
        .sum();
    assert!((area - 2.0).abs() < 1e-9, "area {area}");
    assert!(t.triangles.len() > 20);
    // Every edge named "bottom" lies on y = 0, and the four lines are all present.
    for name in ["bottom", "outlet", "top", "inlet"] {
        assert!(t.patches.iter().any(|p| p == name), "{name}");
    }
    let bottom = t.patches.iter().position(|p| p == "bottom").unwrap();
    let on_bottom: Vec<_> = t.edges.iter().filter(|e| e.2 == bottom).collect();
    assert!(!on_bottom.is_empty());
    for e in on_bottom {
        assert!(t.points[e.0][1].abs() < 1e-12 && t.points[e.1][1].abs() < 1e-12);
    }
}

fn walled(mut region: Region, names: &[&str]) -> Region {
    for loop_ in &mut region.loops {
        for s in loop_ {
            if names.contains(&s.patch.as_str()) {
                s.kind = "wall".to_owned();
            }
        }
    }
    region
}

fn layered(size: f64, first: f64, count: usize) -> Options {
    let mut o = planar(size);
    o.layers = Some(Layers {
        first,
        growth: 1.2,
        count,
    });
    o
}

/// The area of a patch's faces (the thickness is one).
fn patch_area(m: &PolyMesh, geo: &MeshGeometry, name: &str) -> f64 {
    m.patch(name)
        .map_or(0.0, |p| p.faces().map(|f| geo.face_areas[f].norm()).sum())
}

/// The distances from `y = 0` of the points above the bottom wall of a channel.
fn heights(m: &PolyMesh) -> Vec<f64> {
    let mut ys: Vec<f64> = m.points().iter().map(|p| p.y).collect();
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    ys
}

#[test]
fn layers_fill_the_channel_and_meet_the_interior_node_for_node() {
    let region = walled(rectangle(2.0, 1.0), &["bottom", "top"]);
    let raw = mesh(&region, &layered(0.1, 0.01, 5)).unwrap();
    let (m, geo) = built(raw);
    let report = check(&m, &geo);
    assert!(report.open_cells == 0, "{:?}", report.failed_checks());
    assert_eq!(report.non_positive_volumes, 0);
    assert_eq!(report.wrongly_oriented, 0);
    assert!(
        (geo.total_volume() - 2.0).abs() < 1e-9,
        "{}",
        geo.total_volume()
    );
    // The walls keep their names and their area; so do the inlet and the outlet.
    assert!((patch_area(&m, &geo, "bottom") - 2.0).abs() < 1e-9);
    assert!((patch_area(&m, &geo, "top") - 2.0).abs() < 1e-9);
    assert!((patch_area(&m, &geo, "inlet") - 1.0).abs() < 1e-9);
    assert!((patch_area(&m, &geo, "outlet") - 1.0).abs() < 1e-9);
    // The first point row above the bottom is the first layer, then they grow by 20 %.
    let ys = heights(&m);
    assert!((ys[1] - 0.01).abs() < 1e-9, "{:?}", &ys[..4]);
    assert!((ys[2] - 0.022).abs() < 1e-9, "{:?}", &ys[..4]);
    // Each wall carries 20 columns of 5 quadrilateral cells, none of them thicker than 0.03.
    let thin = (0..m.n_cells())
        .filter(|&c| geo.cell_volumes[c] < 0.0025)
        .count();
    assert!(thin >= 200, "{thin}");
}

#[test]
fn layers_follow_a_bend_that_turns_into_the_flow_and_one_that_turns_away() {
    // A contraction: the top wall steps down (a concave bend) and back up (a convex one).
    let region = Region {
        loops: vec![vec![
            seg(&[[0.0, 0.0], [3.0, 0.0]], "bottom"),
            seg(&[[3.0, 0.0], [3.0, 1.0]], "outlet"),
            seg(&[[3.0, 1.0], [2.0, 1.0], [1.5, 0.6], [0.0, 0.6]], "top"),
            seg(&[[0.0, 0.6], [0.0, 0.0]], "inlet"),
        ]],
    };
    let region = walled(region, &["bottom", "top"]);
    let raw = mesh(&region, &layered(0.1, 0.01, 4)).unwrap();
    let (m, geo) = built(raw);
    let report = check(&m, &geo);
    assert_eq!(report.open_cells, 0, "{:?}", report.failed_checks());
    assert_eq!(report.non_positive_volumes, 0);
    assert_eq!(report.wrongly_oriented, 0);
    // 3 × 0.6 below the step plus the trapezoid up to x = 3.
    let area = 1.5 * 0.6 + 0.5 * (0.6 + 1.0) * 0.5 + 1.0 * 1.0;
    assert!(
        (geo.total_volume() - area).abs() < 1e-9,
        "{} {area}",
        geo.total_volume()
    );
    let length = 1.5 + (0.5f64).hypot(0.4) + 1.0;
    assert!((patch_area(&m, &geo, "top") - length).abs() < 1e-9);
}

#[test]
fn layers_go_all_round_a_body_in_the_stream() {
    let n = 32;
    let circle: Vec<[f64; 2]> = (0..=n)
        .map(|i| {
            let t = -2.0 * std::f64::consts::PI * f64::from(i) / f64::from(n);
            [1.5 + 0.3 * t.cos(), 1.0 + 0.3 * t.sin()]
        })
        .collect();
    let mut region = rectangle(3.0, 2.0);
    region.loops.push(vec![seg(&circle, "body")]);
    let region = walled(region, &["body"]);
    let raw = mesh(&region, &layered(0.15, 0.01, 4)).unwrap();
    let (m, geo) = built(raw);
    let report = check(&m, &geo);
    assert_eq!(report.open_cells, 0, "{:?}", report.failed_checks());
    assert_eq!(report.non_positive_volumes, 0);
    let polygon =
        0.5 * f64::from(n) * 0.3 * 0.3 * (2.0 * std::f64::consts::PI / f64::from(n)).sin();
    assert!(
        (geo.total_volume() - (6.0 - polygon)).abs() < 1e-9,
        "{}",
        geo.total_volume()
    );
    assert!(
        (patch_area(&m, &geo, "body")
            - 2.0 * 0.3 * f64::from(n) * (std::f64::consts::PI / f64::from(n)).sin())
        .abs()
            < 1e-9
    );
}

#[test]
fn layers_too_thick_for_the_geometry_are_refused_with_the_reason() {
    let region = walled(rectangle(2.0, 1.0), &["bottom", "top"]);
    // 40 layers of 0.1 growing by 20 % are far thicker than the channel is high.
    let mut o = layered(0.1, 0.1, 40);
    let err = mesh(&region, &o).unwrap_err().to_string();
    assert!(
        err.contains("thick") || err.contains("cross") || err.contains("long"),
        "{err}"
    );
    o.layers = Some(Layers {
        first: 0.01,
        growth: 3.0,
        count: 3,
    });
    assert!(
        mesh(&region, &o)
            .unwrap_err()
            .to_string()
            .contains("growth")
    );
}

#[test]
fn a_region_without_walls_has_nothing_to_put_layers_on() {
    let err = mesh(&rectangle(2.0, 1.0), &layered(0.1, 0.01, 3))
        .unwrap_err()
        .to_string();
    assert!(err.contains("no wall"), "{err}");
}

/// A plate with a hole whose wall may have layers, and a circle around it that no cell crosses.
#[test]
fn a_curve_inside_the_region_is_kept_and_has_no_patch() {
    let circle = |r: f64, name: &str, kind: &str| {
        let n = 48;
        let at = |k: usize| {
            let a = std::f64::consts::TAU * (k % n) as f64 / n as f64;
            [2.0 + r * a.cos(), 2.0 + r * a.sin()]
        };
        vec![Segment {
            points: (0..=n).map(at).collect(),
            patch: name.to_owned(),
            kind: kind.to_owned(),
            size: None,
        }]
    };
    let mut region = rectangle(4.0, 4.0);
    region.loops.push(circle(0.5, "hole", "wall"));
    region.loops.push(circle(1.2, "edge", INNER));
    for layers in [None, Some((0.02, 1.2, 4))] {
        let mut options = planar(0.2);
        options.layers = layers.map(|(first, growth, count)| Layers {
            first,
            growth,
            count,
        });
        let (mesh, geo) = built(mesh(&region, &options).unwrap());
        assert!(mesh.patch("edge").is_none());
        assert!(mesh.patch("hole").is_some());
        let volume: f64 = geo.cell_volumes.iter().sum();
        let hole = 24.0 * 0.25 * (std::f64::consts::TAU / 48.0).sin();
        assert!((volume - (16.0 - hole)).abs() < 1.0e-9, "{volume}");
        let (mut within, mut without) = (0, 0);
        for face in mesh.patch("frontAndBack").unwrap().faces() {
            let radii: Vec<f64> = (mesh.face(face).iter())
                .map(|&i| mesh.points()[i])
                .map(|p| (p.x - 2.0).hypot(p.y - 2.0))
                .collect();
            // The points on the curve are between the arc and its chords.
            if radii.iter().all(|&r| r < 1.2 + 1.0e-9) {
                within += 1;
            } else {
                assert!(radii.iter().all(|&r| r > 1.197), "{radii:?}");
                without += 1;
            }
        }
        assert!(within > 100 && without > 100, "{within} {without}");
    }
}

/// Three layers between a floor and a roof that rises along x, with the floor and the roof of the
/// second half in the patch of the outlet's side.
#[test]
fn layers_are_stacked_under_a_roof_that_rises() {
    let made = stack(
        &rectangle(2.0, 1.0),
        &planar(0.2),
        &Stack {
            levels: &[0.0, 0.2, 0.6, 1.0],
            height: &|p| 1.0 + 0.5 * p[0],
            patches: &[("floor", "wall"), ("top", "patch")],
            of: &|p| usize::from(p[0] > 1.0),
        },
    )
    .unwrap();
    let flat = mesh(&rectangle(2.0, 1.0), &planar(0.2)).unwrap();
    let cells = flat.owner.iter().max().unwrap() + 1;
    let (mesh, geo) = built(made);
    assert_eq!(mesh.n_cells(), 3 * cells);
    let report = check(&mesh, &geo);
    assert!(report.is_ok(), "{:?}", report.failed_checks());
    let volume: f64 = geo.cell_volumes.iter().sum();
    assert!((volume - 3.0).abs() < 1.0e-9, "{volume}");
    let area = |name: &str| -> [f64; 3] {
        let faces = mesh.patch(name).unwrap().faces();
        faces.fold([0.0; 3], |a, f| {
            let n = geo.face_areas[f];
            [a[0] + n.x, a[1] + n.y, a[2] + n.z]
        })
    };
    // The inlet is a metre high and the outlet two.
    assert!((area("inlet")[0] + 1.0).abs() < 1.0e-9);
    assert!((area("outlet")[0] - 2.0).abs() < 1.0e-9);
    // Together the floor, the roof and the side they share a name with close the rest.
    let (floor, top, bottom) = (area("floor"), area("top"), area("bottom"));
    assert!(
        (floor[0] + top[0] + 1.0).abs() < 1.0e-9,
        "{floor:?} {top:?}"
    );
    assert!((top[1] + bottom[1]).abs() < 1.0e-9 && bottom[1] < -2.9);
    assert!((floor[2] + top[2]).abs() < 1.0e-9);
    let flat_levels = |levels: &[f64]| {
        let layers = Stack {
            levels,
            height: &|_| 1.0,
            patches: &[("floor", "wall")],
            of: &|_| 0,
        };
        stack(&rectangle(2.0, 1.0), &planar(0.2), &layers)
    };
    assert!(flat_levels(&[0.0, 1.0]).is_ok());
    assert!(flat_levels(&[0.0]).is_err() && flat_levels(&[0.0, 0.5, 0.4, 1.0]).is_err());
}

/// A sixth of a ring between two lines that bend and end straight outwards, with a round body nearer to one of them.
fn passage(angle: f64) -> (Region, Options) {
    let at = |r: f64, a: f64| [r * a.cos(), r * a.sin()];
    let side = |from: f64| -> Vec<[f64; 2]> {
        let bend = |i: usize| {
            (
                1.0 + 0.05 * i as f64,
                0.02 * (i.min(16) * i.min(16)) as f64 / 6.4,
            )
        };
        (0..=20).map(|i| at(bend(i).0, from - bend(i).1)).collect()
    };
    let arc = |r: f64, from: f64, to: f64| -> Vec<[f64; 2]> {
        let a = |i: usize| from + (to - from) * i as f64 / 24.0;
        (0..=24).map(|i| at(r, a(i))).collect()
    };
    let back = |mut line: Vec<[f64; 2]>| {
        line.reverse();
        line
    };
    let (low, high) = (0.3, 0.3 + angle);
    let edge = side(0.0)[18];
    let (r, turned) = (edge[0].hypot(edge[1]), edge[1].atan2(edge[0]));
    let out = 0.02 * 256.0 / 6.4;
    let centre = at(1.35, 0.31);
    let body: Vec<[f64; 2]> = (0..=30)
        .map(|i| at(0.08, -std::f64::consts::TAU * i as f64 / 30.0))
        .map(|p| [centre[0] + p[0], centre[1] + p[1]])
        .collect();
    let mut region = Region {
        loops: vec![
            vec![
                seg(&side(low), "low"),
                seg(&arc(2.0, low - out, high - out), "outlet"),
                seg(&back(side(high)), "high"),
                seg(&back(arc(1.0, low, high)), "inlet"),
            ],
            vec![seg(&body, "body")],
            vec![seg(&arc(r, low + turned, high + turned), "zone")],
        ],
    };
    for side in [0, 2] {
        region.loops[0][side].size = Some(0.1);
    }
    region.loops[1][0].kind = "wall".into();
    region.loops[1][0].points[30] = region.loops[1][0].points[0];
    region.loops[2][0].kind = INNER.into();
    let mut options = layered(0.03, 0.002, 4);
    options.max_size = 0.15;
    options.max_cells = 20_000;
    options.turned = Some(Turned {
        patches: ["low".into(), "high".into()],
        angle,
    });
    (region, options)
}

/// The two sides of a passage get the same faces, one turned from the other, also where only one
/// of them has something near that asks for finer ones.
#[test]
fn the_sides_of_a_passage_meet() {
    let (region, options) = passage(std::f64::consts::PI / 3.0);
    let levels = Stack {
        levels: &[0.0, 0.4, 1.0],
        height: &|p| 0.3 - 0.1 * p[0].hypot(p[1]),
        patches: &[("floor", "wall")],
        of: &|_| 0,
    };
    for raw in [
        mesh(&region, &options).unwrap(),
        stack(&region, &options, &levels).unwrap(),
    ] {
        let (own, geo) = built(raw);
        assert!(own.patch("zone").is_none());
        let mut faces = ["low", "high"].map(|name| -> Vec<_> {
            let faces = own.patch(name).unwrap().faces();
            faces.map(|f| geo.face_centres[f]).collect()
        });
        assert!(faces[0].len() > 10 && faces[0].len() == faces[1].len());
        let (s, c) = std::f64::consts::FRAC_PI_3.sin_cos();
        for p in &mut faces[0] {
            (p.x, p.y) = (c * p.x - s * p.y, s * p.x + c * p.y);
        }
        for p in &faces[0] {
            let near = |q: &vortia_core::Vec3| (*q - *p).norm() < 1.0e-9;
            assert_eq!(faces[1].iter().filter(|q| near(q)).count(), 1, "{p:?}");
        }
    }
    // Without being told, they do not.
    let (region, mut options) = passage(std::f64::consts::PI / 3.0);
    options.turned = None;
    let (own, _) = built(mesh(&region, &options).unwrap());
    let count = |name: &str| own.patch(name).unwrap().size;
    assert_ne!(count("low"), count("high"));
}

#[test]
fn sides_that_are_not_the_same_line_are_refused() {
    let (region, mut options) = passage(std::f64::consts::PI / 3.0);
    options.turned.as_mut().unwrap().angle = 1.0;
    let said = mesh(&region, &options).unwrap_err().to_string();
    assert!(said.contains("'low' and 'high'"), "{said}");
    // An inner curve that ends in the middle of nowhere.
    let (mut region, options) = passage(std::f64::consts::PI / 3.0);
    region.loops[2][0].points.pop();
    let said = mesh(&region, &options).unwrap_err().to_string();
    assert!(said.contains("not closed"), "{said}");
}
