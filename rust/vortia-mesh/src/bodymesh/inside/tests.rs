use super::*;
use crate::elbow::MixingElbow;
use crate::{MeshGeometry, MeshReport, PolyMesh, check};

const INCH: f64 = 0.0254;

fn patches(surface: &Stl, side: u8) -> Vec<InsidePatch> {
    surface
        .parts
        .iter()
        .map(|p| {
            let (name, kind) = match p.name.as_str() {
                "symmetry" => ("symmetry", SideKind::Symmetry),
                "wall" | "wall-side" => ("wall", SideKind::Wall),
                other => (other, SideKind::Patch),
            };
            let fine = matches!(p.name.as_str(), "wall-side" | "hot-inlet");
            InsidePatch {
                name: name.into(),
                kind,
                level: if fine { side } else { 0 },
            }
        })
        .collect()
}

fn spec(surface: &Stl, cell: f64, layers: usize) -> InsideSpec {
    InsideSpec {
        cell,
        patches: patches(surface, 1),
        regions: Vec::new(),
        layers: (layers > 0).then_some(LayerSpec {
            count: layers,
            first: 0.05 * cell,
            ratio: 1.3,
            reach: 0.5,
        }),
        max_cells: 500_000,
    }
}

fn made(surface: &Stl, spec: &InsideSpec) -> (PolyMesh, MeshGeometry, MeshReport, InsideStats) {
    let (raw, stats) = mesh_inside(surface, spec).unwrap();
    let mesh = PolyMesh::from_raw(raw).unwrap();
    let geometry = MeshGeometry::compute(&mesh);
    let report = check(&mesh, &geometry);
    assert_eq!(report.non_positive_volumes, 0);
    assert_eq!(report.open_cells, 0);
    assert_eq!(report.wrongly_oriented, 0);
    assert!(report.upper_triangular);
    (mesh, geometry, report, stats)
}

/// The area vector of a patch.
fn area(mesh: &PolyMesh, geometry: &MeshGeometry, name: &str) -> [f64; 3] {
    let patch = mesh.patches().iter().find(|p| p.name == name).unwrap();
    let mut sum = [0.0; 3];
    for a in &geometry.face_areas[patch.faces()] {
        sum = [sum[0] + a.x, sum[1] + a.y, sum[2] + a.z];
    }
    sum
}

/// The surface turned about an axis that is not one of the grid's.
fn turned(surface: &Stl) -> Stl {
    let axis = unit([1.0, 2.0, 0.7]);
    let (sin, cos) = 0.6f64.sin_cos();
    let mut out = surface.clone();
    for v in &mut out.vertices {
        let c = cross(axis, *v);
        let d = dot(axis, *v) * (1.0 - cos);
        *v = [0, 1, 2].map(|a| v[a] * cos + c[a] * sin + axis[a] * d);
    }
    out
}

#[test]
fn the_inside_of_an_elbow_keeps_its_volume_and_its_openings() {
    let surface = MixingElbow::default().surface().unwrap();
    let volume = surface.summary().volume.unwrap();
    for layers in [0, 5] {
        let (mesh, geometry, report, stats) = made(&surface, &spec(&surface, 0.25 * INCH, layers));
        assert!((report.total_volume / volume - 1.0).abs() < 2e-3);
        assert_eq!(stats.dropped, 0);
        assert_eq!(stats.snapping.snapped, stats.snapping.wall_points);
        assert_eq!(stats.cells, mesh.n_cells());
        let names: Vec<&str> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["cold-inlet", "hot-inlet", "outlet", "symmetry", "wall"]
        );
        // Half a disc of 4 inches at the ends of the main pipe, half a disc of 1 at the side.
        let half = |d: f64| std::f64::consts::PI * (d * INCH).powi(2) / 8.0;
        for (name, axis, sign, d) in [
            ("cold-inlet", 0, -1.0, 4.0),
            ("hot-inlet", 1, -1.0, 1.0),
            ("outlet", 1, 1.0, 4.0),
        ] {
            let a = area(&mesh, &geometry, name);
            assert!(
                (sign * a[axis] / half(d) - 1.0).abs() < 0.02,
                "{name} {a:?}"
            );
        }
        // The symmetry plane is flat to the last figure: the solver asks for it.
        let plane = &mesh.patches()[3];
        for f in plane.faces() {
            for p in mesh.face_points(f) {
                assert!(p.z.abs() < 1e-12, "{p:?}");
            }
        }
        // The layers end on the openings: those have more faces with them.
        assert_eq!(stats.layering.cells > 0, layers > 0);
    }
}

#[test]
fn a_part_that_does_not_follow_the_axes_is_meshed_too() {
    let surface = turned(&MixingElbow::default().surface().unwrap());
    let volume = surface.summary().volume.unwrap();
    let (mesh, geometry, report, stats) = made(&surface, &spec(&surface, 0.25 * INCH, 4));
    // Where the layers do not fit there are none, and that is in few places.
    assert!(stats.layering.cells > 4 * 4000);
    assert!(stats.layering.bare < 50, "{:?}", stats.layering);
    assert!(report.skewness.unwrap().max <= 4.0);
    assert!(report.non_orthogonality.unwrap().max <= 75.0);
    assert!((report.total_volume / volume - 1.0).abs() < 0.01);
    let half = std::f64::consts::PI * (4.0 * INCH).powi(2) / 8.0;
    for name in ["cold-inlet", "outlet"] {
        let a = area(&mesh, &geometry, name);
        assert!((dot(a, a).sqrt() / half - 1.0).abs() < 0.02, "{name}");
    }
}

/// A box of three sizes with a part for each side.
fn block(size: [f64; 3]) -> Stl {
    let corner = |k: u32| [0, 1, 2].map(|a| if k >> a & 1 == 1 { size[a] } else { 0.0 });
    let sides = [
        ("in", [0u32, 4, 6, 2]),
        ("out", [1, 3, 7, 5]),
        ("low", [0, 1, 5, 4]),
        ("high", [2, 6, 7, 3]),
        ("front", [0, 2, 3, 1]),
        ("back", [4, 5, 7, 6]),
    ];
    Stl {
        vertices: (0..8).map(corner).collect(),
        triangles: sides
            .iter()
            .flat_map(|(_, [a, b, c, d])| [[*a, *b, *c], [*a, *c, *d]])
            .collect(),
        parts: sides
            .iter()
            .enumerate()
            .map(|(k, (name, _))| SurfacePart {
                name: (*name).into(),
                start: 2 * k,
                end: 2 * k + 2,
            })
            .collect(),
    }
}

fn block_spec(surface: &Stl, walls: &[&str], layers: Option<LayerSpec>) -> InsideSpec {
    InsideSpec {
        cell: 0.1,
        patches: surface
            .parts
            .iter()
            .map(|p| InsidePatch {
                name: p.name.clone(),
                kind: if walls.contains(&p.name.as_str()) {
                    SideKind::Wall
                } else {
                    SideKind::Patch
                },
                level: 0,
            })
            .collect(),
        regions: Vec::new(),
        layers,
        max_cells: 100_000,
    }
}

#[test]
fn the_layers_of_a_flat_wall_are_as_thick_as_asked_up_to_the_openings() {
    let surface = block([1.0, 0.5, 0.5]);
    let layers = LayerSpec {
        count: 3,
        first: 0.004,
        ratio: 1.5,
        reach: 0.5,
    };
    let (mesh, geometry, report, stats) =
        made(&surface, &block_spec(&surface, &["low"], Some(layers)));
    assert_eq!(stats.layering.cells, 3 * 50);
    assert_eq!(stats.layering.thinned, 0);
    assert!((report.total_volume - 0.25).abs() < 1e-12);
    // The cells on the wall are 0.1 x 0.1 x 0.004, those at the ends of it too.
    let low = mesh.patches().iter().find(|p| p.name == "low").unwrap();
    for f in low.faces() {
        let v = geometry.cell_volumes[mesh.owner()[f]];
        assert!((v - 4e-5).abs() < 1e-12, "{v}");
    }
    // Each opening has a row of three more faces along the wall.
    let faces = |name: &str| mesh.patches().iter().find(|p| p.name == name).unwrap().size;
    assert_eq!((faces("in"), faces("out")), (25 + 15, 25 + 15));
    assert_eq!((faces("front"), faces("back")), (50 + 30, 50 + 30));
    assert_eq!(faces("high"), 50);
}

#[test]
fn layers_meet_in_the_corner_of_two_walls() {
    let surface = block([1.0, 0.5, 0.5]);
    let layers = LayerSpec {
        count: 3,
        first: 0.004,
        ratio: 1.5,
        reach: 0.5,
    };
    let walls = ["low", "high", "front", "back"];
    let (_, _, report, _) = made(&surface, &block_spec(&surface, &walls, Some(layers)));
    assert!((report.total_volume - 0.25).abs() < 1e-12);
}

#[test]
fn a_surface_without_names_is_split_at_its_sharp_edges() {
    let mut surface = block([1.0, 0.5, 0.5]);
    surface.parts.clear();
    let split = split_at_sharp_edges(&surface, SHARP_ANGLE).unwrap();
    assert_eq!(split.parts.len(), 6);
    assert!(split.part_of_each().is_some());
    assert_eq!(split.parts[5].name, "face6");
    // The elbow's own pieces, from its shape alone: the pipes' walls meet at an edge.
    let mut elbow = MixingElbow::default().surface().unwrap();
    elbow.parts.clear();
    let split = split_at_sharp_edges(&elbow, SHARP_ANGLE).unwrap();
    assert_eq!(split.parts.len(), 6);
}

#[test]
fn what_cannot_be_meshed_says_why() {
    let surface = block([1.0, 0.5, 0.5]);
    let good = block_spec(&surface, &["low"], None);
    let why = |s: &Stl, spec: &InsideSpec| mesh_inside(s, spec).unwrap_err().to_string();
    let mut open = surface.clone();
    open.triangles.pop();
    open.parts[5].end -= 1;
    assert!(why(&open, &good).contains("not watertight"));
    let mut unnamed = surface.clone();
    unnamed.parts.clear();
    assert!(why(&unnamed, &good).contains("no named pieces"));
    let mut few = good.clone();
    few.patches.pop();
    assert!(why(&surface, &few).contains("6 pieces and 5"));
    let mut zero = good.clone();
    zero.cell = 0.0;
    assert!(why(&surface, &zero).contains("above zero"));
    let mut nan = good.clone();
    nan.cell = f64::NAN;
    assert!(why(&surface, &nan).contains("above zero"));
    let mut tiny = good.clone();
    tiny.cell = 1e-9;
    assert!(why(&surface, &tiny).contains("4096"));
    let mut many = good.clone();
    many.cell = 0.01;
    many.max_cells = 1000;
    assert!(why(&surface, &many).contains("limit"));
    let mut two = good.clone();
    two.patches[0].name = "low".into();
    assert!(why(&surface, &two).contains("two kinds"));
}
