use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use vortia_mesh::stl::Stl;
use vortia_mesh::{MeshGeometry, PolyMesh, check};

use super::*;

fn nozzle(kind: NozzleKind) -> Nozzle {
    Nozzle::new(kind)
}

/// A coarse nozzle that a test can run a few iterations of.
fn coarse(kind: NozzleKind) -> Nozzle {
    Nozzle {
        converging_segments: 4,
        diverging_segments: 6,
        axial_cells_per_segment: 2,
        radial_cells: 8,
        ..nozzle(kind)
    }
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap()
}

/// The cells of the zone that turns.
fn turning_cells(dir: &Path) -> HashSet<usize> {
    let zones = read(dir, "constant/polyMesh/cellZones");
    let list = zones.split("List<label>").nth(1).unwrap();
    list[list.find('(').unwrap()..]
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

fn end_at(dir: &Path, iterations: usize) {
    let path = dir.join("system/controlDict");
    let text = read(dir, "system/controlDict");
    let text: Vec<String> = text
        .lines()
        .map(|line| match line.split_whitespace().next() {
            Some("endTime" | "writeInterval") => {
                let key = line.split_whitespace().next().unwrap_or_default();
                format!("{key} {iterations};")
            }
            _ => line.to_owned(),
        })
        .collect();
    std::fs::write(path, text.join("\n")).unwrap();
}

#[test]
fn a_cavity_is_meshed_with_a_lid_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let cavity = Cavity {
        cells: 12,
        ..Cavity::default()
    };
    let made = create(dir.path(), &Geometry::Cavity(cavity)).unwrap();
    assert_eq!(made.cells, 12 * 12);
    assert_eq!(made.application, "simpleFoam");
    let boundary = std::fs::read_to_string(dir.path().join("constant/polyMesh/boundary")).unwrap();
    for patch in ["movingWall", "fixedWalls", "frontAndBack"] {
        assert!(boundary.contains(patch), "no patch {patch}");
    }
    let velocity = std::fs::read_to_string(dir.path().join("0/U")).unwrap();
    assert!(
        velocity.contains("uniform (1 0 0)"),
        "the lid moves at 1 m/s"
    );
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let volume = MeshGeometry::compute(&mesh).total_volume();
    assert!(
        (volume - 0.1).abs() < 1e-12,
        "the box is 1 × 1 × 0.1: {volume}"
    );
    end_at(dir.path(), 5);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("5").is_dir());
}

#[test]
fn a_plate_is_meshed_with_a_slip_wall_ahead_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let plate = Plate {
        cells_x: 10,
        cells_up: 4,
        cells_y: 8,
        ..Plate::default()
    };
    let made = create(dir.path(), &Geometry::Plate(plate)).unwrap();
    assert_eq!(made.cells, (10 + 4) * 8);
    assert_eq!(made.application, "simpleFoam");
    let boundary = std::fs::read_to_string(dir.path().join("constant/polyMesh/boundary")).unwrap();
    for patch in ["inlet", "outlet", "slip", "plate", "top", "frontAndBack"] {
        assert!(boundary.contains(patch), "no patch {patch}");
    }
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let volume = MeshGeometry::compute(&mesh).total_volume();
    let expected = 1.2 * 0.5 * 0.01;
    assert!(
        (volume - expected).abs() < 1e-12,
        "the box is 1.2 × 0.5 × 0.01: {volume}"
    );
    end_at(dir.path(), 5);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("5").is_dir());
}

#[test]
fn a_turbulent_plate_starts_at_the_leading_edge_with_the_fields_of_k_omega_sst() {
    let dir = tempfile::tempdir().unwrap();
    let plate = Plate {
        cells_x: 20,
        cells_y: 12,
        ..Plate::turbulent()
    };
    let made = create(dir.path(), &Geometry::Plate(plate)).unwrap();
    assert_eq!(made.cells, 20 * 12);
    assert_eq!(made.application, "simpleFoam");
    let boundary = std::fs::read_to_string(dir.path().join("constant/polyMesh/boundary")).unwrap();
    for patch in ["inlet", "outlet", "plate", "freestream", "frontAndBack"] {
        assert!(boundary.contains(patch), "no patch {patch}");
    }
    assert!(!boundary.contains("slip"));
    for file in ["0/k", "0/omega", "0/nut"] {
        assert!(dir.path().join(file).is_file(), "{file}");
    }
    let turbulence =
        std::fs::read_to_string(dir.path().join("constant/turbulenceProperties")).unwrap();
    assert!(turbulence.contains("kOmegaSST"));
    let volume = MeshGeometry::compute(&PolyMesh::read_case(dir.path()).unwrap()).total_volume();
    assert!((volume - 10.0 * 2.0 * 0.1).abs() < 1e-9, "{volume}");
    end_at(dir.path(), 3);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("3").is_dir());
    // Numbers that cannot work are refused.
    let mut bad = Plate::turbulent();
    bad.intensity = 2.0;
    let other = tempfile::tempdir().unwrap();
    assert!(create(other.path(), &Geometry::Plate(bad)).is_err());
}

#[test]
fn a_channel_is_meshed_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let made = create(dir.path(), &Geometry::Channel(Channel::default())).unwrap();
    assert_eq!(made.cells, 100 * 20);
    assert_eq!(made.points, 101 * 21 * 2);
    assert_eq!(made.application, "simpleFoam");
    for file in [
        "system/blockMeshDict",
        "system/controlDict",
        "system/fvSchemes",
        "system/fvSolution",
        "constant/polyMesh/points",
        "constant/polyMesh/boundary",
        "constant/transportProperties",
        "0/U",
        "0/p",
    ] {
        assert!(dir.path().join(file).is_file(), "{file} is missing");
    }

    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let names: Vec<&str> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["inlet", "outlet", "walls", "frontAndBack"]);
    let geo = MeshGeometry::compute(&mesh);
    assert!(check(&mesh, &geo).is_ok());
    // length × height × depth
    assert!((geo.total_volume() - 1.0 * 0.1 * 0.01).abs() < 1e-12);

    end_at(dir.path(), 30);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("30/U").is_file());
}

#[test]
fn both_nozzles_make_the_meshes_the_qt_application_does() {
    for kind in [NozzleKind::Planar, NozzleKind::Axisymmetric] {
        let dir = tempfile::tempdir().unwrap();
        let made = create(dir.path(), &Geometry::Nozzle(nozzle(kind))).unwrap();
        assert_eq!(made.cells, (18 + 30) * 3 * 40, "{kind:?}");
        assert_eq!(made.application, "rhoSimpleFoam");

        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        let geo = MeshGeometry::compute(&mesh);
        let report = check(&mesh, &geo);
        assert!(
            report.unsolvable().is_empty(),
            "{kind:?}: {:?}",
            report.unsolvable()
        );
        for field in ["U", "p", "T", "k", "omega", "nut", "alphat"] {
            let text = read(dir.path(), &format!("0/{field}"));
            for patch in mesh.patches() {
                assert!(
                    text.contains(&patch.name),
                    "0/{field} has no '{}'",
                    patch.name
                );
            }
        }
    }
}

#[test]
fn the_nozzle_volume_is_that_of_its_profile() {
    // The wall is piecewise linear between stations, so the volume is the sum
    // of truncated cones (axisymmetric, scaled by the wedge's share of the
    // turn) or of trapezoids (planar).
    let n = nozzle(NozzleKind::Planar);
    let stations = n.stations();
    let area: f64 = stations
        .windows(2)
        .map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) / 2.0)
        .sum();
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Nozzle(n.clone())).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let volume = MeshGeometry::compute(&mesh).total_volume();
    let expected = 2.0 * area * n.thickness * 1.0e-9;
    assert!(
        (volume - expected).abs() < 1e-6 * expected,
        "{volume} against {expected}"
    );

    let n = nozzle(NozzleKind::Axisymmetric);
    let cones: f64 = n
        .stations()
        .windows(2)
        .map(|w| {
            let (h, a, b) = (w[1].0 - w[0].0, w[0].1, w[1].1);
            std::f64::consts::PI * h * (a * a + a * b + b * b) / 3.0
        })
        .sum();
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Nozzle(n.clone())).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let volume = MeshGeometry::compute(&mesh).total_volume();
    // The chord of the wedge's wall is a little inside the arc: the section is
    // r·cos(α/2) wide at the wall, so the volume is below the exact wedge by
    // O(α²), a fraction of a percent at 5°.
    let wedge = cones * 1.0e-9 * n.wedge_angle.to_radians() / (2.0 * std::f64::consts::PI);
    assert!(
        volume < wedge && volume > 0.995 * wedge,
        "{volume} against {wedge}"
    );
}

/// A rounded-throat nozzle drawn as a sketch and solved.
fn sketched() -> vortia_sketch::Sketch {
    let mut s = vortia_sketch::templates::rounded_nozzle(50.0, 26.0, 60.0, 158.0, 420.0, 30.0);
    s.solve().unwrap();
    s
}

#[test]
fn a_nozzle_drawn_in_a_sketch_is_meshed_with_the_volume_of_its_wall() {
    let sketch = sketched();
    let wall = sketch.profile(0.25).unwrap();
    // The fine wall, as the area under it: trapezoids between its points.
    let exact: f64 = wall
        .windows(2)
        .map(|w| (w[1].0 - w[0].0) * (w[0].1 + w[1].1) / 2.0)
        .sum();
    let n = Nozzle::from_sketch(NozzleKind::Planar, &sketch, 60).unwrap();
    assert_eq!(n.stations().len(), 61);
    assert!((n.inlet_diameter - 100.0).abs() < 1e-9);
    assert!((n.outlet_diameter - 120.0).abs() < 1e-9);
    assert!(
        (n.throat_diameter - 52.0).abs() < 0.05,
        "{}",
        n.throat_diameter
    );
    let dir = tempfile::tempdir().unwrap();
    let made = create(dir.path(), &Geometry::Nozzle(n.clone())).unwrap();
    assert_eq!(made.cells, 60 * n.axial_cells_per_segment * n.radial_cells);
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let volume = MeshGeometry::compute(&mesh).total_volume();
    // Sixty chords against a quarter-degree arc: the area differs by a fraction of a percent.
    let expected = 2.0 * exact * n.thickness * 1.0e-9;
    assert!(
        (volume - expected).abs() < 3.0e-3 * expected,
        "{volume} against {expected}"
    );
}

#[test]
fn a_sketched_nozzle_runs_both_ways_and_a_bad_wall_is_refused() {
    for kind in [NozzleKind::Planar, NozzleKind::Axisymmetric] {
        let n = Nozzle {
            axial_cells_per_segment: 2,
            radial_cells: 8,
            ..Nozzle::from_sketch(kind, &sketched(), 12).unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::Nozzle(n)).unwrap();
        end_at(dir.path(), 2);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap();
    }
    // A wall that is not a chain from the inlet to the outlet makes no mesh.
    let mut s = vortia_sketch::Sketch::default();
    let (a, b, c) = (s.point(0.0, 1.0), s.point(2.0, 1.0), s.point(1.0, 1.0));
    s.line(a, b);
    s.line(b, c);
    assert!(Nozzle::from_sketch(NozzleKind::Planar, &s, 10).is_err());
    assert!(Nozzle::from_sketch(NozzleKind::Planar, &sketched(), 1).is_err());
}

#[test]
fn a_coarse_nozzle_runs() {
    for kind in [NozzleKind::Planar, NozzleKind::Axisymmetric] {
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::Nozzle(coarse(kind))).unwrap();
        end_at(dir.path(), 3);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        assert!(dir.path().join("3/p").is_file(), "{kind:?}");
    }
}

#[test]
fn what_cannot_make_a_case_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("case");
    let bad_channels = [
        Channel {
            length: 0.0,
            ..Channel::default()
        },
        Channel {
            height: f64::NAN,
            ..Channel::default()
        },
        Channel {
            cells_x: 0,
            ..Channel::default()
        },
        Channel {
            cells_x: 10_000,
            cells_y: 10_000,
            ..Channel::default()
        },
        Channel {
            speed: -1.0,
            ..Channel::default()
        },
        Channel {
            viscosity: f64::INFINITY,
            ..Channel::default()
        },
    ];
    for c in bad_channels {
        assert!(create(&target, &Geometry::Channel(c)).is_err());
    }
    let bad_cavities = [
        Cavity {
            cells: 0,
            ..Cavity::default()
        },
        Cavity {
            cells: 10_000,
            ..Cavity::default()
        },
        Cavity {
            lid_speed: f64::NAN,
            ..Cavity::default()
        },
        Cavity {
            side: -1.0,
            ..Cavity::default()
        },
        Cavity {
            viscosity: 0.0,
            ..Cavity::default()
        },
    ];
    for c in bad_cavities {
        assert!(create(&target, &Geometry::Cavity(c)).is_err());
    }
    let bad_plates = [
        Plate {
            length: 0.0,
            ..Plate::default()
        },
        Plate {
            upstream: -1.0,
            ..Plate::default()
        },
        Plate {
            cells_up: 0,
            ..Plate::default()
        },
        Plate {
            cells_x: 10_000,
            cells_y: 10_000,
            ..Plate::default()
        },
        Plate {
            speed: f64::NAN,
            ..Plate::default()
        },
        Plate {
            viscosity: f64::INFINITY,
            ..Plate::default()
        },
    ];
    for p in bad_plates {
        assert!(create(&target, &Geometry::Plate(p)).is_err());
    }
    for kind in [NozzleKind::Planar, NozzleKind::Axisymmetric] {
        let base = nozzle(kind);
        let mut bad = vec![
            Nozzle {
                throat_diameter: 200.0,
                ..base.clone()
            },
            Nozzle {
                inlet_diameter: 0.0,
                ..base.clone()
            },
            Nozzle {
                converging_segments: 1,
                ..base.clone()
            },
            Nozzle {
                radial_cells: 1000,
                diverging_segments: 200,
                converging_segments: 200,
                axial_cells_per_segment: 200,
                ..base.clone()
            },
            Nozzle {
                radial_grading: f64::NAN,
                ..base.clone()
            },
            Nozzle {
                outlet_pressure: -5.0,
                ..base.clone()
            },
        ];
        match kind {
            NozzleKind::Planar => {
                bad.push(Nozzle {
                    thickness: 0.0,
                    ..base.clone()
                });
                bad.push(Nozzle {
                    radial_cells: 41,
                    ..base.clone()
                });
            }
            NozzleKind::Axisymmetric => bad.push(Nozzle {
                wedge_angle: 6.0,
                ..base.clone()
            }),
        }
        for n in bad {
            assert!(
                create(&target, &Geometry::Nozzle(n.clone())).is_err(),
                "{n:?}"
            );
        }
    }
    // Nothing was written by any of them.
    assert!(!target.exists());
}

#[test]
fn a_folder_with_something_in_it_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.txt"), "keep").unwrap();
    let err = create(dir.path(), &Geometry::Channel(Channel::default())).unwrap_err();
    assert!(err.to_string().contains("not empty"));
    assert_eq!(read(dir.path(), "notes.txt"), "keep");
    assert!(!dir.path().join("system").exists());
}

/// OpenFOAM's `blockMesh` and `checkMesh` on the same dictionary: the same
/// points, faces and cells. Skipped where OpenFOAM is not installed.
#[test]
fn openfoam_makes_the_same_meshes() {
    if Command::new("blockMesh").arg("-help").output().is_err() {
        eprintln!("skipped: blockMesh is not installed");
        return;
    }
    let geometries = [
        Geometry::Channel(Channel::default()),
        Geometry::Cavity(Cavity::default()),
        Geometry::Plate(Plate::default()),
        Geometry::Nozzle(nozzle(NozzleKind::Planar)),
        Geometry::Nozzle(nozzle(NozzleKind::Axisymmetric)),
        Geometry::Nozzle(Nozzle {
            half: true,
            ..nozzle(NozzleKind::Planar)
        }),
        Geometry::Jet(Jet::default()),
    ];
    for geometry in geometries {
        let dir = tempfile::tempdir().unwrap();
        let made = create(dir.path(), &geometry).unwrap();
        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        std::fs::remove_dir_all(dir.path().join("constant/polyMesh")).unwrap();
        let run = |tool: &str| {
            let out = Command::new(tool)
                .arg("-case")
                .arg(dir.path())
                .env("WM_PROJECT_DIR", "/usr/share/openfoam")
                .env("FOAM_ETC", "/usr/share/openfoam/etc")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{tool}: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        run("blockMesh");
        let log = run("checkMesh");
        let number = |label: &str| -> usize {
            log.lines()
                .find_map(|l| l.trim().strip_prefix(label))
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| panic!("no '{label}' in:\n{log}"))
        };
        assert_eq!(number("cells:"), made.cells, "{}", geometry.title());
        assert_eq!(number("points:"), made.points, "{}", geometry.title());
        assert_eq!(number("faces:"), mesh.n_faces(), "{}", geometry.title());
        assert_eq!(
            number("internal faces:"),
            mesh.n_internal_faces(),
            "{}",
            geometry.title()
        );
        assert!(log.contains("Mesh OK"), "{}:\n{log}", geometry.title());
    }
}

#[test]
fn settings_are_set_by_name_and_only_whole_counts_are_counts() {
    let mut c = Channel::default();
    c.set("height", 0.2).unwrap();
    c.set("cells-y", 40.0).unwrap();
    assert_eq!((c.height, c.cells_y), (0.2, 40));
    assert!(c.set("cells-y", 2.5).is_err());
    assert!(c.set("cells-y", -1.0).is_err());
    assert!(c.set("inlet-speed", 1.0).is_err());

    let mut n = nozzle(NozzleKind::Axisymmetric);
    n.set("throat-diameter", 40.0).unwrap();
    n.set("radial-cells", 30.0).unwrap();
    assert_eq!((n.throat_diameter, n.radial_cells), (40.0, 30));
    assert!(n.set("radial-cells", f64::NAN).is_err());
    assert!(n.set("height", 1.0).is_err());
}

#[test]
fn the_half_nozzle_is_the_upper_half_of_the_slot_with_a_symmetry_plane() {
    let whole = coarse(NozzleKind::Planar);
    let half = Nozzle {
        half: true,
        ..whole.clone()
    };
    let make = |n: &Nozzle| {
        let dir = tempfile::tempdir().unwrap();
        let made = create(dir.path(), &Geometry::Nozzle(n.clone())).unwrap();
        (dir, made)
    };
    let (whole_dir, whole_made) = make(&whole);
    let (half_dir, half_made) = make(&half);
    assert_eq!(half_made.cells * 2, whole_made.cells);

    let mesh = PolyMesh::read_case(half_dir.path()).unwrap();
    let names: Vec<_> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["inlet", "outlet", "nozzleWall", "symmetry", "frontAndBack"]
    );
    assert_eq!(
        mesh.patches()
            .iter()
            .find(|p| p.name == "symmetry")
            .map(|p| p.kind.name()),
        Some("symmetryPlane")
    );
    assert!(check::check(&mesh, &MeshGeometry::compute(&mesh)).is_ok());
    // Half the volume of the whole slot, and every field names the plane.
    let whole_mesh = PolyMesh::read_case(whole_dir.path()).unwrap();
    let (half_volume, whole_volume) = (
        MeshGeometry::compute(&mesh).total_volume(),
        MeshGeometry::compute(&whole_mesh).total_volume(),
    );
    assert!((2.0 * half_volume - whole_volume).abs() < 1e-9 * whole_volume);
    for field in ["U", "p", "T", "k", "omega", "nut", "alphat"] {
        let text = read(half_dir.path(), &format!("0/{field}"));
        assert!(
            text.contains("symmetry\n    {\n        type            symmetryPlane;"),
            "{field}"
        );
    }
    // The axisymmetric nozzle has no plane to cut at, and ignores it.
    let wedge = Nozzle {
        half: true,
        ..coarse(NozzleKind::Axisymmetric)
    };
    let (dir, _) = make(&wedge);
    assert!(!read(dir.path(), "system/blockMeshDict").contains("symmetryPlane"));
}

#[test]
fn the_jet_is_an_orifice_in_a_wall_facing_an_open_atmosphere() {
    let jet = Jet {
        cells_axial: 20,
        cells_orifice: 6,
        cells_outer: 10,
        ..Jet::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let made = create(dir.path(), &Geometry::Jet(jet.clone())).unwrap();
    assert_eq!(made.cells, 20 * (6 + 10));
    assert_eq!(made.application, "rhoSimpleFoam");
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let names: Vec<_> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        ["axis", "inlet", "walls", "atmosphere", "front", "back"]
    );
    assert!(check::check(&mesh, &MeshGeometry::compute(&mesh)).is_ok());
    // A wedge of the cylinder: the volume of the cylinder of the chamber, 5° of 360°.
    let expected = std::f64::consts::PI
        * jet.radius.powi(2)
        * jet.length
        * 1e-9
        * jet.wedge_angle.to_radians()
        / (2.0 * std::f64::consts::PI);
    let volume = MeshGeometry::compute(&mesh).total_volume();
    assert!(
        (volume - expected).abs() < 2e-3 * expected,
        "{volume} against {expected}"
    );
    assert!(read(dir.path(), "0/p").contains("totalPressure"));

    // What cannot be meshed is refused and writes nothing.
    let target = dir.path().join("refused");
    for bad in [
        Jet {
            radius: 0.05,
            ..jet.clone()
        },
        Jet {
            orifice_radius: 0.0,
            ..jet.clone()
        },
        Jet {
            wedge_angle: 6.0,
            ..jet.clone()
        },
        Jet {
            cells_axial: 0,
            ..jet.clone()
        },
        Jet {
            cells_axial: 2000,
            cells_outer: 1000,
            cells_orifice: 1000,
            ..jet.clone()
        },
        Jet {
            total_pressure: f64::NAN,
            ..jet.clone()
        },
    ] {
        assert!(
            create(&target, &Geometry::Jet(bad.clone())).is_err(),
            "{bad:?}"
        );
    }
    assert!(!target.exists());
    let mut jet = jet;
    assert!(jet.set("orifice-radius", 0.2).is_ok() && jet.orifice_radius == 0.2);
    assert!(jet.set("axial-cells", 2.5).is_err());
    assert!(jet.set("nonsense", 1.0).is_err());
}

#[test]
fn an_unstructured_nozzle_is_written_with_its_patches_and_a_mesh_openfoam_accepts() {
    let cases = [
        (
            Nozzle {
                half: true,
                cell_size: Some(6.0),
                ..nozzle(NozzleKind::Planar)
            },
            vec!["nozzleWall", "outlet", "symmetry", "inlet", "frontAndBack"],
        ),
        (
            Nozzle {
                cell_size: Some(6.0),
                ..nozzle(NozzleKind::Planar)
            },
            vec!["nozzleWall", "outlet", "inlet", "frontAndBack"],
        ),
        (
            Nozzle {
                cell_size: Some(6.0),
                ..nozzle(NozzleKind::Axisymmetric)
            },
            vec!["nozzleWall", "outlet", "inlet", "wedgeFront", "wedgeBack"],
        ),
    ];
    let have_openfoam = Command::new("checkMesh").arg("-help").output().is_ok();
    for (n, names) in cases {
        let dir = tempfile::tempdir().unwrap();
        let made = create(dir.path(), &Geometry::Nozzle(n.clone())).unwrap();
        // No blockMeshDict: the mesh did not come from blocks.
        assert!(!dir.path().join("system/blockMeshDict").exists());
        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        assert_eq!(mesh.n_cells(), made.cells);
        let got: Vec<&str> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(got, names, "{n:?}");
        assert_eq!(mesh.patch("nozzleWall").unwrap().kind.name(), "wall");
        // In metres: the nozzle is 0.578 m long.
        let geo = MeshGeometry::compute(&mesh);
        let report = check(&mesh, &geo);
        assert!(report.is_ok(), "{:?}", report.failed_checks());
        assert!(
            (report.bounds.max.x - 0.578).abs() < 1e-9,
            "{:?}",
            report.bounds
        );
        if have_openfoam {
            let out = Command::new("checkMesh")
                .arg("-case")
                .arg(dir.path())
                .env("WM_PROJECT_DIR", "/usr/share/openfoam")
                .env("FOAM_ETC", "/usr/share/openfoam/etc")
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&out.stdout);
            assert!(log.contains("Mesh OK"), "{n:?}:\n{log}");
            assert!(
                log.contains(&format!("cells:            {}", made.cells)),
                "{log}"
            );
        }
    }
    // A size that cannot be used is refused before anything is written.
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("case");
    for bad in [-1.0, f64::NAN, 1.0e9] {
        let n = Nozzle {
            cell_size: Some(bad),
            ..nozzle(NozzleKind::Planar)
        };
        assert!(create(&target, &Geometry::Nozzle(n)).is_err(), "{bad}");
    }
    assert!(!target.exists());
}

/// A duct 200 × 50 mm with a square block in it, drawn as named edges. The outline runs
/// counter-clockwise, or clockwise when `reversed`.
fn drawn_duct(reversed: bool) -> vortia_sketch::Sketch {
    let mut s = vortia_sketch::Sketch::default();
    let corners = [(0.0, 0.0), (200.0, 0.0), (200.0, 50.0), (0.0, 50.0)];
    let names = ["floor", "outlet", "ceiling", "inlet"];
    let ids: Vec<usize> = corners.iter().map(|&(x, y)| s.point(x, y)).collect();
    let mut edges: Vec<(usize, usize, &str)> = (0..4)
        .map(|i| (ids[i], ids[(i + 1) % 4], names[i]))
        .collect();
    if reversed {
        edges = edges.into_iter().rev().map(|(a, b, n)| (b, a, n)).collect();
    }
    for (a, b, name) in edges {
        let e = s.line(a, b);
        s.name(e, name);
    }
    let block = [(60.0, 20.0), (70.0, 20.0), (70.0, 30.0), (60.0, 30.0)];
    let ids: Vec<usize> = block.iter().map(|&(x, y)| s.point(x, y)).collect();
    for i in 0..4 {
        let e = s.line(ids[i], ids[(i + 1) % 4]);
        s.name(e, "block");
    }
    s
}

#[test]
fn a_region_drawn_with_named_edges_is_meshed_and_runs_with_the_flow_entering_at_the_inlet() {
    for reversed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let drawn = Drawn {
            sketch: drawn_duct(reversed),
            cell_size: 5.0,
            ..Drawn::default()
        };
        let made = create(dir.path(), &Geometry::Drawn(drawn)).unwrap();
        assert_eq!(made.application, "simpleFoam");
        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        let geo = MeshGeometry::compute(&mesh);
        assert!(check(&mesh, &geo).is_ok());
        // The duct less the block, 10 mm deep, in metres.
        let volume = (0.2 * 0.05 - 0.01 * 0.01) * 0.01;
        assert!((geo.total_volume() - volume).abs() < 1e-12);
        for name in [
            "floor",
            "outlet",
            "ceiling",
            "inlet",
            "block",
            "frontAndBack",
        ] {
            assert!(mesh.patch(name).is_some(), "no '{name}'");
        }
        assert_eq!(mesh.patch("block").unwrap().kind.name(), "wall");
        // The fluid enters going right, whichever way the outline was drawn.
        let u = read(dir.path(), "0/U");
        assert!(u.contains("uniform (1 0 0)"), "{u}");
        assert!(u.contains("noSlip"));

        end_at(dir.path(), 30);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap();
        assert!(dir.path().join("30/U").is_file());
    }
}

#[test]
fn a_drawn_circle_is_as_round_as_the_cells_on_it() {
    let mut sketch = drawn_duct(false);
    let circle = sketch
        .draw_circle((130.0, 25.0), (145.0, 25.0), 0.1)
        .unwrap();
    sketch.name(circle, "cylinder");
    let dir = tempfile::tempdir().unwrap();
    let drawn = Drawn {
        sketch,
        cell_size: 0.5,
        far_cell_size: Some(5.0),
        ..Drawn::default()
    };
    create(dir.path(), &Geometry::Drawn(drawn)).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let cylinder = mesh.patch("cylinder").unwrap().faces();
    let on_it = cylinder.flat_map(|f| mesh.faces().face(f));
    // Cells of 0.5 mm on a circle cut every 5 degrees, 1.3 mm, would lie inside it.
    for &p in on_it {
        let p = mesh.points()[p];
        let r = (p.x - 0.13).hypot(p.y - 0.025);
        assert!((r - 0.015).abs() < 1e-9, "{r}");
    }
}

/// Six meshes of a cylinder once passed for a series with the same 72 edges on it in four of them.
#[test]
fn a_curve_cut_finer_than_the_cells_is_told() {
    let mut sketch = drawn_duct(false);
    let circle = sketch
        .draw_circle((130.0, 25.0), (145.0, 25.0), 0.1)
        .unwrap();
    sketch.name(circle, "cylinder");
    let of = |cell_size| {
        let drawn = Drawn {
            sketch: sketch.clone(),
            cell_size,
            ..Drawn::default()
        };
        Geometry::Drawn(drawn).finer_curve()
    };
    // 72 edges on a radius of 15 mm.
    let edge = 30.0 * 2.5_f64.to_radians().sin();
    for coarse in [2.0, 4.0] {
        let told = of(coarse).unwrap();
        assert!((told - edge).abs() < 1e-9, "{told} against {edge}");
    }
    assert_eq!(of(1.3), None);
    assert_eq!(of(0.5), None);
    // Straight edges are cut by the mesher, at any size.
    let straight = Drawn {
        sketch: drawn_duct(false),
        cell_size: 20.0,
        ..Drawn::default()
    };
    assert_eq!(Geometry::Drawn(straight).finer_curve(), None);
}

#[test]
fn a_drawn_region_followed_in_time_records_the_forces_on_its_body() {
    for physics in [Physics::Laminar, Physics::Rans] {
        let dir = tempfile::tempdir().unwrap();
        let mut drawn = Drawn {
            sketch: drawn_duct(false),
            physics,
            ..Drawn::default()
        };
        for (name, value) in [
            ("duration", 0.01),
            ("courant", 2.0),
            ("parabolic-inlet", 1.0),
        ] {
            drawn.set(name, value).unwrap();
        }
        let made = create(dir.path(), &Geometry::Drawn(drawn)).unwrap();
        assert_eq!(made.application, "pimpleFoam");
        // The block is 10 mm across the stream and the slice 10 mm deep; the duct's own walls are
        // not a body.
        let control = read(dir.path(), "system/controlDict");
        assert!(control.contains("(\"block\")"), "{control}");
        assert!(control.contains("lRef            0.01;"), "{control}");
        assert!(control.contains("Aref            0.0001;"), "{control}");

        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        let mut log = String::new();
        vortia_solvers::run(&case, |l| log.push_str(l)).unwrap();
        let record = read(dir.path(), "postProcessing/forces/0/coefficient.dat");
        let rows: Vec<&str> = record.lines().filter(|l| !l.starts_with('#')).collect();
        assert!(rows.len() > 10, "{record}");
        let drag: f64 = rows
            .last()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        assert!(drag > 0.5 && drag < 50.0, "{drag}");

        // What comes in is the mean speed over the whole inlet, whatever the mesh.
        let post = PolyMesh::read_case(dir.path()).unwrap();
        let geo = MeshGeometry::compute(&post);
        let u = inlet_velocities(dir.path());
        let inlet = post.patch("inlet").unwrap().clone();
        let flow: f64 = inlet
            .faces()
            .zip(&u)
            .map(|(f, v)| v.0 * -geo.face_areas[f].x)
            .sum();
        assert!((flow - 0.05 * 0.01).abs() < 1e-12, "{flow}");
        let fastest = u.iter().map(|v| v.0).fold(0.0, f64::max);
        assert!(fastest > 1.4 && fastest < 1.5, "{fastest}");
    }
    // A potential flow has no time.
    let dir = tempfile::tempdir().unwrap();
    let mut drawn = Drawn {
        sketch: drawn_duct(false),
        physics: Physics::Potential,
        ..Drawn::default()
    };
    drawn.set("duration", 1.0).unwrap();
    let err = create(dir.path(), &Geometry::Drawn(drawn)).unwrap_err();
    assert!(err.to_string().contains("no time"), "{err}");
}

/// The velocities of the inlet as `0/U` has them.
fn inlet_velocities(dir: &Path) -> Vec<(f64, f64)> {
    let text = read(dir, "0/U");
    let list = text.split_once("nonuniform List<vector>").unwrap().1;
    let list = list
        .split_once("(\n")
        .unwrap()
        .1
        .split_once("\n)")
        .unwrap()
        .0;
    list.lines()
        .map(|l| {
            let v: Vec<f64> = l
                .trim_matches(['(', ')'])
                .split(' ')
                .map(|w| w.parse().unwrap())
                .collect();
            (v[0], v[1])
        })
        .collect()
}

#[test]
fn a_drawn_region_with_prism_layers_keeps_its_volume_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let mut drawn = Drawn {
        sketch: drawn_duct(false),
        cell_size: 5.0,
        ..Drawn::default()
    };
    drawn.set("layers", 3.0).unwrap();
    drawn.set("first-layer", 0.2).unwrap();
    let made = create(dir.path(), &Geometry::Drawn(drawn)).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    assert!(check(&mesh, &geo).is_ok());
    let volume = (0.2 * 0.05 - 0.01 * 0.01) * 0.01;
    assert!((geo.total_volume() - volume).abs() < 1e-12);
    assert!(made.cells > 100);
    for name in ["floor", "ceiling", "block", "inlet", "outlet"] {
        assert!(mesh.patch(name).is_some(), "no '{name}'");
    }
    end_at(dir.path(), 30);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("30/U").is_file());
}

#[test]
fn a_drawn_region_without_an_inlet_and_an_outlet_or_with_an_open_outline_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = drawn_duct(false);
    s.names.insert(3, "wall".to_owned());
    let err = create(
        dir.path(),
        &Geometry::Drawn(Drawn {
            sketch: s,
            ..Drawn::default()
        }),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("'inlet'"), "{err}");
    // Not a closed outline.
    let mut open = vortia_sketch::Sketch::default();
    let (a, b) = (open.point(0.0, 0.0), open.point(1.0, 0.0));
    open.line(a, b);
    assert!(
        create(
            dir.path(),
            &Geometry::Drawn(Drawn {
                sketch: open,
                ..Drawn::default()
            })
        )
        .is_err()
    );
    let mut d = Drawn::default();
    assert!(d.set("cell-size", 2.0).is_ok() && d.set("nope", 1.0).is_err());
}

fn coarse_airfoil() -> Airfoil {
    Airfoil {
        cells_chord: 16,
        cells_normal: 8,
        cells_wake: 6,
        ..Airfoil::default()
    }
}

#[test]
fn an_airfoil_is_a_c_grid_of_six_blocks_with_the_flow_at_its_angle_of_attack() {
    let dir = tempfile::tempdir().unwrap();
    let foil = Airfoil {
        alpha: 5.0,
        ..coarse_airfoil()
    };
    let made = create(dir.path(), &Geometry::Airfoil(foil.clone())).unwrap();
    assert_eq!(made.application, "simpleFoam");
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    let report = check(&mesh, &geo);
    assert!(
        report.unsolvable().is_empty(),
        "mesh not solvable: {:?}",
        report.unsolvable()
    );
    let names: Vec<&str> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
    for patch in ["airfoil", "farfield", "outlet", "frontAndBack"] {
        assert!(names.contains(&patch), "no patch {patch} in {names:?}");
    }
    assert_eq!(made.cells, 2 * 16 * 8 + 2 * 6 * 8);
    // The stream carries the angle of attack; the chord stays on the x axis.
    let u = read(dir.path(), "0/U");
    let (sin_a, cos_a) = 5.0_f64.to_radians().sin_cos();
    let want = format!("{:.6}", foil.speed * cos_a);
    assert!(u.contains(&want[..5]), "freestream {want} not in 0/U");
    assert!(sin_a > 0.0);
    for file in ["0/nuTilda", "0/nut", "constant/airfoilProperties"] {
        assert!(dir.path().join(file).is_file(), "{file}");
    }
    // The far field knows of the lift, and the run ends when the forces are steady.
    let vortex = read(dir.path(), "constant/farFieldVortex");
    assert!(vortex.contains("(farfield outlet)") && vortex.contains(&want[..5]));
    assert!(read(dir.path(), "system/controlDict").contains("forceCoeffs"));
    assert!(read(dir.path(), "system/fvSolution").contains("forcesControl"));
    let turbulence = read(dir.path(), "constant/turbulenceProperties");
    assert!(turbulence.contains("SpalartAllmaras"));
    // The volume of the box is the C grid minus the section; the section is thinner than the box.
    assert!(geo.total_volume() > 0.0);
}

#[test]
fn an_airfoil_with_a_k_omega_sst_model_has_those_fields() {
    let dir = tempfile::tempdir().unwrap();
    let foil = Airfoil {
        model: AirfoilModel::KOmegaSst,
        ..coarse_airfoil()
    };
    create(dir.path(), &Geometry::Airfoil(foil)).unwrap();
    for file in ["0/k", "0/omega", "0/nut"] {
        assert!(dir.path().join(file).is_file(), "{file}");
    }
    assert!(read(dir.path(), "constant/turbulenceProperties").contains("kOmegaSST"));
}

#[test]
fn an_airfoil_runs_and_what_cannot_be_one_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Airfoil(coarse_airfoil())).unwrap();
    end_at(dir.path(), 3);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("3/U").is_file());
    assert!(dir.path().join("3/nuTilda").is_file());

    let base = coarse_airfoil();
    let bad = [
        Airfoil {
            naca: 12_345,
            ..base.clone()
        },
        Airfoil {
            naca: 2400,
            ..base.clone()
        },
        Airfoil {
            naca: 0,
            ..base.clone()
        },
        Airfoil {
            chord: 0.0,
            ..base.clone()
        },
        Airfoil {
            speed: f64::NAN,
            ..base.clone()
        },
        Airfoil {
            reynolds: -1.0,
            ..base.clone()
        },
        Airfoil {
            alpha: 120.0,
            ..base.clone()
        },
        Airfoil {
            alpha: f64::INFINITY,
            ..base.clone()
        },
        Airfoil {
            far: 0.0,
            ..base.clone()
        },
        Airfoil {
            cells_chord: 0,
            ..base.clone()
        },
        Airfoil {
            cells_normal: 100_000,
            cells_chord: 100_000,
            ..base.clone()
        },
        Airfoil {
            yplus: 0.0,
            ..base.clone()
        },
    ];
    for (i, foil) in bad.iter().enumerate() {
        let other = tempfile::tempdir().unwrap();
        assert!(
            create(other.path(), &Geometry::Airfoil(foil.clone())).is_err(),
            "bad airfoil {i} was accepted"
        );
    }
    let mut foil = Airfoil::default();
    assert!(foil.set("alpha", 3.0).is_ok());
    assert!(foil.set("cells-chord", 2.5).is_err());
    assert!(foil.set("model", 7.0).is_err());
    assert!(foil.set("nope", 1.0).is_err());
}

/// A sphere of triangles (diameter 1, centred on the origin) by subdividing an octahedron.
fn unit_sphere(depth: usize) -> vortia_mesh::stl::Stl {
    let mut points: Vec<[f64; 3]> = vec![
        [0.5, 0., 0.],
        [-0.5, 0., 0.],
        [0., 0.5, 0.],
        [0., -0.5, 0.],
        [0., 0., 0.5],
        [0., 0., -0.5],
    ];
    let mut tris: Vec<[u32; 3]> = vec![
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    for _ in 0..depth {
        let mut mids = std::collections::HashMap::new();
        let mut next = Vec::new();
        for t in &tris {
            let mut mid = |a: u32, b: u32| -> u32 {
                *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let (p, q) = (points[a as usize], points[b as usize]);
                    let m = [p[0] + q[0], p[1] + q[1], p[2] + q[2]];
                    let n = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
                    points.push([0.5 * m[0] / n, 0.5 * m[1] / n, 0.5 * m[2] / n]);
                    (points.len() - 1) as u32
                })
            };
            let (a, b, c) = (t[0], t[1], t[2]);
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        tris = next;
    }
    vortia_mesh::stl::Stl {
        vertices: points,
        triangles: tris,
        ..Default::default()
    }
}

fn small_body(model: BodyModel) -> Body {
    small_body_around(unit_sphere(2), model)
}

fn small_body_around(surface: vortia_mesh::stl::Stl, model: BodyModel) -> Body {
    Body {
        cells: 1,
        levels: 2,
        wake_levels: 1,
        upstream: 1.5,
        downstream: 3.0,
        lateral: 1.5,
        model,
        reynolds: 100.0,
        ..Body::new(surface)
    }
}

#[test]
fn the_flow_around_a_body_has_its_wall_a_tunnel_and_a_solvable_mesh() {
    let dir = tempfile::tempdir().unwrap();
    let made = create(dir.path(), &Geometry::Body(small_body(BodyModel::Laminar))).unwrap();
    assert_eq!(made.application, "simpleFoam");
    assert!(made.cells > 100);
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    let report = check(&mesh, &geo);
    assert!(
        report.unsolvable().is_empty(),
        "mesh not solvable: {:?}",
        report.unsolvable()
    );
    let names: Vec<&str> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
    for patch in ["body", "inlet", "outlet", "ymin", "ymax", "zmin", "zmax"] {
        assert!(names.contains(&patch), "no patch {patch} in {names:?}");
    }
    let u = read(dir.path(), "0/U");
    assert!(u.contains("noSlip"));
    assert!(u.contains("symmetryPlane"));
    assert!(read(dir.path(), "constant/turbulenceProperties").contains("laminar"));
    // The viscosity follows from the Reynolds number on the body's length (1 m at 1 m/s).
    assert!(read(dir.path(), "constant/transportProperties").contains("nu              0.01"));
    // The air in the tunnel is the tunnel minus the body: smaller than the box, bigger than none.
    let spec = small_body(BodyModel::Laminar).spec().unwrap();
    let tunnel: f64 = (0..3).map(|i| spec.high[i] - spec.low[i]).product();
    let sphere = std::f64::consts::PI / 6.0;
    assert!(
        (geo.total_volume() - (tunnel - sphere)).abs() < 0.2 * sphere,
        "air {} for a tunnel of {tunnel} around a sphere of {sphere}",
        geo.total_volume()
    );
}

/// Two spheres a diameter apart in one surface, named "front" and "rear wing".
fn two_spheres() -> vortia_mesh::stl::Stl {
    let one = unit_sphere(2);
    let n = one.triangles.len();
    let offset = one.vertices.len() as u32;
    let mut vertices: Vec<[f64; 3]> = one
        .vertices
        .iter()
        .map(|p| [p[0] - 1.0, p[1], p[2]])
        .collect();
    vertices.extend(one.vertices.iter().map(|p| [p[0] + 1.0, p[1], p[2]]));
    let mut triangles = one.triangles.clone();
    triangles.extend(one.triangles.iter().map(|t| t.map(|i| i + offset)));
    let part = |name: &str, start, end| vortia_mesh::stl::SurfacePart {
        name: name.into(),
        start,
        end,
    };
    vortia_mesh::stl::Stl {
        vertices,
        triangles,
        parts: vec![part("front", 0, n), part("rear wing", n, 2 * n)],
    }
}

#[test]
fn a_body_of_several_parts_has_a_wall_for_each_with_its_boundary_conditions() {
    let body = |by_part: bool| Body {
        by_part,
        ..small_body_around(two_spheres(), BodyModel::SpalartAllmaras)
    };
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Body(body(true))).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    assert!(check(&mesh, &geo).unsolvable().is_empty());
    let names: Vec<&str> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
    assert!(!names.contains(&"body"), "{names:?}");
    for patch in ["body_front", "body_rear_wing"] {
        let found = mesh.patch(patch).unwrap();
        assert_eq!(found.kind.name(), "wall");
        // The two spheres are alike, so each has about half the wall (the cells are coarse),
        // and every one has its conditions.
        let area: f64 = found.faces().map(|f| geo.face_areas[f].norm()).sum();
        let total: f64 = names
            .iter()
            .filter(|n| n.starts_with("body_"))
            .map(|n| {
                let p = mesh.patch(n).unwrap();
                p.faces().map(|f| geo.face_areas[f].norm()).sum::<f64>()
            })
            .sum();
        assert!(
            (area / total - 0.5).abs() < 0.15,
            "{patch}: {area} of {total}"
        );
        for field in ["0/U", "0/nuTilda", "0/nut"] {
            assert!(read(dir.path(), field).contains(patch), "{field}: {patch}");
        }
    }
    assert!(!read(dir.path(), "0/U").contains("    body\n"));
    // Switched off, the wall is one patch again.
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Body(body(false))).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    assert!(mesh.patch("body").is_some() && mesh.patch("body_front").is_none());
}

#[test]
fn a_turbulent_body_has_the_fields_of_its_model() {
    for (model, files, name) in [
        (
            BodyModel::SpalartAllmaras,
            vec!["0/nuTilda", "0/nut"],
            "SpalartAllmaras",
        ),
        (
            BodyModel::KOmegaSst,
            vec!["0/k", "0/omega", "0/nut"],
            "kOmegaSST",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::Body(small_body(model))).unwrap();
        for file in files {
            assert!(dir.path().join(file).is_file(), "{file}");
        }
        assert!(read(dir.path(), "constant/turbulenceProperties").contains(name));
    }
}

#[test]
fn a_body_runs_and_what_cannot_be_one_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Body(small_body(BodyModel::Laminar))).unwrap();
    end_at(dir.path(), 3);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("3/U").is_file());

    // A surface with a hole is no body.
    let mut open = unit_sphere(1);
    open.triangles.pop();
    let base = small_body(BodyModel::Laminar);
    let bad = [
        Body {
            surface: open,
            ..base.clone()
        },
        Body {
            speed: 0.0,
            ..base.clone()
        },
        Body {
            reynolds: f64::NAN,
            ..base.clone()
        },
        Body {
            cells: 0,
            ..base.clone()
        },
        Body {
            levels: 200,
            ..base.clone()
        },
        Body {
            lateral: 0.0,
            ..base.clone()
        },
        Body {
            surface: vortia_mesh::stl::Stl::default(),
            ..base.clone()
        },
    ];
    for (i, body) in bad.into_iter().enumerate() {
        let other = tempfile::tempdir().unwrap();
        assert!(
            create(other.path(), &Geometry::Body(body)).is_err(),
            "bad body {i} was accepted"
        );
    }
    let mut body = base;
    assert!(body.set("speed", 3.0).is_ok());
    assert!(body.set("levels", 2.5).is_err());
    assert!(body.set("model", 7.0).is_err());
    assert!(body.set("nope", 1.0).is_err());
}

#[test]
fn a_body_with_prism_layers_has_a_solvable_mesh_and_the_layers_are_sized_from_y_plus() {
    let dir = tempfile::tempdir().unwrap();
    let mut body = small_body(BodyModel::Laminar);
    body.layers = 2;
    body.set("layer-growth", 1.3).unwrap();
    let plain = create(
        tempfile::tempdir().unwrap().path(),
        &Geometry::Body(small_body(BodyModel::Laminar)),
    )
    .unwrap();
    let made = create(dir.path(), &Geometry::Body(body.clone())).unwrap();
    assert!(
        made.cells > plain.cells,
        "{} vs {}",
        made.cells,
        plain.cells
    );
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let report = check(&mesh, &MeshGeometry::compute(&mesh));
    assert!(report.unsolvable().is_empty(), "{:?}", report.unsolvable());

    // A target y+ sizes the first layer from the flat-plate friction.
    let mut by_yplus = Body::new(unit_sphere(2));
    by_yplus.reynolds = 1.0e6;
    by_yplus.layers = 3;
    by_yplus.yplus = 1.0;
    let first = by_yplus.spec().unwrap().layers.unwrap().first;
    assert!(first > 1.0e-6 && first < 1.0e-4, "first layer {first}");
    by_yplus.yplus = 30.0;
    let thicker = by_yplus.spec().unwrap().layers.unwrap().first;
    assert!((thicker / first - 30.0).abs() < 1e-9);

    for bad in [
        ("layers", 1000.0),
        ("layer-growth", 0.5),
        ("layer-growth", 9.0),
        ("yplus", -1.0e9),
    ] {
        let mut b = body.clone();
        b.set(bad.0, bad.1).unwrap();
        // A negative y+ is the same as none; everything else is refused.
        if bad.0 == "yplus" {
            assert!(b.spec().is_ok());
        } else {
            assert!(b.spec().is_err(), "{bad:?} was accepted");
        }
    }
}

fn heated_sphere(heat: f64) -> Body {
    let mut body = small_body(BodyModel::Laminar);
    body.set_material("aluminium").unwrap();
    body.set("heat", heat).unwrap();
    body
}

/// A body with a material and a heat gets a second region: the body's own mesh, its
/// temperature and its properties, and a `conjugate` wall on the air's temperature.
#[test]
fn a_heated_body_is_written_as_a_solid_beside_the_air() {
    let dir = tempfile::tempdir().unwrap();
    let made = create(dir.path(), &Geometry::Body(heated_sphere(10.0))).unwrap();
    assert!(made.solid_cells > 10, "{made:?}");
    let solid = PolyMesh::from_raw(
        vortia_foamfile::RawPolyMesh::read_dir(dir.path().join("constant/solid/polyMesh")).unwrap(),
    )
    .unwrap();
    assert_eq!(solid.n_cells(), made.solid_cells);
    let geo = MeshGeometry::compute(&solid);
    assert!(check(&solid, &geo).unsolvable().is_empty());
    let sphere = std::f64::consts::PI / 6.0;
    assert!(
        (geo.total_volume() - sphere).abs() < 0.2 * sphere,
        "{} for a sphere of {sphere}",
        geo.total_volume()
    );
    let t = read(dir.path(), "0/T");
    assert!(t.contains("conjugate") && t.contains("fixedValue") && t.contains("inletOutlet"));
    assert!(read(dir.path(), "0/solid/T").contains("conjugate"));
    let properties = read(dir.path(), "constant/solid/solidProperties");
    assert!(properties.contains("k               237"), "{properties}");
    // Q is the heat over the volume of the solid's mesh.
    let q: f64 = properties
        .lines()
        .find_map(|l| l.strip_prefix("Q"))
        .and_then(|v| v.trim().trim_end_matches(';').parse().ok())
        .unwrap();
    assert!((q * geo.total_volume() - 10.0).abs() < 1e-6, "{q}");
    let transport = read(dir.path(), "constant/transportProperties");
    assert!(transport.contains("Pr ") && transport.contains("rhoCp"));
    assert!(read(dir.path(), "system/fvSchemes").contains("div(phi,T)"));
}

/// Run on, the heat that the body gives off leaves through the wall into the air: what the
/// solid receives from the generation is what the fluid takes, and the body ends hotter than
/// the air.
#[test]
fn a_heated_body_gives_its_heat_to_the_air() {
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Body(heated_sphere(10.0))).unwrap();
    end_at(dir.path(), 400);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    let mut log = Vec::new();
    vortia_solvers::run(&case, |line| log.push(line.to_owned())).unwrap();
    let line = log
        .iter()
        .rev()
        .find(|l| l.starts_with("conjugate:"))
        .expect("the run logs the heat balance");
    let numbers: Vec<f64> = line
        .split_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect();
    let (from_fluid, into_solid, hottest) = (numbers[0], numbers[1], numbers[2]);
    assert!(
        (from_fluid - into_solid).abs() < 0.02 * into_solid.abs() + 1e-9,
        "{line}"
    );
    // The sphere generates 10 W, so the air takes 10 W from it (heat flowing into the air is
    // heat leaving the solid, which the log counts as negative).
    assert!((into_solid + 10.0).abs() < 0.2, "{line}");
    assert!(hottest > heating_ambient(), "{line}");
}

fn heating_ambient() -> f64 {
    Body::new(unit_sphere(1)).ambient
}

#[test]
fn a_body_that_conducts_needs_a_known_material_or_a_conductivity() {
    let mut body = small_body(BodyModel::Laminar);
    let err = body.set_material("unobtainium").unwrap_err().to_string();
    assert!(
        err.contains("aluminium") && err.contains("unobtainium"),
        "{err}"
    );
    body.set("heat", 5.0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let err = create(dir.path(), &Geometry::Body(body))
        .unwrap_err()
        .to_string();
    assert!(err.contains("conductivity"), "{err}");
    let mut body = small_body(BodyModel::Laminar);
    body.set("conductivity", -3.0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert!(create(dir.path(), &Geometry::Body(body)).is_err());
}

/// Without a material the body stays a plain wall: no solid, no temperature.
#[test]
fn a_body_without_a_material_has_no_solid() {
    let dir = tempfile::tempdir().unwrap();
    let made = create(dir.path(), &Geometry::Body(small_body(BodyModel::Laminar))).unwrap();
    assert_eq!(made.solid_cells, 0);
    assert!(!dir.path().join("constant/solid").exists());
    assert!(!dir.path().join("0/T").exists());
}

/// The half section of a conical nozzle, in millimetres: a chamber of radius 20, a throat of
/// radius 10 at x = 30 and an exit whose area is 1.6875 throats (Mach 2 for air) at x = 60.
fn nozzle_section(exit_name: &str) -> vortia_sketch::Sketch {
    let mut s = vortia_sketch::Sketch::default();
    let exit = 10.0 * 1.6875_f64.sqrt();
    let corners = [
        (0.0, 0.0),
        (60.0, 0.0),
        (60.0, exit),
        (30.0, 10.0),
        (10.0, 20.0),
        (0.0, 20.0),
    ];
    let names = [
        "axis",
        exit_name,
        "divergent",
        "convergent",
        "chamber",
        "inlet",
    ];
    let ids: Vec<usize> = corners.iter().map(|&(x, y)| s.point(x, y)).collect();
    for i in 0..corners.len() {
        let e = s.line(ids[i], ids[(i + 1) % corners.len()]);
        s.name(e, names[i]);
    }
    s
}

fn air_nozzle(back_pressure: f64) -> Revolved {
    Revolved {
        sketch: nozzle_section("exit"),
        cell_size: 2.5,
        total_pressure: 1.0e6,
        total_temperature: 300.0,
        back_pressure,
        mol_weight: 28.9647,
        cp: 1004.5,
        iterations: 400,
        ..Revolved::default()
    }
}

#[test]
fn a_section_with_an_axis_is_a_supersonic_nozzle_that_starts_from_the_isentropic_solution() {
    let dir = tempfile::tempdir().unwrap();
    let nozzle = air_nozzle(5.0e4);
    assert!(Revolved::is_axisymmetric(&nozzle.sketch));
    assert!(!Revolved::is_axisymmetric(&drawn_duct(false)));

    // Isentropic tables for gamma = 1.4 at A/A* = 1.6875: Mach 2, p/p0 = 0.12780, T/T0 = 5/9.
    let theory = nozzle.quasi_one_d().unwrap();
    assert!((theory.gamma - 1.4).abs() < 2e-3, "{}", theory.gamma);
    assert!(theory.choked);
    assert!(
        (theory.outlet_mach - 2.0).abs() < 5e-3,
        "{}",
        theory.outlet_mach
    );
    assert!((theory.outlet_pressure / 1.0e6 - 0.1278).abs() < 1e-3);
    assert!((theory.outlet_temperature - 300.0 * 5.0 / 9.0).abs() < 0.5);
    assert!((theory.throat_radius - 0.010).abs() < 1e-12);
    // Choked mass flow: 0.6847 p0 A* / sqrt(R T0) for gamma = 1.4.
    let area = std::f64::consts::PI * 1.0e-4;
    let expected = 0.6847 * 1.0e6 * area / (theory.gas_constant * 300.0).sqrt();
    assert!((theory.mass_flow / expected - 1.0).abs() < 2e-3);

    let made = create(dir.path(), &Geometry::Revolved(nozzle)).unwrap();
    assert_eq!(made.application, "vortiaCentralFoam");
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geo = MeshGeometry::compute(&mesh);
    assert!(check(&mesh, &geo).is_ok());
    for name in ["inlet", "outlet", "chamber", "convergent", "divergent"] {
        assert!(mesh.patch(name).is_some(), "no '{name}'");
    }
    assert_eq!(mesh.patch("divergent").unwrap().kind.name(), "wall");
    assert_eq!(mesh.patch("wedgeFront").unwrap().kind.name(), "wedge");

    // The start is subsonic in the chamber and supersonic at the exit.
    let p = read(dir.path(), "0/p");
    let values: Vec<f64> = p
        .lines()
        .filter_map(|l| l.trim().parse::<f64>().ok())
        .filter(|v| *v > 1.0e3)
        .collect();
    assert_eq!(values.len(), made.cells);
    let (lo, hi) = values
        .iter()
        .fold((f64::MAX, 0.0_f64), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(hi > 0.95e6 && hi < 1.0e6, "{hi}");
    assert!(lo > 0.12e6 && lo < 0.16e6, "{lo}");
    assert!(read(dir.path(), "0/p").contains("shockAwarePressureOutlet"));
    assert!(read(dir.path(), "0/U").contains("slip"));
    assert!(read(dir.path(), "quasi1d.json").contains("\"choked\": true"));

    // The engine runs it: the gas stays a gas and leaves faster than sound.
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("400/T").is_file());
    let record = read(dir.path(), "vortia-convergence.json");
    let number = |key: &str| -> f64 {
        let at = record.find(key).unwrap() + key.len() + 2;
        let rest = &record[at..];
        rest[..rest.find([',', '}']).unwrap()].parse().unwrap()
    };
    let wedge = theory.mass_flow * 5.0 / 360.0;
    let (incoming, outgoing) = (number("massIncoming"), number("massOutgoing"));
    assert!(
        (incoming / wedge - 1.0).abs() < 0.2,
        "{incoming} against {wedge}"
    );
    assert!(
        (outgoing / wedge - 1.0).abs() < 0.2,
        "{outgoing} against {wedge}"
    );
}

/// The back pressure decides where the shock stands, which a start that is supersonic to the outlet
/// would never learn, and the run ends because it has settled, not at its iteration limit.
#[test]
fn a_nozzle_with_a_shock_inside_leaves_at_the_back_pressure_and_converges() {
    let dir = tempfile::tempdir().unwrap();
    let nozzle = Revolved {
        iterations: 12_000,
        ..air_nozzle(0.75e6)
    };
    let theory = nozzle.quasi_one_d().unwrap();
    assert!(theory.choked);
    let section = theory.shock_area_ratio.unwrap();
    assert!(section > 1.0 && section < 1.6875, "{section}");
    assert!(theory.outlet_mach < 1.0 && theory.outlet_pressure == 0.75e6);
    assert_eq!(
        air_nozzle(5.0e4).quasi_one_d().unwrap().shock_area_ratio,
        None
    );
    create(dir.path(), &Geometry::Revolved(nozzle)).unwrap();
    assert!(read(dir.path(), "quasi1d.json").contains("\"shockAreaRatio\": 1."));

    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    let record = read(dir.path(), "vortia-convergence.json");
    assert!(record.contains("\"status\":\"converged\""), "{record}");

    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let last = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.unwrap().file_name().to_str()?.parse::<u32>().ok())
        .max()
        .unwrap();
    assert!(last > 0 && last < 12_000, "{last}");
    let text = read(dir.path(), &format!("{last}/p"));
    let p: Vec<f64> = text
        .lines()
        .filter_map(|l| l.trim().parse::<f64>().ok())
        .filter(|v| *v > 1.0e4)
        .take(mesh.n_cells())
        .collect();
    assert_eq!(p.len(), mesh.n_cells());
    let outlet: Vec<f64> = mesh
        .patch("outlet")
        .unwrap()
        .faces()
        .map(|f| p[mesh.owner()[f]])
        .collect();
    let mean = outlet.iter().sum::<f64>() / outlet.len() as f64;
    assert!((mean / 0.75e6 - 1.0).abs() < 0.03, "{mean}");
    // Ahead of the shock the gas has expanded well below the back pressure.
    let lowest = p.iter().copied().fold(f64::MAX, f64::min);
    assert!(lowest < 0.4e6, "{lowest}");
}

#[test]
fn a_nozzle_whose_back_pressure_is_too_high_to_choke_starts_subsonic() {
    let dir = tempfile::tempdir().unwrap();
    let nozzle = air_nozzle(0.98e6);
    let theory = nozzle.quasi_one_d().unwrap();
    assert!(!theory.choked);
    // p/p0 = 0.98 is Mach 0.1705 for gamma = 1.4.
    assert!(
        (theory.outlet_mach - 0.1705).abs() < 2e-3,
        "{}",
        theory.outlet_mach
    );
    assert!((theory.outlet_pressure - 0.98e6).abs() < 1.0);
    let choked = air_nozzle(5.0e4).quasi_one_d().unwrap().mass_flow;
    assert!(theory.mass_flow > 0.0 && theory.mass_flow < choked);
    create(dir.path(), &Geometry::Revolved(nozzle)).unwrap();
    let p = read(dir.path(), "0/p");
    let lowest = p
        .lines()
        .filter_map(|l| l.trim().parse::<f64>().ok())
        .filter(|v| *v > 1.0e3)
        .fold(f64::MAX, f64::min);
    // Nowhere near the supersonic branch.
    assert!(lowest > 0.9e6, "{lowest}");
}

#[test]
fn an_axisymmetric_region_that_cannot_be_a_nozzle_is_refused_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let refuse = |nozzle: Revolved| {
        create(dir.path(), &Geometry::Revolved(nozzle))
            .unwrap_err()
            .to_string()
    };
    // No axis at all.
    let mut flat = air_nozzle(5.0e4);
    flat.sketch = drawn_duct(false);
    let e = refuse(flat);
    assert!(e.contains("bodies inside") || e.contains("'axis'"), "{e}");
    // An axis that is not on y = 0.
    let mut s = vortia_sketch::Sketch::default();
    let corners = [(0.0, 5.0), (60.0, 5.0), (60.0, 20.0), (0.0, 20.0)];
    let names = ["axis", "outlet", "wall", "inlet"];
    let ids: Vec<usize> = corners.iter().map(|&(x, y)| s.point(x, y)).collect();
    for i in 0..4 {
        let e = s.line(ids[i], ids[(i + 1) % 4]);
        s.name(e, names[i]);
    }
    let mut lifted = air_nozzle(5.0e4);
    lifted.sketch = s;
    assert!(refuse(lifted).contains("y = 0"));
    // No outlet.
    let mut closed = air_nozzle(5.0e4);
    closed.sketch = nozzle_section("lid");
    assert!(refuse(closed).contains("'outlet'"));
    // Conditions that cannot drive a flow, or a gas that cannot exist.
    assert!(refuse(air_nozzle(2.0e6)).contains("back pressure"));
    let mut gas = air_nozzle(5.0e4);
    gas.cp = 200.0;
    assert!(refuse(gas).contains("specific heat"));
    let mut hot = air_nozzle(5.0e4);
    hot.total_temperature = f64::NAN;
    assert!(refuse(hot).contains("total temperature"));
    let mut none = air_nozzle(5.0e4);
    none.iterations = 0;
    assert!(refuse(none).contains("iterations"));
    let mut wrong = air_nozzle(5.0e4);
    assert!(wrong.set("speed", 1.0).is_err());
    assert!(wrong.set("mol-weight", 24.0).is_ok());
}

/// A nozzle with the air it blows into, small enough for a test to run.
fn nozzle_and_air(back_pressure: f64) -> Revolved {
    Revolved {
        exterior: true,
        exterior_length: 4.0,
        exterior_height: 3.0,
        ..air_nozzle(back_pressure)
    }
}

fn largest_radius(mesh: &PolyMesh, x: std::ops::Range<f64>) -> f64 {
    mesh.points()
        .iter()
        .filter(|p| x.contains(&p.x))
        .map(|p| p.y.hypot(p.z))
        .fold(0.0, f64::max)
}

#[test]
fn a_drawn_nozzle_can_blow_into_a_box_of_still_air_with_friction_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let mut nozzle = nozzle_and_air(5.0e4);
    assert!(nozzle.set_word("physics", "rans").unwrap());
    assert!(nozzle.set_word("order", "first").unwrap());
    nozzle.iterations = 60;
    create(dir.path(), &Geometry::Revolved(nozzle)).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    assert!(check(&mesh, &MeshGeometry::compute(&mesh)).is_ok());
    let kind = |name: &str| mesh.patch(name).map(|p| p.kind.name().to_owned());
    assert_eq!(kind("farfield").as_deref(), Some("patch"));
    assert_eq!(kind("outlet").as_deref(), Some("patch"));
    assert_eq!(kind("divergent").as_deref(), Some("wall"));
    // The exit is at 60 mm, 12.99 mm in radius: the box ends at 4 radii and is 3 of them high.
    let exit = 0.010 * 1.6875_f64.sqrt();
    let end = mesh.points().iter().map(|p| p.x).fold(0.0, f64::max);
    assert!((end - (0.060 + 4.0 * exit)).abs() < 1.0e-9, "{end}");
    let high = largest_radius(&mesh, 0.0601..1.0);
    assert!((high - 3.0 * exit).abs() < 1.0e-3 * exit, "{high}");
    assert!(largest_radius(&mesh, 0.0..0.0599) < 0.0201);

    let schemes = read(dir.path(), "system/fvSchemes");
    assert!(schemes.contains("reconstruct(U)  upwind"), "{schemes}");
    assert!(read(dir.path(), "constant/turbulenceProperties").contains("SpalartAllmaras"));
    assert!(read(dir.path(), "0/U").contains("noSlip"));
    assert!(read(dir.path(), "0/p").contains("uniform 1000000"));
    assert!(read(dir.path(), "quasi1d.json").contains("\"choked\": true"));
    // It was made from a drawing: nothing says it came from Fluent.
    assert!(!dir.path().join(fluent::RECORD).exists());

    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("60/nuTilda").is_file());
}

#[test]
fn the_air_goes_on_the_side_of_the_exit_whichever_way_the_nozzle_is_drawn() {
    // The same half section, mirrored and drawn the other way round.
    let dir = tempfile::tempdir().unwrap();
    let exit = 10.0 * 1.6875_f64.sqrt();
    let corners = [
        (0.0, 20.0, "chamber"),
        (-10.0, 20.0, "convergent"),
        (-30.0, 10.0, "divergent"),
        (-60.0, exit, "exit"),
        (-60.0, 0.0, "axis"),
        (0.0, 0.0, "inlet"),
    ];
    let mut s = vortia_sketch::Sketch::default();
    let ids: Vec<usize> = corners.iter().map(|&(x, y, _)| s.point(x, y)).collect();
    for (i, corner) in corners.iter().enumerate() {
        let e = s.line(ids[i], ids[(i + 1) % corners.len()]);
        s.name(e, corner.2);
    }
    let mut nozzle = nozzle_and_air(5.0e4);
    nozzle.sketch = s;
    create(dir.path(), &Geometry::Revolved(nozzle)).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    assert!(check(&mesh, &MeshGeometry::compute(&mesh)).is_ok());
    let end = mesh.points().iter().map(|p| p.x).fold(0.0, f64::min);
    assert!((end + 0.060 + 4.0e-3 * exit).abs() < 1.0e-9, "{end}");
}

#[test]
fn the_order_of_a_drawn_nozzle_is_written_with_and_without_its_air() {
    for exterior in [false, true] {
        for (word, limiter) in [("first", "upwind"), ("second", "Minmod")] {
            let dir = tempfile::tempdir().unwrap();
            let mut nozzle = nozzle_and_air(5.0e4);
            nozzle.exterior = exterior;
            nozzle.set_word("order", word).unwrap();
            create(dir.path(), &Geometry::Revolved(nozzle)).unwrap();
            let schemes = read(dir.path(), "system/fvSchemes");
            assert!(
                schemes.contains(&format!("reconstruct(rho) {limiter};")),
                "{exterior} {word}: {schemes}"
            );
        }
    }
}

#[test]
fn air_around_a_nozzle_that_cannot_be_meshed_or_solved_is_refused_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let refuse = |change: &dyn Fn(&mut Revolved)| {
        let mut nozzle = nozzle_and_air(5.0e4);
        change(&mut nozzle);
        create(dir.path(), &Geometry::Revolved(nozzle))
            .unwrap_err()
            .to_string()
    };
    let e = refuse(&|n| {
        n.exterior = false;
        n.physics = Physics::Rans;
    });
    assert!(e.contains("exterior=yes"), "{e}");
    assert!(refuse(&|n| n.exterior_height = 1.2).contains("1.5 exit radii"));
    assert!(refuse(&|n| n.exterior_length = f64::NAN).contains("exterior length"));
    assert!(refuse(&|n| n.far_cell_size = Some(0.1)).contains("far cell size"));
    let e = refuse(&|n| {
        n.physics = Physics::Rans;
        n.viscosity = -1.0;
    });
    assert!(e.contains("viscosity"), "{e}");

    let mut nozzle = nozzle_and_air(5.0e4);
    for (name, word) in [("exterior", "maybe"), ("physics", "les"), ("order", "3")] {
        let e = nozzle.set_word(name, word).unwrap_err().to_string();
        assert!(e.contains(name) && e.contains(word), "{e}");
    }
    assert!(!nozzle.set_word("cell-size", "2").unwrap());
}

#[test]
fn an_exit_that_is_not_upright_cannot_have_air_around_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = vortia_sketch::Sketch::default();
    let corners = [
        (0.0, 0.0, "axis"),
        (62.0, 0.0, "exit"),
        (60.0, 13.0, "divergent"),
        (30.0, 10.0, "convergent"),
        (0.0, 20.0, "inlet"),
    ];
    let ids: Vec<usize> = corners.iter().map(|&(x, y, _)| s.point(x, y)).collect();
    for (i, corner) in corners.iter().enumerate() {
        let e = s.line(ids[i], ids[(i + 1) % corners.len()]);
        s.name(e, corner.2);
    }
    let mut nozzle = nozzle_and_air(5.0e4);
    nozzle.sketch = s;
    let e = create(dir.path(), &Geometry::Revolved(nozzle))
        .unwrap_err()
        .to_string();
    assert!(e.contains("upright"), "{e}");
}

#[test]
fn a_planar_drawn_region_refuses_a_drawing_with_an_axis_instead_of_walling_it() {
    let dir = tempfile::tempdir().unwrap();
    let err = create(
        dir.path(),
        &Geometry::Drawn(Drawn {
            sketch: nozzle_section("outlet"),
            ..Drawn::default()
        }),
    )
    .unwrap_err()
    .to_string();
    assert!(
        err.contains("'axis'") && err.contains("revolution"),
        "{err}"
    );
}

/// The settings text of a Fluent case on the mesh of [`air_nozzle`]: its patches as zones.
fn fluent_settings(viscous: bool) -> String {
    let models = if viscous {
        "(rp-inviscid? . #f) (rp-sa? . #t) (rp-turb? . #t)"
    } else {
        "(rp-inviscid? . #t) (rp-sa? . #f) (rp-turb? . #f)"
    };
    format!(
        r#"(operating-pressure 1000)
(materials ((gas fluid (density (ideal-gas . #f) (constant . 1.225)) (specific-heat (constant . 1004.5)) (thermal-conductivity (constant . 0.0242)) (viscosity (constant . 1.7894e-05)) (molecular-weight (constant . 28.9647)))))
(case-config ((rp-seg? . #f) (rp-axi? . #t) (rf-energy? . #t) {models} (rp-3d? . #f)))
(39 (3 fluid fluid 1)(
 (material . gas)
))
(39 (7 pressure-inlet inlet 1)(
 (p0 (constant . 999000) (profile "" ""))
 (t0 (constant . 300) (profile "" ""))
 (turb-viscosity-ratio-profile (constant . 10) (profile "" ""))
))
(39 (10 pressure-outlet outlet 1)(
 (p (constant . 49000) (profile "" ""))
 (t0 (constant . 290) (profile "" ""))
 (turb-viscosity-ratio-profile (constant . 10) (profile "" ""))
))
(39 (4 wall chamber 1)(
))
(39 (5 wall convergent 1)(
))
(39 (6 wall divergent 1)(
))
"#
    )
}

fn iterations(iterations: usize) -> fluent::FluentOptions {
    fluent::FluentOptions {
        iterations,
        ..Default::default()
    }
}

fn nozzle_mesh() -> vortia_foamfile::RawPolyMesh {
    air_nozzle(5.0e4).files().unwrap().raw_mesh.unwrap()
}

#[test]
fn a_fluent_case_becomes_a_case_with_its_own_conditions_and_runs() {
    use vortia_mesh::fluent_setup::{Viscous, parse};
    for viscous in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let setup = parse(&fluent_settings(viscous)).unwrap();
        let made =
            fluent::write(dir.path(), &setup, nozzle_mesh(), None, &iterations(400)).unwrap();
        assert_eq!(made.created.application, "vortiaCentralFoam");
        assert!(!made.from_saved_solution);
        assert!((made.gamma - 1.4).abs() < 2e-3);
        assert_eq!(made.boundaries.len(), 5);
        // Gauge pressures get the operating pressure; the outlet is the engine's own.
        let p = read(dir.path(), "0/p");
        assert!(p.contains("p0              uniform 1000000.0;"), "{p}");
        assert!(p.contains("shockAwarePressureOutlet") && p.contains("pFar = 50000.0;"));
        // The inlet's gas already expanding towards the outlet, and still gas at the
        // outlet's state where the inlet's share does not reach.
        let values = |file: &str| -> Vec<f64> {
            let text = read(dir.path(), file);
            let list = text.split("boundaryField").next().unwrap();
            list.lines().filter_map(|l| l.trim().parse().ok()).collect()
        };
        let (ps, ts) = (values("0/p"), values("0/T"));
        assert_eq!(ps.len(), made.created.cells);
        let range = |v: &[f64]| {
            v.iter()
                .fold((f64::MAX, f64::MIN), |a, x| (a.0.min(*x), a.1.max(*x)))
        };
        assert_eq!(range(&ps), (5.0e4, 1.0e6));
        let us: Vec<[f64; 3]> = read(dir.path(), "0/U")
            .split("boundaryField")
            .next()
            .unwrap()
            .lines()
            .filter_map(|l| {
                let v: Vec<f64> = l
                    .trim()
                    .strip_prefix('(')?
                    .strip_suffix(')')?
                    .split(' ')
                    .filter_map(|x| x.parse().ok())
                    .collect();
                v.try_into().ok()
            })
            .collect();
        assert_eq!(us.len(), ps.len());
        let (mut moving, mut still, mut fastest) = (0, 0, [0.0_f64; 3]);
        for ((p, t), u) in ps.iter().zip(&ts).zip(&us) {
            let speed2 = u.iter().map(|x| x * x).sum::<f64>();
            if speed2 == 0.0 {
                // At rest, at the outlet's temperature unless it is the inlet's own cell.
                assert!(*t == 290.0 || *p == 1.0e6, "{p} {t}");
                still += 1;
                continue;
            }
            moving += 1;
            // No loss on the way from the inlet: its total temperature and its entropy.
            let cp = 1.4 * 287.0 / 0.4;
            assert!(
                (t + speed2 / (2.0 * cp) - 300.0).abs() < 0.5,
                "{t} {speed2}"
            );
            assert!(
                (t / 300.0 - (p / 1.0e6).powf(0.4 / 1.4)).abs() < 2e-3,
                "{p} {t}"
            );
            if speed2 > fastest.iter().map(|x| x * x).sum::<f64>() {
                fastest = *u;
            }
        }
        // The fastest gas is past the throat, above the speed of sound and going downstream.
        assert!(moving > 100 && still > 10, "{moving} {still}");
        assert!(fastest[0] > 400.0 && fastest[2].abs() < 1e-6, "{fastest:?}");
        let u = read(dir.path(), "0/U");
        let turbulence = read(dir.path(), "constant/turbulenceProperties");
        if viscous {
            assert_eq!(made.viscous, Viscous::SpalartAllmaras);
            assert!(u.contains("noSlip") && turbulence.contains("SpalartAllmaras"));
            let nu_tilda = read(dir.path(), "0/nuTilda");
            assert!(nu_tilda.contains("viscosityRatioNuTilda"));
            // What comes in carries the ratio (10) times the laminar viscosity, as Fluent's cells do.
            assert!(
                nu_tilda.contains("refValue()[i] = 0.00017894/max(rho[i]"),
                "{nu_tilda}"
            );
            assert!(read(dir.path(), "0/nut").contains("nutUSpaldingWallFunction"));
            let thermo = read(dir.path(), "constant/thermophysicalProperties");
            assert!(thermo.contains("mu              1.7894e-5;"), "{thermo}");
        } else {
            assert!(u.contains("slip") && !u.contains("noSlip"));
            assert!(turbulence.contains("laminar"));
            assert!(!dir.path().join("0/nuTilda").exists());
        }
        assert!(read(dir.path(), "fluent-import.json").contains("\"patch\": \"inlet\""));
        // From its own start the march is the implicit one.
        let control = read(dir.path(), "system/controlDict");
        assert!(
            control.contains("implicit        yes;") && control.contains("maxCo           2;"),
            "{control}"
        );
        // With what lets the balance close: limiters held, and none on the velocity's gradient.
        assert!(control.contains("freezeLimiters  3000;"), "{control}");
        let schemes = read(dir.path(), "system/fvSchemes");
        assert!(schemes.contains("default         Gauss linear;\n    grad(nuTilda)   cellLimited"));
        end_at(dir.path(), 3);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap_or_else(|e| panic!("viscous {viscous}: {e}"));
        assert!(dir.path().join("3/p").is_file());
    }
}

/// The order of the scheme changes the reconstruction and leaves out the limiters it has not got.
#[test]
fn a_fluent_case_is_made_at_first_order_when_asked() {
    use vortia_mesh::fluent_setup::parse;
    let settings =
        fluent_settings(true).replace("wall chamber", "wall lip 1)(\n))\n(39 (8 wall chamber");
    let dir = tempfile::tempdir().unwrap();
    let options = fluent::FluentOptions {
        order: fluent::SpaceOrder::First,
        ..iterations(400)
    };
    let setup = parse(&settings).unwrap();
    fluent::write(dir.path(), &setup, nozzle_and_air_mesh(), None, &options).unwrap();
    let schemes = read(dir.path(), "system/fvSchemes");
    assert_eq!(schemes.matches(" upwind;\n    reconstruct").count(), 2);
    assert!(
        !schemes.contains("Minmod") && schemes.contains("HLLC;"),
        "{schemes}"
    );
    assert!(!read(dir.path(), "system/controlDict").contains("freezeLimiters"));
    end_at(dir.path(), 20);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
    assert!(dir.path().join("20/p").is_file());
}

#[test]
fn a_fluent_case_is_made_with_k_omega_sst_when_asked() {
    use fluent::FluentTurbulence::{KOmegaSst, KOmegaSstCompressible};
    use vortia_mesh::fluent_setup::parse;
    let with = |turbulence| fluent::FluentOptions {
        iterations: 400,
        turbulence,
        ..Default::default()
    };
    // Also where Fluent used a model whose name is not read.
    let text = fluent_settings(true).replace(
        " (turb-viscosity-ratio-profile",
        " (turb-intensity . 0.04)\n (turb-viscosity-ratio-profile",
    );
    let other = text.replace("(rp-sa? . #t)", "(rp-sa? . #f) (rp-kw? . #t)");
    assert_ne!(text, other);
    for (text, turbulence) in [(&text, KOmegaSst), (&other, KOmegaSstCompressible)] {
        let dir = tempfile::tempdir().unwrap();
        let setup = parse(text).unwrap();
        fluent::write(dir.path(), &setup, nozzle_mesh(), None, &with(turbulence)).unwrap();
        assert!(!dir.path().join("0/nuTilda").exists());
        let model = read(dir.path(), "constant/turbulenceProperties");
        assert!(model.contains("kOmegaSST;"), "{model}");
        assert_eq!(
            model.contains("SuzenHoffmann"),
            turbulence == KOmegaSstCompressible
        );
        // ω takes the k of the step before: enough steps for the inlet to settle.
        end_at(dir.path(), 200);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap_or_else(|e| panic!("{turbulence:?}: {e}"));
        // What comes in has the intensity of the zone and ten times the laminar viscosity.
        let inlet = |file: &str| -> Vec<f64> {
            let text = read(dir.path(), file);
            let patch = text.split("boundaryField").nth(1).unwrap();
            let patch = patch.split("    inlet\n").nth(1).unwrap();
            let list = patch.split("(\n").nth(1).unwrap();
            let list = list.split("\n)").next().unwrap();
            list.lines().map(|l| l.trim().parse().unwrap()).collect()
        };
        let (k, omega, nut) = (inlet("200/k"), inlet("200/omega"), inlet("200/nut"));
        assert!(!k.is_empty());
        let u = read(dir.path(), "0/k");
        assert!(u.contains("intensity       0.04;"), "{u}");
        for ((k, omega), nut) in k.iter().zip(&omega).zip(&nut) {
            // The gas at 1 MPa and 300 K, but for the little the inlet's speed takes off.
            let nu = 1.7894e-5 / (1.0e6 / (287.05 * 300.0));
            assert!(*k > 0.0, "{k}");
            assert!((k / omega / (10.0 * nu) - 1.0).abs() < 0.05, "{k} {omega}");
            assert!(*nut <= 1.01 * k / omega, "{nut}");
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let inviscid = parse(&fluent_settings(false)).unwrap();
    let e = fluent::write(dir.path(), &inviscid, nozzle_mesh(), None, &with(KOmegaSst))
        .unwrap_err()
        .to_string();
    assert!(e.contains("no turbulence model"), "{e}");
}

#[test]
fn a_saved_fluent_solution_is_the_start_and_a_lower_pressure_inlet_is_still_gas() {
    use vortia_mesh::fluent_setup::parse;
    let dir = tempfile::tempdir().unwrap();
    // The outlet as a second pressure inlet, as a far field is set in Fluent.
    let text = fluent_settings(true).replace(
        "(39 (10 pressure-outlet outlet 1)(\n (p (constant . 49000)",
        "(39 (10 pressure-inlet outlet 1)(\n (p0 (constant . 49000)",
    );
    let setup = parse(&text).unwrap();
    let mesh = nozzle_mesh();
    let cells = mesh.owner.iter().max().unwrap() + 1;
    let start = fluent::Start {
        p: vec![6.0e4; cells],
        t: vec![280.0; cells],
        axial: vec![1.5; cells],
        radial: vec![0.0; cells],
        nu_tilda: Some(vec![1.0e-4; cells]),
        saved: true,
    };
    let made = fluent::write(
        dir.path(),
        &setup,
        mesh.clone(),
        Some(&start),
        &iterations(10),
    )
    .unwrap();
    assert!(made.from_saved_solution);
    let p = read(dir.path(), "0/p");
    assert!(p.contains(&format!("nonuniform List<scalar> {cells}\n(\n60000.0\n")));
    assert!(read(dir.path(), "0/U").contains("(1.5 0.0 0)"));
    let u = read(dir.path(), "0/U");
    assert!(u.contains("farFieldPressureVelocity") && u.contains("totalT = 290.0, pFar = "));
    assert!(read(dir.path(), "0/T").contains("inletOutletTotalTemperature"));
    // From the saved solution the march is the explicit one, which holds it closest.
    let control = read(dir.path(), "system/controlDict");
    assert!(
        !control.contains("implicit") && control.contains("maxCo           0.2;"),
        "{control}"
    );
    end_at(dir.path(), 2);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();

    // A start of another size, or one that is not physical, is refused before anything is written.
    let other = tempfile::tempdir().unwrap();
    let mut short = start.clone();
    short.t.pop();
    assert!(
        fluent::write(
            other.path(),
            &setup,
            mesh.clone(),
            Some(&short),
            &iterations(10)
        )
        .is_err()
    );
    let mut cold = start.clone();
    cold.t[0] = -1.0;
    assert!(
        fluent::write(
            other.path(),
            &setup,
            mesh.clone(),
            Some(&cold),
            &iterations(10)
        )
        .is_err()
    );
    let mut bare = start;
    bare.nu_tilda = None;
    assert!(fluent::write(other.path(), &setup, mesh, Some(&bare), &iterations(10)).is_err());
    assert!(files::is_empty_dir(other.path()));
}

#[test]
fn a_fluent_case_the_solver_would_not_solve_as_stated_is_refused_with_the_reason() {
    use vortia_mesh::fluent_setup::parse;
    let dir = tempfile::tempdir().unwrap();
    let base = fluent_settings(true);
    let refused = |text: String, why: &str| {
        let setup = parse(&text).unwrap();
        let e = fluent::write(dir.path(), &setup, nozzle_mesh(), None, &iterations(10))
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "expected '{why}' in '{e}'");
    };
    refused(
        base.replace("(rp-axi? . #t)", "(rp-axi? . #f)"),
        "axisymmetric",
    );
    refused(
        base.replace("(rf-energy? . #t)", "(rf-energy? . #f)"),
        "energy",
    );
    refused(
        base.replace("(rp-sa? . #t)", "(rp-sa? . #f) (rp-kw? . #t)"),
        "turbulence model",
    );
    refused(
        base.replace("(ideal-gas . #f) (constant . 1.225)", "(constant . 1.225)"),
        "ideal",
    );
    refused(
        base.replace(
            "(specific-heat (constant . 1004.5))",
            "(specific-heat (polynomial 1 2))",
        ),
        "specific heat",
    );
    refused(
        base.replace("(constant . 1004.5)", "(constant . 200)"),
        "gas constant",
    );
    refused(
        base.replace(
            "(t0 (constant . 300) (profile \"\" \"\"))",
            "(t0 (profile \"a\" \"b\"))",
        ),
        "total temperature",
    );
    refused(
        base.replace("(39 (5 wall convergent 1)(\n))\n", ""),
        "convergent",
    );
    refused(
        base.replace("5 wall convergent", "5 velocity-inlet convergent"),
        "velocity-inlet",
    );
    refused(
        base.replace("pressure-inlet inlet", "wall inlet"),
        "no pressure inlet",
    );
    refused(
        base.replace("(p (constant . 49000)", "(p (constant . -1000)"),
        "above zero",
    );
    let wall = |body: &str| {
        base.replace(
            "(39 (6 wall divergent 1)(\n))",
            &format!("(39 (6 wall divergent 1)(\n {body}\n))"),
        )
    };
    refused(wall("(moving? . #t)"), "moves");
    refused(wall("(shear-bc . 1)"), "no-slip");
    refused(wall("(rough-bc . 1)"), "rough");
    refused(
        wall("(thermal-bc . 0) (t (constant . 600))"),
        "wall-temperature=K",
    );
    refused(
        wall("(thermal-bc . 1) (q (constant . 5000))"),
        "wall-temperature=K",
    );
    refused(
        wall("(thermal-bc . 1) (q (profile \"a\" \"b\"))"),
        "wall-temperature=K",
    );
    let setup = parse(&base).unwrap();
    assert!(fluent::write(dir.path(), &setup, nozzle_mesh(), None, &iterations(0)).is_err());
    assert!(files::is_empty_dir(dir.path()));
}

/// The nozzle of [`nozzle_section`] letting its gas out into still air: a box of air 340 mm long
/// and 80 mm high past the exit.
fn nozzle_and_air_mesh() -> vortia_foamfile::RawPolyMesh {
    use vortia_mesh::tri2d::{Extrusion, Options, Region, Segment, mesh};
    let exit = 10.0 * 1.6875_f64.sqrt();
    let corners = [
        [0.0, 0.0],
        [400.0, 0.0],
        [400.0, 80.0],
        [60.0, 80.0],
        [60.0, exit],
        [30.0, 10.0],
        [10.0, 20.0],
        [0.0, 20.0],
    ];
    let names = [
        "axis",
        "outlet",
        "outlet",
        "lip",
        "divergent",
        "convergent",
        "chamber",
        "inlet",
    ];
    let outline = (0..corners.len())
        .map(|i| Segment {
            points: vec![corners[i], corners[(i + 1) % corners.len()]],
            patch: names[i].to_owned(),
            kind: "patch".to_owned(),
            size: None,
        })
        .collect();
    let region = Region {
        loops: vec![outline],
    };
    let mut raw = mesh(
        &region,
        &Options::new(4.0, Extrusion::Wedge { degrees: 5.0 }),
    )
    .unwrap();
    for p in &mut raw.points {
        *p = vortia_core::Vec3::new(p.x * 1e-3, p.y * 1e-3, p.z * 1e-3);
    }
    raw
}

/// The numbers of a cell field as the case holds it, a vector's three in a row.
fn start_of(dir: &Path, file: &str) -> Vec<f64> {
    let text = read(dir, file);
    let list = text.split("boundaryField").next().unwrap();
    let list = list.split_once("\n(\n").unwrap().1;
    list.split(|c: char| c.is_whitespace() || "();".contains(c))
        .filter_map(|v| v.parse().ok())
        .collect()
}

#[test]
fn a_nozzle_that_blows_into_still_air_starts_with_its_jet_laid_out_to_the_outlet() {
    use vortia_mesh::fluent_setup::parse;
    let mesh = nozzle_and_air_mesh();
    let centres = crate::revolved::cell_centres(&mesh);
    let settings =
        fluent_settings(true).replace("wall chamber", "wall lip 1)(\n))\n(39 (8 wall chamber");
    // 0.05 of the total pressure is Mach 2.601 and 2.9 times the throat's section (NACA 1135).
    let (mach, radius) = (2.601_f64, 0.010 * 2.9_f64.sqrt());
    let temperature = 300.0 / (1.0 + 0.2 * mach * mach);
    let speed = mach * (1.4 * 287.05 * temperature).sqrt();
    for turbulence in [
        fluent::FluentTurbulence::AsInFluent,
        fluent::FluentTurbulence::KOmegaSst,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let options = fluent::FluentOptions {
            turbulence,
            ..iterations(400)
        };
        let setup = parse(&settings).unwrap();
        fluent::write(dir.path(), &setup, mesh.clone(), None, &options).unwrap();
        let (p, t, u) = (
            start_of(dir.path(), "0/p"),
            start_of(dir.path(), "0/T"),
            start_of(dir.path(), "0/U"),
        );
        assert_eq!(
            (p.len(), t.len(), u.len()),
            (centres.len(), centres.len(), 3 * centres.len())
        );
        let (mut jet, mut air) = (0, 0);
        for (i, c) in centres.iter().enumerate().filter(|(_, c)| c.x > 0.060) {
            let r = c.y.hypot(c.z);
            if (r / radius - 1.0).abs() < 0.02 {
                continue;
            }
            assert!(
                (p[i] / 5.0e4 - 1.0).abs() < 1e-9 || r > radius,
                "{c:?} {}",
                p[i]
            );
            if r < radius {
                jet += 1;
                assert!((t[i] / temperature - 1.0).abs() < 5e-3, "{c:?} {}", t[i]);
                assert!((u[3 * i] / speed - 1.0).abs() < 5e-3, "{c:?} {}", u[3 * i]);
                assert!(u[3 * i + 1] == 0.0 && u[3 * i + 2] == 0.0);
            } else if r > 2.0 * radius && c.x > 0.15 {
                air += 1;
                assert!(u[3 * i].hypot(u[3 * i + 1]) < 0.2 * speed, "{c:?}");
            }
        }
        assert!(jet > 100 && air > 100, "{jet} {air}");
        if turbulence == fluent::FluentTurbulence::KOmegaSst {
            // The jet carries the inlet's intensity, 5 %, of its own speed.
            let k = start_of(dir.path(), "0/k");
            let i = centres
                .iter()
                .position(|c| c.x > 0.3 && c.y.hypot(c.z) < 0.5 * radius)
                .unwrap();
            assert!((k[i] / (1.5 * 0.0025 * speed * speed) - 1.0).abs() < 0.02);
        }
        end_at(dir.path(), 50);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap_or_else(|e| panic!("{turbulence:?}: {e}"));
    }
    // A pressure outside that holds a shock inside the nozzle leaves no such jet.
    let dir = tempfile::tempdir().unwrap();
    let setup = parse(&settings.replace("constant . 49000", "constant . 799000")).unwrap();
    fluent::write(dir.path(), &setup, mesh, None, &iterations(10)).unwrap();
    let u = start_of(dir.path(), "0/U");
    let far = centres
        .iter()
        .position(|c| c.x > 0.35 && c.y.hypot(c.z) < 0.5 * radius)
        .unwrap();
    assert!(u[3 * far] < 0.2 * speed, "{}", u[3 * far]);
}

/// A wall the Fluent case holds at a temperature is not made adiabatic without a word: the person
/// states what it does, and the case does that and says so. Without friction no wall is felt.
#[test]
fn the_walls_of_a_fluent_case_are_held_at_the_temperature_that_is_asked() {
    use fluent::WallHeat;
    use vortia_mesh::fluent_setup::parse;
    let warm = |viscous: bool| {
        fluent_settings(viscous).replace(
            "(39 (6 wall divergent 1)(\n))",
            "(39 (6 wall divergent 1)(\n (thermal-bc . 0) (t (constant . 250)) (moving? . #f)\n))",
        )
    };
    let with = |heat| fluent::FluentOptions {
        iterations: 20,
        wall_temperature: heat,
        ..Default::default()
    };
    let make = |text: &str, heat| {
        let dir = tempfile::tempdir().unwrap();
        let setup = parse(text).unwrap();
        fluent::write(dir.path(), &setup, nozzle_mesh(), None, &with(heat)).map(|made| (dir, made))
    };

    let (dir, made) = make(&warm(true), WallHeat::from_word("250")).unwrap();
    let t = read(dir.path(), "0/T");
    assert_eq!(t.matches("uniform 250.0;").count(), 3, "{t}");
    let says = |made: &fluent::FluentCase, what: &str| {
        made.boundaries
            .iter()
            .filter(|b| b.condition.contains(what))
            .count()
    };
    assert_eq!(says(&made, "held at 250 K"), 3);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::rho_central::run_vortia(&case, |_| {}).unwrap();

    let (dir, made) = make(&warm(true), WallHeat::from_word("adiabatic")).unwrap();
    assert!(!read(dir.path(), "0/T").contains("250.0"));
    assert_eq!(says(&made, "adiabatic"), 3);

    assert!(make(&warm(true), None).is_err());
    assert!(make(&warm(false), None).is_ok());
    assert!(make(&warm(false), WallHeat::from_word("250")).is_err());
    for word in ["0", "-3", "hot", "nan", "inf", "10000"] {
        assert_eq!(WallHeat::from_word(word), None, "{word}");
    }
}

/// The heat the hot wall of a solved room puts in, over what conduction alone would carry across a
/// square one; the cold wall takes out the same.
fn nusselt(room: &Enclosure) -> f64 {
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Enclosure(room.clone())).unwrap();
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    let steps = vortia_solvers::buoyant::run(&case, |_| {}).unwrap();
    assert!(steps.len() < 5000, "it did not settle");
    let (mesh, _) = case.mesh().unwrap();
    let geometry = MeshGeometry::compute(&mesh);
    let time = dir.path().join(&steps.last().unwrap().time);
    let t = vortia_fields::ScalarField::read(time.join("T"))
        .unwrap()
        .internal
        .expand(mesh.n_cells())
        .unwrap();
    let heat = |patch: &str, wall: f64| -> f64 {
        let area = &geometry.face_areas;
        mesh.patch(patch)
            .unwrap()
            .faces()
            .map(|f| {
                let cell = mesh.owner()[f];
                let normal = area[f] / area[f].norm();
                let away = (geometry.face_centres[f] - geometry.cell_centres[cell]).dot(normal);
                area[f].norm() * (wall - t[cell]) / away
            })
            .sum()
    };
    let (gained, lost) = (heat("hot", room.hot), -heat("cold", room.cold));
    assert!(((gained - lost) / gained).abs() < 1e-3, "{gained} {lost}");
    gained / (0.01 * (room.hot - room.cold))
}

/// The viscosity that gives a room 40 mm high its Rayleigh number.
fn at_rayleigh(mut room: Enclosure, rayleigh: f64) -> Enclosure {
    room.prandtl = 0.71;
    room.viscosity *= (room.rayleigh().unwrap() / rayleigh).sqrt();
    room
}

#[test]
fn a_heated_enclosure_carries_the_heat_of_the_benchmark() {
    // De Vahl Davis (1983): the mean Nusselt number at Ra = 1e4 and 1e6.
    for (rayleigh, reference, percent) in [(1.0e4, 2.243, 0.3), (1.0e6, 8.800, 1.5)] {
        let found = nusselt(&at_rayleigh(Enclosure::default(), rayleigh));
        let off = 100.0 * (found / reference - 1.0);
        assert!(off.abs() < percent, "Ra {rayleigh}: {found}, {off:.2} %");
    }
}

/// A closed square drawing of 40 mm, its lines named in order from the floor.
fn room(names: [&str; 4]) -> vortia_sketch::Sketch {
    let corners = [(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)];
    let mut sketch = vortia_sketch::Sketch::default();
    let points = corners.map(|(x, y)| sketch.point(x, y));
    for (i, name) in names.iter().enumerate() {
        let line = sketch.line(points[i], points[(i + 1) % 4]);
        sketch.name(line, name);
    }
    sketch
}

#[test]
fn a_drawn_room_is_meshed_with_triangles_and_carries_the_same_heat() {
    let mut drawn = Enclosure::drawn(room(["floor", "cold", "ceiling", "hot"]));
    drawn.set("cell-size", 0.8).unwrap();
    let found = nusselt(&at_rayleigh(drawn, 1.0e5));
    assert!((found / 4.519 - 1.0).abs() < 0.03, "{found}");
}

#[test]
fn a_heated_enclosure_says_what_it_cannot_be() {
    let refused = |room: &Enclosure| {
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::Enclosure(room.clone()))
            .unwrap_err()
            .to_string()
    };
    let with = |name: &str, value: f64| {
        let mut room = Enclosure::default();
        room.set(name, value).unwrap();
        room
    };
    assert!(refused(&with("hot-temperature", 290.0)).contains("hotter"));
    assert!(refused(&with("hot-temperature", f64::NAN)).contains("hot temperature"));
    assert!(refused(&with("cells-x", 33.0)).contains("even"));
    assert!(refused(&with("grading", 0.0)).contains("grading"));
    assert!(Enclosure::default().set("cell-size", 1.0).is_err());
    let open = Enclosure::drawn(room(["floor", "cold", "outlet", "hot"]));
    assert!(refused(&open).contains("'outlet'"));
    let still = Enclosure::drawn(room(["floor", "wall", "ceiling", "hot"]));
    assert!(refused(&still).contains("'cold'"));
}

#[test]
fn a_duct_says_what_it_cannot_be() {
    let refused = |settings: &[(&str, f64)]| {
        let mut duct = Duct::new(DuctSection::Pipe);
        for &(name, value) in settings {
            duct.set(name, value).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::Duct(duct))
            .unwrap_err()
            .to_string()
    };
    for name in [
        "diameter",
        "length",
        "speed",
        "viscosity",
        "prandtl",
        "rho-cp",
        "inlet-temperature",
        "wall-temperature",
        "y-plus",
    ] {
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY, 1.0e300] {
            assert!(!refused(&[(name, value)]).is_empty(), "{name} {value}");
        }
    }
    assert!(refused(&[("heat-flux", f64::NAN)]).contains("heat flux"));
    assert!(refused(&[("cells-x", 0.0)]).contains("cells"));
    assert!(refused(&[("y-plus", 1000.0)]).contains("y-plus=1"));
    assert!(Duct::new(DuctSection::Pipe).set("height", 1.0).is_err());
    assert!(
        Duct::new(DuctSection::Channel)
            .set("diameter", 1.0)
            .is_err()
    );
    assert!(Duct::new(DuctSection::Pipe).set("cells-x", 1.5).is_err());
}

#[test]
fn the_first_cell_of_a_duct_is_where_its_y_plus_asks() {
    for (section, y_plus) in [(DuctSection::Pipe, 1.0), (DuctSection::Channel, 40.0)] {
        let mut duct = Duct::new(section);
        duct.speed = 5.0;
        duct.y_plus = y_plus;
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::Duct(duct.clone())).unwrap();
        let mesh = vortia_solvers::Case::open(dir.path())
            .unwrap()
            .mesh()
            .unwrap()
            .0;
        let geometry = MeshGeometry::compute(&mesh);
        let face = mesh.patch("wall").unwrap().start;
        let cell = mesh.owner()[face];
        let y = (geometry.face_centres[face] - geometry.cell_centres[cell])
            .y
            .abs();
        // Blasius: u_tau = U sqrt(0.316 Re^-1/4 / 8), within 5 % of Petukhov's here.
        let u_tau = duct.speed * (0.316 * duct.reynolds().powf(-0.25) / 8.0).sqrt();
        let found = y * u_tau / duct.viscosity;
        assert!((found / y_plus - 1.0).abs() < 0.1, "{found} for {y_plus}");
    }
}

#[test]
fn a_bank_of_tubes_says_what_it_cannot_be() {
    let refused = |settings: &[(&str, f64)]| {
        let mut bank = TubeBank::new(TubeArrangement::Staggered);
        for &(name, value) in settings {
            bank.set(name, value).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::TubeBank(bank))
            .unwrap_err()
            .to_string()
    };
    for name in [
        "diameter",
        "transverse-pitch",
        "longitudinal-pitch",
        "speed",
        "viscosity",
        "prandtl",
        "rho-cp",
        "bulk-temperature",
        "wall-temperature",
    ] {
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY, 1.0e300] {
            assert!(!refused(&[(name, value)]).is_empty(), "{name} {value}");
        }
    }
    // Tubes that touch, in a row and from one row to the next.
    assert!(refused(&[("transverse-pitch", 0.0105)]).contains("transverse pitch"));
    assert!(
        refused(&[("transverse-pitch", 0.012), ("longitudinal-pitch", 0.008)]).contains("next row")
    );
    assert!(refused(&[("wall-temperature", 300.0)]).contains("no heat"));
    assert!(refused(&[("heat-flux", f64::NAN)]).contains("heat flux"));
    assert!(refused(&[("cells-around", 4.0)]).contains("cells"));
    assert!(refused(&[("speed", 0.5), ("y-plus", 0.0)]).contains("y-plus"));
    assert!(refused(&[("speed", 0.5), ("y-plus", 900.0)]).contains("y-plus=1"));
    assert!(refused(&[("unsteady", 1.0), ("duration", 0.0)]).contains("duration"));
    assert!(refused(&[("courant", -1.0)]).contains("Courant"));
    let mut bank = TubeBank::new(TubeArrangement::InLine);
    assert!(bank.set("unsteady", 2.0).is_err());
    assert!(bank.set("height", 1.0).is_err());
    assert!(bank.set("cells-around", 20.5).is_err());
}

#[test]
fn a_bank_of_tubes_leaves_the_room_and_the_first_cell_it_should() {
    let square = 1.25 * 2.0_f64.sqrt();
    for (arrangement, pitches, speed) in [
        (TubeArrangement::Staggered, (2.0, 2.0), 0.005),
        (TubeArrangement::Staggered, (2.0, 2.0), 0.5),
        // Rows that reach into each other: a square bank turned by 45° and triangles.
        (TubeArrangement::Staggered, (square, 0.5 * square), 0.005),
        (TubeArrangement::Staggered, (1.25, 1.0825), 0.005),
        (TubeArrangement::Staggered, (2.17, 0.625), 0.005),
        (TubeArrangement::Staggered, (1.5, 4.0), 0.005),
        (TubeArrangement::InLine, (1.25, 1.25), 0.005),
        (TubeArrangement::InLine, (3.0, 1.5), 0.5),
    ] {
        let mut bank = TubeBank::new(arrangement);
        let d = bank.diameter;
        bank.transverse_pitch = pitches.0 * d;
        bank.longitudinal_pitch = pitches.1 * d;
        bank.speed = speed;
        bank.cells_around = 64;
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::TubeBank(bank.clone())).unwrap();
        let mesh = vortia_solvers::Case::open(dir.path())
            .unwrap()
            .mesh()
            .unwrap()
            .0;
        let geometry = MeshGeometry::compute(&mesh);
        assert!(
            geometry.cell_volumes.iter().all(|&v| v > 0.0),
            "{pitches:?}"
        );
        let rows = if arrangement == TubeArrangement::Staggered {
            2.0
        } else {
            1.0
        };
        let height = 0.5 * bank.transverse_pitch;
        let room = rows * (bank.longitudinal_pitch * height - std::f64::consts::PI * d * d / 8.0);
        let volume: f64 = geometry.cell_volumes.iter().sum();
        assert!(
            (volume / (room * height) - 1.0).abs() < 3.0e-3,
            "{pitches:?}: {volume}"
        );
        if !bank.is_laminar() {
            let patch = mesh.patch("tubes").unwrap();
            let u_tau = bank.greatest_speed() * (2.5 / bank.reynolds().sqrt()).sqrt();
            for face in patch.start..patch.start + patch.size {
                let cell = mesh.owner()[face];
                let y = (geometry.face_centres[face] - geometry.cell_centres[cell]).norm();
                let y_plus = y * u_tau / bank.viscosity;
                assert!((0.8..5.0).contains(&y_plus), "{pitches:?}: {y_plus}");
            }
        }
    }
}

#[test]
fn a_stirred_tank_is_all_its_room_and_its_middle_turns() {
    for (blades, baffles, model) in [
        (6, 4, EddyModel::RealizableKEpsilon),
        (0, 0, EddyModel::RealizableKEpsilon),
        (3, 2, EddyModel::KOmegaSst),
        (2, 7, EddyModel::RealizableKEpsilon),
    ] {
        let tank = StirredTank {
            blades,
            baffles,
            model,
            ..StirredTank::default()
        };
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::StirredTank(tank.clone())).unwrap();
        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        let what = format!("{blades} blades, {baffles} baffles");
        let geometry = MeshGeometry::compute(&mesh);
        assert!(geometry.cell_volumes.iter().all(|&v| v > 0.0), "{what}");
        let report = check(&mesh, &geometry);
        let bad = report.unsolvable();
        assert!(bad.is_empty(), "{what}: {bad:?}");

        let circle = |d: f64| 0.25 * std::f64::consts::PI * d * d;
        let solid = if blades == 0 {
            circle(tank.rotor_diameter)
        } else {
            let reach = 0.5 * (tank.rotor_diameter - tank.shaft_diameter);
            circle(tank.shaft_diameter) + blades as f64 * reach * tank.blade_thickness
        };
        let held = baffles as f64 * tank.baffle_width * tank.baffle_thickness;
        let height = {
            let z = mesh.points().iter().map(|p| p.z);
            z.clone().fold(f64::MIN, f64::max) - z.fold(f64::MAX, f64::min)
        };
        let room = circle(tank.tank_diameter) - solid - held;
        let area = geometry.total_volume() / height;
        assert!((area / room - 1.0).abs() < 0.01, "{what}: {area} {room}");

        // The zone holds the rotor and none of what stands still.
        let turning = turning_cells(dir.path());
        let inside = |cell: usize| turning.contains(&cell);
        let cells = |patch: &str| {
            let patch = mesh.patch(patch).unwrap();
            mesh.owner()[patch.start..patch.start + patch.size].to_vec()
        };
        assert!(cells("rotor").into_iter().all(inside), "{what}");
        assert!(!cells("tank").into_iter().any(inside), "{what}");
        if baffles > 0 {
            assert!(!cells("baffles").into_iter().any(inside), "{what}");
        } else {
            assert!(mesh.patch("baffles").is_none(), "{what}");
        }

        let turbulence = read(dir.path(), "constant/turbulenceProperties");
        let (eddy, field) = match model {
            EddyModel::KOmegaSst => ("kOmegaSST", "0/omega"),
            EddyModel::RealizableKEpsilon => ("realizableKE", "0/epsilon"),
        };
        assert!(turbulence.contains(eddy), "{turbulence}");
        assert!(dir.path().join(field).is_file());
        end_at(dir.path(), 3);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap();
    }

    let mut slow = StirredTank::default();
    slow.set("viscosity", 1.0e-3).unwrap();
    assert!(slow.is_laminar());
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::StirredTank(slow)).unwrap();
    assert!(read(dir.path(), "constant/turbulenceProperties").contains("laminar"));
    assert!(!dir.path().join("0/k").exists());
}

/// The part with the blades meets the other face to face all around, and each step turns it some
/// whole faces; the solver refuses it otherwise.
#[test]
fn a_stirred_tank_followed_in_time_slides_along_its_seam() {
    for (blades, baffles, whole, faces) in [
        (6, 4, false, 1),
        (3, 2, false, 4),
        (0, 3, false, 1),
        (4, 3, true, 2),
    ] {
        let what = format!("{blades} blades, {baffles} baffles, whole {whole}");
        let mut tank = StirredTank {
            blades,
            baffles,
            cells: 24,
            ..StirredTank::default()
        };
        tank.set_whole(whole);
        tank.cells = 24;
        for (name, value) in [("revolutions", 2.0), ("faces-per-step", faces as f64)] {
            tank.set(name, value).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::StirredTank(tank.clone())).unwrap();
        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        let geometry = MeshGeometry::compute(&mesh);
        let bad = check(&mesh, &geometry).unsolvable();
        assert!(bad.is_empty(), "{what}: {bad:?}");
        let [turning, stays] = ["rotorSide", "tankSide"].map(|p| mesh.patch(p).unwrap().size);
        assert_eq!(turning, stays, "{what}");
        assert!(!dir.path().join("constant/MRFProperties").exists());

        let control = read(dir.path(), "system/controlDict");
        let entry = |name: &str| -> f64 {
            let line = control.lines().find(|l| l.starts_with(name)).unwrap();
            let value = line.split_whitespace().nth(1).unwrap();
            value.trim_end_matches(';').parse().unwrap()
        };
        // Both turns, in a number of pictures that is neither a few nor too many.
        let turn = 60.0 / tank.rpm;
        assert!(entry("endTime") > 1.999 * turn, "{what}: {control}");
        let pictures = entry("endTime") / entry("deltaT") / entry("writeInterval");
        let most = if whole { 24.0 } else { 60.0 };
        assert!(
            pictures > 7.9 && pictures < most + 1.0,
            "{what}: {pictures}"
        );

        let (end, step) = (entry("endTime"), entry("deltaT"));
        let ends = |at: f64| format!("endTime         {at};");
        let two = control.replace(&ends(end), &ends(2.0 * step));
        assert_ne!(two, control);
        std::fs::write(dir.path().join("system/controlDict"), two).unwrap();
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap();
    }

    let mut tank = StirredTank::default();
    for (name, value) in [("moving", 1.0), ("passage", 1.0)] {
        tank.set(name, value).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let said = create(dir.path(), &Geometry::StirredTank(tank)).unwrap_err();
    assert!(said.to_string().contains("the whole turn"), "{said}");
}

#[test]
fn a_whole_stirred_tank_is_all_its_liquid_and_turns_with_its_shaft() {
    let mut tank = StirredTank::default();
    for (name, value) in [("whole", 1.0), ("cells", 24.0), ("viscosity", 1.0e-3)] {
        tank.set(name, value).unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::StirredTank(tank.clone())).unwrap();
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geometry = MeshGeometry::compute(&mesh);
    assert!(geometry.cell_volumes.iter().all(|&v| v > 0.0));
    let bad = check(&mesh, &geometry).unsolvable();
    assert!(bad.is_empty(), "{bad:?}");
    // Nothing is left of the sides that close on the axis.
    let names: Vec<&str> = mesh.patches().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["rotor", "tank", "baffles", "surface"]);

    let whole = tank.whole.unwrap();
    let circle = |d: f64| 0.25 * std::f64::consts::PI * d * d;
    let depth = whole.liquid_height;
    let disc = circle(whole.disc_diameter) * whole.disc_thickness;
    let shaft = circle(tank.shaft_diameter) * (depth - whole.clearance);
    // What the disc does not already take of a blade.
    let on_disc = 0.5 * (whole.disc_diameter - tank.rotor_diameter) + whole.blade_length;
    let blade = whole.blade_length * whole.blade_height - on_disc * whole.disc_thickness;
    let solid = disc
        + shaft
        + tank.blades as f64 * blade * tank.blade_thickness
        + tank.baffles as f64 * tank.baffle_width * tank.baffle_thickness * depth;
    let room = circle(tank.tank_diameter) * depth - solid;
    let volume = geometry.total_volume();
    assert!((volume / room - 1.0).abs() < 0.005, "{volume} {room}");
    let patch = mesh.patch("surface").unwrap();
    let area: f64 = (patch.start..patch.start + patch.size)
        .map(|f| geometry.face_areas[f].norm())
        .sum();
    let open = circle(tank.tank_diameter)
        - circle(tank.shaft_diameter)
        - tank.baffles as f64 * tank.baffle_width * tank.baffle_thickness;
    assert!((area / open - 1.0).abs() < 0.005, "{area} {open}");

    let turning = turning_cells(dir.path());
    let cells = |patch: &str| {
        let patch = mesh.patch(patch).unwrap();
        mesh.owner()[patch.start..patch.start + patch.size].to_vec()
    };
    // The shaft turns up to the surface.
    assert!(cells("rotor").into_iter().all(|c| turning.contains(&c)));
    for still in ["tank", "baffles"] {
        assert!(!cells(still).into_iter().any(|c| turning.contains(&c)));
    }
    end_at(dir.path(), 3);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap();
}

#[test]
fn pitched_blades_are_flat_and_look_to_where_they_push() {
    for (pitch, rpm, down) in [
        (45.0, 120.0, true),
        (45.0, -120.0, true),
        (-60.0, 120.0, false),
    ] {
        let what = format!("{pitch} degrees at {rpm} rpm");
        let mut tank = StirredTank::default();
        tank.set_whole(true);
        tank.set_pitched(true);
        assert_eq!(tank.blades, 4);
        for (name, value) in [("cells", 24.0), ("blade-pitch", pitch), ("rpm", rpm)] {
            tank.set(name, value).unwrap();
        }
        let whole = tank.whole.unwrap();
        let (sin, cos) = pitch.abs().to_radians().sin_cos();
        let (tip, shaft) = (0.5 * tank.rotor_diameter, 0.5 * tank.shaft_diameter);
        for moving in [false, true] {
            tank.moving = moving.then(Moving::default);
            let dir = tempfile::tempdir().unwrap();
            create(dir.path(), &Geometry::StirredTank(tank.clone())).unwrap();
            let mesh = PolyMesh::read_case(dir.path()).unwrap();
            let geometry = MeshGeometry::compute(&mesh);
            let bad = check(&mesh, &geometry).unsolvable();
            assert!(bad.is_empty(), "{what}: {bad:?}");
            // The two flat sides of every blade, as large as they are drawn.
            let (mut ahead, mut behind) = (0.0, 0.0);
            let patch = mesh.patch("rotor").unwrap();
            for f in patch.start..patch.start + patch.size {
                let (at, area) = (geometry.face_centres[f], geometry.face_areas[f]);
                let radius = at.x.hypot(at.y);
                // Not the hub's ends, the blades' edges nor their tips.
                let size = area.norm();
                if radius < 1.1 * shaft || radius > 0.99 * tip || area.z.abs() > 0.99 * size {
                    continue;
                }
                assert!((area.z.abs() / size - cos).abs() < 0.01, "{what}: {at:?}");
                // Out of the fluid, so into the blade.
                let goes = rpm.signum() * (at.x * area.y - at.y * area.x);
                let side = if goes < 0.0 { &mut ahead } else { &mut behind };
                *side += size;
                // The side that goes ahead looks at the liquid it pushes.
                assert_eq!(area.z > 0.0, (goes < 0.0) == down, "{what}: {at:?}");
            }
            let side = tank.blades as f64 * (0.99 * tip - 1.1 * shaft) * whole.blade_height;
            for area in [ahead, behind] {
                assert!((area / side - 1.0).abs() < 0.1, "{what}: {area} {side}");
            }
            let circle = |d: f64| 0.25 * std::f64::consts::PI * d * d;
            let over = whole.liquid_height - whole.clearance + 0.5 * whole.blade_height * sin;
            let solid = circle(tank.shaft_diameter) * over
                + tank.blades as f64 * (tip - shaft) * whole.blade_height * tank.blade_thickness
                + tank.baffles as f64
                    * tank.baffle_width
                    * tank.baffle_thickness
                    * whole.liquid_height;
            let room = circle(tank.tank_diameter) * whole.liquid_height - solid;
            let volume = geometry.total_volume();
            assert!(
                (volume / room - 1.0).abs() < 0.005,
                "{what}: {volume} {room}"
            );
        }
    }
}

#[test]
fn a_pitched_turbine_that_cannot_stand_on_its_shaft_says_what_it_needs() {
    let refused = |settings: &[(&str, f64)]| {
        let mut tank = StirredTank::default();
        tank.set_whole(true);
        for &(name, value) in settings {
            tank.set(name, value).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        (create(dir.path(), &Geometry::StirredTank(tank)).unwrap_err()).to_string()
    };
    let said = refused(&[("blade-pitch", 10.0)]);
    assert!(said.contains("between 30 and 90 degrees"), "{said}");
    let said = refused(&[("blade-pitch", f64::NAN)]);
    assert!(said.contains("between 30 and 90 degrees"), "{said}");
    let said = refused(&[("blade-pitch", 45.0), ("shaft-diameter", 0.01)]);
    assert!(said.contains("0.0213 m wide"), "{said}");
    let said = refused(&[("blade-pitch", 45.0), ("clearance", 0.005)]);
    assert!(said.contains("inside the liquid"), "{said}");

    let mut tank = StirredTank::default();
    tank.set_pitched(true);
    assert!(!tank.is_pitched(), "a section has no pitch");
    assert!(tank.set("blade-pitch", 45.0).is_err());
    tank.set_whole(true);
    tank.set_pitched(true);
    tank.set_pitched(false);
    assert_eq!((tank.blades, tank.is_pitched()), (6, false));
}

#[test]
fn a_whole_stirred_tank_keeps_its_proportions_until_told_otherwise() {
    let mut tank = StirredTank::default();
    assert!(tank.set("clearance", 0.1).is_err(), "a section has none");
    for (name, value) in [
        ("whole", 1.0),
        ("clearance", 0.12),
        ("tank-diameter", 0.6),
        ("rotor-diameter", 0.2),
    ] {
        tank.set(name, value).unwrap();
    }
    let whole = tank.whole.unwrap();
    assert_eq!((whole.liquid_height, whole.clearance), (0.6, 0.12));
    assert!((whole.blade_height - 0.04).abs() < 1.0e-12);
    assert!((whole.disc_diameter - 0.15).abs() < 1.0e-12);
    tank.set("whole", 0.0).unwrap();
    assert_eq!(tank.cells, StirredTank::default().cells);

    let refused = |settings: &[(&str, f64)]| {
        let mut tank = StirredTank::default();
        tank.set_whole(true);
        for &(name, value) in settings {
            tank.set(name, value).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::StirredTank(tank))
            .unwrap_err()
            .to_string()
    };
    for name in [
        "liquid-height",
        "clearance",
        "disc-diameter",
        "disc-thickness",
        "blade-height",
        "blade-length",
    ] {
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY, 1.0e300] {
            assert!(!refused(&[(name, value)]).is_empty(), "{name} {value}");
        }
    }
    assert!(refused(&[("blades", 0.0)]).contains("two blades"));
    assert!(refused(&[("clearance", 0.005)]).contains("inside the liquid"));
    assert!(refused(&[("clearance", 0.295)]).contains("inside the liquid"));
    assert!(refused(&[("blade-length", 0.04)]).contains("shorter"));
    assert!(refused(&[("disc-diameter", 0.04)]).contains("the disc must end"));
    assert!(refused(&[("disc-diameter", 0.1)]).contains("the disc must end"));
    assert!(refused(&[("blade-height", 0.003)]).contains("twice as high"));
}

#[test]
fn a_stirred_tank_says_what_it_cannot_be() {
    let refused = |settings: &[(&str, f64)]| {
        let mut tank = StirredTank::default();
        for &(name, value) in settings {
            tank.set(name, value).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &Geometry::StirredTank(tank))
            .unwrap_err()
            .to_string()
    };
    for name in [
        "tank-diameter",
        "rotor-diameter",
        "shaft-diameter",
        "blade-thickness",
        "baffle-width",
        "baffle-thickness",
        "viscosity",
        "density",
        "y-plus",
    ] {
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY, 1.0e300] {
            assert!(!refused(&[(name, value)]).is_empty(), "{name} {value}");
        }
    }
    for value in [0.0, f64::NAN, f64::INFINITY] {
        assert!(!refused(&[("rpm", value)]).is_empty(), "rpm {value}");
    }
    assert!(refused(&[("blades", 1.0)]).contains("two at least"));
    assert!(refused(&[("blades", 25.0)]).contains("blades"));
    assert!(refused(&[("blade-angle", f64::NAN)]).contains("angle"));
    assert!(refused(&[("blade-angle", 0.0)]).contains("same angle"));
    assert!(refused(&[("shaft-diameter", 0.095)]).contains("shaft"));
    assert!(refused(&[("blade-thickness", 0.02)]).contains("do not fit"));
    assert!(refused(&[("baffle-width", 0.099)]).contains("some room"));
    assert!(refused(&[("rotor-diameter", 0.31)]).contains("some room"));
    assert!(refused(&[("y-plus", 5.0)]).contains("30 or more"));
    assert!(refused(&[("cells", 4.0)]).contains("cells"));
    let mut tank = StirredTank::default();
    assert!(tank.set("blades", 2.5).is_err());
    assert!(tank.set("height", 1.0).is_err());
}

#[test]
fn a_bank_followed_in_time_has_whole_tubes_and_no_plane_of_symmetry() {
    for (arrangement, pitches) in [
        (TubeArrangement::InLine, (2.0, 2.0)),
        (TubeArrangement::Staggered, (2.0, 2.0)),
        (TubeArrangement::Staggered, (2.17, 0.625)),
    ] {
        let mut bank = TubeBank::new(arrangement);
        let d = bank.diameter;
        bank.transverse_pitch = pitches.0 * d;
        bank.longitudinal_pitch = pitches.1 * d;
        bank.cells_around = 64;
        assert_eq!(bank.duration(), None);
        bank.set("unsteady", 1.0).unwrap();
        // 100 times what the flow takes to go by a tube.
        let duration = bank.duration().unwrap();
        assert!((duration * bank.greatest_speed() / d / 100.0 - 1.0).abs() < 1.0e-12);
        let dir = tempfile::tempdir().unwrap();
        let made = create(dir.path(), &Geometry::TubeBank(bank.clone())).unwrap();
        assert_eq!(made.application, "pimpleFoam");
        // Opening it joins the periodic sides, which refuses them if their faces do not match.
        let mesh = vortia_solvers::Case::open(dir.path())
            .unwrap()
            .mesh()
            .unwrap()
            .0;
        let geometry = MeshGeometry::compute(&mesh);
        assert!(geometry.cell_volumes.iter().all(|&v| v > 0.0));
        let row =
            bank.longitudinal_pitch * bank.transverse_pitch - std::f64::consts::PI * d * d / 4.0;
        let volume: f64 = geometry.cell_volumes.iter().sum();
        let depth = 0.5 * bank.transverse_pitch;
        assert!(
            (volume / (2.0 * row * depth) - 1.0).abs() < 3.0e-3,
            "{pitches:?}: {volume}"
        );
        for name in ["top", "bottom", "upstream", "downstream"] {
            assert_eq!(
                mesh.patch(name).unwrap().kind,
                vortia_mesh::PatchKind::Cyclic,
                "{name}"
            );
        }
        // It starts across the bank one way in a row and the other in the next.
        let start = vortia_fields::VectorField::read(dir.path().join("0/U")).unwrap();
        let start = start.internal.expand(mesh.n_cells()).unwrap();
        for (u, centre) in start.iter().zip(&geometry.cell_centres) {
            // The line between two staggered rows leans.
            let from = (centre.x / bank.longitudinal_pitch - 1.0).abs();
            if arrangement == TubeArrangement::InLine && from > 1.0e-6 {
                assert_eq!(u.y > 0.0, centre.x < bank.longitudinal_pitch, "{centre:?}");
            }
        }
        let across: f64 = start.iter().map(|u| u.y).sum();
        assert!(across.abs() < 1.0e-9 && start.iter().any(|u| u.y > 0.0));
        let around = mesh.patch("tubes").unwrap();
        assert!(around.size >= 4 * 64, "{}", around.size);
        let control = std::fs::read_to_string(dir.path().join("system/controlDict")).unwrap();
        for word in ["fieldAverage", "forceCoeffs", "adjustTimeStep"] {
            assert!(control.contains(word), "{word}: {control}");
        }
    }
}

/// The surface of a duct along x, 0.4 m long and 0.05 m on each side, with no parts.
fn square_duct() -> vortia_mesh::stl::Stl {
    let corner = |i: u32| {
        let at = |bit: u32, far: f64| if i & bit == 0 { 0.0 } else { far };
        [at(1, 0.4), at(2, 0.05), at(4, 0.05)]
    };
    let sides = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    vortia_mesh::stl::Stl {
        vertices: (0..8).map(corner).collect(),
        triangles: sides
            .iter()
            .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
            .collect(),
        ..Default::default()
    }
}

#[test]
fn a_part_with_no_names_is_cut_into_faces_that_can_be_inlets_and_outlets() {
    let mut duct = Inside::new(square_duct());
    assert_eq!(duct.surface.parts.len(), 6);
    assert!(duct.pieces.iter().all(|p| *p == Piece::Wall));
    let told = duct.openings().unwrap_err().to_string();
    assert!(told.contains("at least one inlet and one outlet"), "{told}");

    // The widest faces come first, so the ends are the last two.
    duct.set_piece("face-5", "inlet").unwrap();
    duct.set_piece("face-6", "outlet").unwrap();
    duct.set("face-5.speed", 0.02).unwrap();
    let openings = duct.openings().unwrap();
    assert_eq!(openings.len(), 2);
    for o in &openings {
        assert!((o.area - 2.5e-3).abs() < 1.0e-12, "{o:?}");
        assert!((o.hydraulic_diameter - 0.05).abs() < 1.0e-12, "{o:?}");
        assert!((o.reynolds - 1000.0).abs() < 1.0e-6, "{o:?}");
        assert!(o.normal[0].abs() > 0.999, "{o:?}");
    }
    assert!(openings[0].normal[0] * openings[1].normal[0] < 0.0);
    assert!(duct.is_laminar().unwrap() && !duct.has_heat());

    // A wall that heats, and settings that are not there.
    duct.set("face-1.heat-flux", 500.0).unwrap();
    assert!(duct.has_heat());
    assert_eq!(duct.mixed_temperature().unwrap(), None);
    for (name, value) in [
        ("face-9.speed", 1.0),
        ("face-6.speed", 1.0),
        ("face-1.speed", 1.0),
        ("face-5.heat-flux", 1.0),
        ("colour", 1.0),
    ] {
        assert!(duct.set(name, value).is_err(), "{name}");
    }
    assert!(duct.set_piece("face-1", "door").is_err());
    for wrong in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut duct = duct.clone();
        duct.set("face-5.speed", wrong).unwrap();
        assert!(duct.openings().is_err(), "{wrong}");
    }
}

#[test]
fn the_inside_of_a_part_becomes_a_case_the_solver_opens() {
    let mut duct = Inside::new(square_duct());
    duct.set_piece("face-5", "inlet").unwrap();
    duct.set_piece("face-6", "outlet").unwrap();
    duct.set_piece("face-4", "symmetry").unwrap();
    duct.set("face-5.speed", 0.5).unwrap();
    duct.set("face-1.temperature", 320.0).unwrap();
    duct.set("cell", 0.005).unwrap();
    assert!(!duct.is_laminar().unwrap());
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Inside(duct)).unwrap();
    let mesh = vortia_solvers::Case::open(dir.path())
        .unwrap()
        .mesh()
        .unwrap()
        .0;
    let geometry = MeshGeometry::compute(&mesh);
    assert!(geometry.cell_volumes.iter().all(|&v| v > 0.0));
    let volume: f64 = geometry.cell_volumes.iter().sum();
    assert!((volume / 1.0e-3 - 1.0).abs() < 1.0e-6, "{volume}");
    let area = |name: &str| -> f64 {
        let patch = mesh.patch(name).unwrap();
        (patch.start..patch.start + patch.size)
            .map(|f| geometry.face_areas[f].norm())
            .sum()
    };
    assert!((area("face-5") - 2.5e-3).abs() < 1.0e-9);
    assert!((area("face-1") - 0.02).abs() < 1.0e-9);
    // The cells at the walls are thin, and the ones at the openings follow them.
    let wall = mesh.patch("face-1").unwrap();
    let thin = (wall.start..wall.start + wall.size)
        .map(|f| {
            (geometry.face_centres[f] - geometry.cell_centres[mesh.owner()[f]])
                .dot(geometry.face_areas[f])
                / geometry.face_areas[f].norm()
        })
        .fold(0.0, f64::max);
    assert!(thin < 1.0e-4, "{thin}");
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    assert!(read("0/U").contains("symmetryPlane"));
    assert!(read("0/T").contains("320"));
    assert!(read("0/omega").contains("face-5"));
}

/// The model Fluent's tutorial uses: ε in the place of ω, the same eddies, and wall functions.
#[test]
fn the_inside_of_a_part_runs_with_the_realizable_model() {
    let mut duct = Inside::new(square_duct());
    duct.set_piece("face-5", "inlet").unwrap();
    duct.set_piece("face-6", "outlet").unwrap();
    duct.set("face-5.speed", 1.0).unwrap();
    duct.set("cell", 0.0125).unwrap();
    assert_eq!(duct.y_plus, 1.0);
    duct.set("realizable-k-epsilon", 1.0).unwrap();
    assert_eq!(
        (duct.model, duct.y_plus),
        (EddyModel::RealizableKEpsilon, 40.0)
    );
    let mut fine = duct.clone();
    fine.set("y-plus", 1.0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let refused = create(dir.path(), &Geometry::Inside(fine)).unwrap_err();
    assert!(refused.to_string().contains("wall functions"), "{refused}");

    create(dir.path(), &Geometry::Inside(duct.clone())).unwrap();
    let path = |name: &str| dir.path().join(name);
    assert!(path("0/epsilon").is_file() && !path("0/omega").exists());
    let control = std::fs::read_to_string(path("system/controlDict")).unwrap();
    std::fs::write(
        path("system/controlDict"),
        control.replace("5000;", "60;").replace("1000;", "60;"),
    )
    .unwrap();
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    let steps = vortia_solvers::simple::run(&case, |_| {}).unwrap();
    let first = |step: usize| {
        steps[step]
            .solves
            .iter()
            .map(|s| s.1.initial_residual)
            .fold(0.0, f64::max)
    };
    assert!(first(59) < 0.1 * first(0), "{}", first(59));

    // Back to k-ω SST, the mesh reaches the wall again.
    duct.set("realizable-k-epsilon", 0.0).unwrap();
    assert_eq!((duct.model, duct.y_plus), (EddyModel::KOmegaSst, 1.0));
}

/// The numbers Ansys gives for its first tutorial: a Reynolds number of 50 800 in the main pipe
/// and streams that mix to 296.3 K.
#[test]
fn the_mixing_elbow_is_the_one_of_the_tutorial() {
    let elbow = Inside::elbow(&vortia_mesh::elbow::MixingElbow::default()).unwrap();
    let openings = elbow.openings().unwrap();
    let of = |name: &str| openings.iter().find(|o| o.name == name).unwrap();
    assert!((of("cold-inlet").reynolds / 50_800.0 - 1.0).abs() < 0.01);
    assert!((of("hot-inlet").reynolds / 38_100.0 - 1.0).abs() < 0.01);
    // One part of the flow in four comes from the pipe a quarter as wide, three times as fast.
    assert!((of("outlet").speed / 0.475 - 1.0).abs() < 0.01);
    let mixed = elbow.mixed_temperature().unwrap().unwrap();
    assert!((mixed - 296.31).abs() < 0.02, "{mixed}");
    assert!(elbow.has_heat() && !elbow.is_laminar().unwrap());
}

#[test]
fn a_flow_that_no_longer_moves_at_its_openings_ends_its_run() {
    let dir = tempfile::tempdir().unwrap();
    let case = dir.path().join("duct");
    let mut duct = Inside::new(square_duct());
    duct.set_piece("face-5", "inlet").unwrap();
    duct.set_piece("face-6", "outlet").unwrap();
    for (name, value) in [("face-5.speed", 0.02), ("cell", 0.0125), ("layers", 0.0)] {
        duct.set(name, value).unwrap();
    }
    crate::create(&case, &Geometry::Inside(duct)).unwrap();
    let file = case.join("system/fvSolution");
    let asked = std::fs::read_to_string(&file).unwrap();
    // No residual is ever that small: only the openings can end it.
    for tolerance in ["1e-05;", "1e-06;"] {
        assert!(asked.contains(tolerance));
    }
    let never = asked
        .replace("1e-05;", "1e-30;")
        .replace("1e-06;", "1e-30;");
    std::fs::write(&file, &never).unwrap();
    let run = |case: &std::path::Path| {
        let mut said = String::new();
        let case = vortia_solvers::Case::open(case).unwrap();
        let steps = vortia_solvers::simple::run(&case, |line| said.push_str(line)).unwrap();
        (steps.len(), said)
    };
    let (steps, said) = run(&case);
    assert!(said.contains(&format!("solution settled in {steps} iterations")));
    assert!((200..2000).contains(&steps), "{steps}");
    assert!(case.join(steps.to_string()).join("U").is_file());

    std::fs::write(&file, never.replace("change 0.001", "change 2")).unwrap();
    let case = vortia_solvers::Case::open(&case).unwrap();
    let refused = vortia_solvers::simple::run(&case, |_| {}).unwrap_err();
    assert!(refused.to_string().contains("'change'"), "{refused}");
}

#[test]
fn the_space_inside_a_solid_is_taken_with_its_openings_as_outlets() {
    // A block of 200 x 100 x 80 mm with a square bore of 50 mm and a slot of 10 x 50 mm along it.
    let mut block = Stl::parse(include_bytes!("../tests/data/block.stl")).unwrap();
    block.scale(0.001).unwrap();
    for (number, area) in [(1, 2.5e-3), (2, 5.0e-4)] {
        let (mut part, passages) = Inside::of_solid(&block, number, PIECE_EDGE).unwrap();
        let [(bore, 2), (slot, 2)] = passages.found[..] else {
            panic!("{passages:?}");
        };
        assert!((bore - 5.0e-4).abs() < 1.0e-12 && (slot - 1.0e-4).abs() < 1.0e-12);
        assert_eq!(passages.not_flat, 0);
        assert_eq!(part.surface.parts.len(), 6);
        assert!(part.pieces[..2].iter().all(|p| matches!(p, Piece::Outlet)));
        assert!(part.openings().is_err());
        part.set_piece("opening-1", "inlet").unwrap();
        let openings = part.openings().unwrap();
        assert_eq!(openings.len(), 2);
        assert!(openings.iter().all(|o| (o.area - area).abs() < 1.0e-12));
    }
    let refused = |solid: &Stl, passage| {
        Inside::of_solid(solid, passage, PIECE_EDGE)
            .unwrap_err()
            .to_string()
    };
    for passage in [0, 3] {
        assert!(refused(&block, passage).contains("it has 2"));
    }
    // The space itself is a solid with nothing inside.
    let space = Inside::of_solid(&block, 1, PIECE_EDGE).unwrap().0.surface;
    assert!(refused(&space, 1).contains("no space in the part"));
    block.triangles.pop();
    assert!(refused(&block, 1).contains("repair it first"));
}

fn coarse_transonic(model: GasModel) -> TransonicAirfoil {
    TransonicAirfoil {
        foil: Airfoil {
            cells_chord: 24,
            cells_normal: 24,
            cells_wake: 10,
            ..TransonicAirfoil::default().foil
        },
        model,
        ..TransonicAirfoil::default()
    }
}

#[test]
fn a_compressible_airfoil_has_the_stream_it_was_asked_for() {
    // VMFL017 of Fluent's verification manual: at its viscosity, its pressure gives its Reynolds
    // number.
    let ansys = TransonicAirfoil {
        viscosity: Some(1.983e-5),
        ..TransonicAirfoil::default()
    };
    let s = ansys.stream().unwrap();
    assert!((s.pressure / 43_765.0 - 1.0).abs() < 0.01, "{s:?}");
    assert!((s.speed / 253.4 - 1.0).abs() < 0.001, "{s:?}");
    // Air at one atmosphere and 300 K, by Sutherland's law: 1.846e-5 Pa s.
    let open = TransonicAirfoil {
        reynolds: None,
        ..TransonicAirfoil::default()
    };
    let s = open.stream().unwrap();
    assert!((s.viscosity / 1.846e-5 - 1.0).abs() < 0.005, "{s:?}");
    assert!((s.density / 1.1766 - 1.0).abs() < 0.001, "{s:?}");
}

#[test]
fn the_first_cell_of_an_airfoil_has_its_centre_where_its_y_plus_asks() {
    let coarse = Airfoil {
        cells_chord: 60,
        cells_normal: 32,
        cells_wake: 20,
        yplus: 30.0,
        ..Airfoil::default()
    };
    for (case, yplus, reynolds) in [
        (
            Geometry::TransonicAirfoil(coarse_transonic(GasModel::KOmegaSst)),
            1.0,
            6.5e6_f64,
        ),
        (Geometry::Airfoil(coarse), 30.0, 6.0e6),
    ] {
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), &case).unwrap();
        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        let geo = MeshGeometry::compute(&mesh);
        let wall = mesh.patch("airfoil").unwrap();
        // The y+ of a flat plate at that Reynolds number, whose friction is Schlichting's.
        let cf = (2.0 * reynolds.log10() - 0.65).powf(-2.3);
        let asked = yplus / (reynolds * (0.5 * cf).sqrt());
        let mut heights: Vec<f64> = wall
            .faces()
            .map(|f| {
                let n = geo.face_areas[f] / geo.face_areas[f].norm();
                (geo.face_centres[f] - geo.cell_centres[mesh.owner()[f]]).dot(n)
            })
            .collect();
        heights.sort_by(f64::total_cmp);
        let middle = heights[heights.len() / 2];
        assert!((middle / asked - 1.0).abs() < 0.1, "{middle:e} {asked:e}");
    }
}

#[test]
fn a_compressible_airfoil_is_meshed_and_runs_with_every_model() {
    for (model, fields) in [
        (GasModel::Inviscid, &[][..]),
        (GasModel::SpalartAllmaras, &["nuTilda", "nut", "alphat"][..]),
        (GasModel::KOmegaSst, &["k", "omega", "nut", "alphat"][..]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let case = Geometry::TransonicAirfoil(coarse_transonic(model));
        let made = create(dir.path(), &case).unwrap();
        assert_eq!(made.application, "vortiaCentralFoam");
        assert_eq!(made.cells, 2 * 34 * 24);
        end_at(dir.path(), 5);
        let case = vortia_solvers::Case::open(dir.path()).unwrap();
        vortia_solvers::run(&case, |_| {}).unwrap();
        for field in ["U", "p", "T", "rho"].iter().chain(fields) {
            assert!(
                dir.path().join("5").join(field).is_file(),
                "{model:?} {field}"
            );
        }
    }
}

#[test]
fn what_cannot_be_a_compressible_airfoil_is_refused() {
    let mut a = coarse_transonic(GasModel::KOmegaSst);
    for (name, value) in [("speed", 3.0), ("model", 7.0), ("nothing", 1.0)] {
        let said = a.set(name, value).unwrap_err().to_string();
        assert!(
            said.contains("a compressible airfoil") || name == "model",
            "{said}"
        );
    }
    a.set("pressure", 5.0e4).unwrap();
    assert_eq!((a.reynolds, a.pressure), (None, 5.0e4));
    for (name, value) in [
        ("mach", 0.0),
        ("temperature", -1.0),
        ("pressure", f64::NAN),
        ("reynolds", -5.0),
        ("viscosity", 0.0),
        ("viscosity-ratio", 0.0),
        ("intensity", 0.0),
        ("iterations", 0.0),
        ("yplus", 0.0),
        ("alpha", 200.0),
    ] {
        let mut bad = coarse_transonic(GasModel::KOmegaSst);
        bad.set(name, value).unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(
            create(dir.path(), &Geometry::TransonicAirfoil(bad)).is_err(),
            "{name}"
        );
    }
}

#[test]
fn an_incompressible_airfoil_with_a_distant_far_field_ties_its_wide_cells_to_the_thin_ones() {
    let schemes = |far: f64| {
        let dir = tempfile::tempdir().unwrap();
        let foil = Airfoil {
            far,
            ..Airfoil::default()
        };
        create(dir.path(), &Geometry::Airfoil(foil)).unwrap();
        std::fs::read_to_string(dir.path().join("system/fvSchemes")).unwrap()
    };
    assert_eq!(schemes(51.0).matches("reverseLinear").count(), 3);
    assert_eq!(schemes(50.0).matches("reverseLinear").count(), 0);
}

/// Opens a case and gives its mesh, once every check of it passes, and its cells that turn.
fn turning_mesh(case: &Impeller, what: &str) -> (tempfile::TempDir, PolyMesh, HashSet<usize>) {
    let dir = tempfile::tempdir().unwrap();
    create(dir.path(), &Geometry::Impeller(case.clone())).unwrap_or_else(|e| panic!("{what}: {e}"));
    let mesh = PolyMesh::read_case(dir.path()).unwrap();
    let geometry = MeshGeometry::compute(&mesh);
    assert!(geometry.cell_volumes.iter().all(|&v| v > 0.0), "{what}");
    let bad = check(&mesh, &geometry).unsolvable();
    assert!(bad.is_empty(), "{what}: {bad:?}");
    let turning = turning_cells(dir.path());
    (dir, mesh, turning)
}

#[test]
fn a_wheel_is_the_room_between_its_blades_and_turns_up_to_its_casing() {
    let pump = Impeller {
        cells: 60,
        ..Impeller::default()
    };
    let with = |settings: &[(&str, f64)]| {
        let mut wheel = pump.clone();
        for &(name, value) in settings {
            wheel.set(name, value).unwrap();
        }
        wheel
    };
    for (what, wheel) in [
        ("a section", with(&[])),
        ("to the right", with(&[("rpm", -725.0), ("casing", 1.0)])),
        (
            "straight blades",
            with(&[("inlet-angle", 90.0), ("outlet-angle", 90.0)]),
        ),
        (
            "a blower",
            with(&[
                ("inlet-diameter", 0.113),
                ("outlet-diameter", 0.14),
                ("inlet-height", 0.05),
                ("outlet-height", 0.05),
                ("blades", 32.0),
                ("blade-thickness", 0.001),
                ("inlet-angle", 60.0),
                ("outlet-angle", 120.0),
                ("casing", 1.0),
            ]),
        ),
        (
            "whole",
            with(&[("whole", 1.0), ("cells", 40.0), ("y-plus", 100.0)]),
        ),
    ] {
        let (_dir, mesh, turning) = turning_mesh(&wheel, what);
        let cells = |patch: &str| {
            let patch = mesh.patch(patch).unwrap();
            mesh.owner()[patch.start..patch.start + patch.size].to_vec()
        };
        let sides: Vec<_> = if wheel.whole { vec![] } else { cells("rotor") };
        assert!(sides.iter().all(|c| turning.contains(c)), "{what}");
        assert!(cells("inlet").iter().all(|c| turning.contains(c)), "{what}");
        assert!(
            !cells("outlet").iter().any(|c| turning.contains(c)),
            "{what}"
        );
        if wheel.casing.is_some() {
            assert!(
                !cells("casing").iter().any(|c| turning.contains(c)),
                "{what}"
            );
        }
        assert!(turning.len() < mesh.n_cells(), "{what}");
    }

    // What is between the discs, inside the wheel: all but the blades.
    let (_dir, mesh, turning) = turning_mesh(&pump, "the room");
    let volumes = MeshGeometry::compute(&mesh).cell_volumes;
    let (edge, entry) = (1.05 * 0.095, 0.5 * 0.0385);
    let height = |r: f64| 0.0138 + (0.0058 - 0.0138) * ((r - 0.0385) / 0.0565).clamp(0.0, 1.0);
    let rings = 2000;
    let dr = (edge - entry) / f64::from(rings);
    let taken = |r: f64| {
        // An arc whose r cos b is linear in r2, 3 mm thick.
        let [a, b] = [(0.0385, 19.7_f64), (0.095, 18.4_f64)].map(|(r, d)| r * d.to_radians().cos());
        let part = (r * r - 0.0385_f64.powi(2)) / (0.095_f64.powi(2) - 0.0385_f64.powi(2));
        let cosine = (a + part * (b - a)) / r;
        6.0 * 0.003 / (1.0 - cosine * cosine).sqrt()
    };
    let room: f64 = (0..rings)
        .map(|i| {
            let r = entry + (f64::from(i) + 0.5) * dr;
            let blades = if (0.0385..0.095).contains(&r) {
                taken(r)
            } else {
                0.0
            };
            (2.0 * std::f64::consts::PI * r - blades) * height(r) * dr
        })
        .sum();
    let held: f64 = turning.iter().map(|&c| volumes[c]).sum();
    assert!((held / room - 1.0).abs() < 0.01, "{held} {room}");
}

#[test]
fn a_casing_fits_the_flow_until_told_otherwise() {
    let mut wheel = Impeller::default();
    assert!(wheel.set("casing-end", 0.2).is_err(), "it has none");
    wheel.set("casing", 1.0).unwrap();
    let first = wheel.casing.unwrap();
    assert_eq!(first, wheel.fitting());
    wheel.set("flow", 2.0 * wheel.flow).unwrap();
    let more = wheel.casing.unwrap();
    assert!(
        more.height > first.height || more.end > first.end,
        "{first:?} {more:?}"
    );
    // Twice as large in everything but its speed.
    let mut large = Impeller::default();
    large.set("casing", 1.0).unwrap();
    for name in [
        "inlet-diameter",
        "outlet-diameter",
        "inlet-height",
        "outlet-height",
    ] {
        let value = match name {
            "inlet-diameter" => large.inlet_diameter,
            "outlet-diameter" => large.outlet_diameter,
            "inlet-height" => large.inlet_height,
            _ => large.outlet_height,
        };
        large.set(name, 2.0 * value).unwrap();
    }
    large.set("flow", 8.0 * large.flow).unwrap();
    let double = large.casing.unwrap();
    assert!(
        (double.end / first.end - 2.0).abs() < 2.0e-3,
        "{first:?} {double:?}"
    );
    assert!(
        (double.height / first.height - 2.0).abs() < 2.0e-3,
        "{first:?} {double:?}"
    );
    // One changed by hand stays.
    wheel.set("casing-end", 0.18).unwrap();
    wheel.set("flow", 1.0e-3).unwrap();
    assert_eq!(wheel.casing.unwrap().end, 0.18);
    assert_eq!(wheel.casing.unwrap().height, more.height);
    wheel.set("casing", 1.0).unwrap();
    assert_eq!(wheel.casing.unwrap().end, 0.18);
    wheel.set("casing", 0.0).unwrap();
    assert_eq!(wheel.casing, None);
}

#[test]
fn a_wheel_says_what_it_cannot_be() {
    let refused = |settings: &[(&str, f64)]| {
        let mut wheel = Impeller::default();
        for &(name, value) in settings {
            wheel.set(name, value).unwrap();
        }
        let dir = tempfile::tempdir().unwrap();
        match create(dir.path(), &Geometry::Impeller(wheel)) {
            Ok(_) => panic!("{settings:?} was taken"),
            Err(e) => e.to_string(),
        }
    };
    for name in [
        "inlet-diameter",
        "outlet-diameter",
        "inlet-height",
        "outlet-height",
        "blade-thickness",
        "inlet-angle",
        "outlet-angle",
        "flow",
        "viscosity",
        "density",
        "y-plus",
    ] {
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY, 1.0e300] {
            assert!(!refused(&[(name, value)]).is_empty(), "{name} {value}");
            assert!(
                !refused(&[("casing", 1.0), (name, value)]).is_empty(),
                "{name} {value} in a casing"
            );
        }
    }
    for name in ["casing-start", "casing-end", "casing-height", "duct-length"] {
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                !refused(&[("casing", 1.0), (name, value)]).is_empty(),
                "{name} {value}"
            );
        }
    }
    for value in [0.0, f64::NAN, f64::INFINITY] {
        assert!(!refused(&[("rpm", value)]).is_empty(), "rpm {value}");
    }
    assert!(refused(&[("inlet-pressure", f64::NAN)]).contains("pascals"));
    assert!(refused(&[("inlet-diameter", 0.185)]).contains("nine tenths"));
    assert!(refused(&[("blades", 1.0)]).contains("blades"));
    assert!(refused(&[("blades", 60.0)]).contains("too little room"));
    assert!(refused(&[("outlet-angle", 175.0)]).contains("172"));
    assert!(refused(&[("casing", 1.0), ("casing-start", 0.096)]).contains("some room"));
    assert!(refused(&[("casing", 1.0), ("casing-end", 0.11)]).contains("farther out"));
    assert!(refused(&[("casing", 1.0), ("casing-height", 0.005)]).contains("at least as high"));
    assert!(refused(&[("y-plus", 1.0), ("realizable-k-epsilon", 1.0)]).contains("30 or more"));
    assert!(refused(&[("cells", 4.0)]).contains("cells"));
    let mut wheel = Impeller::default();
    assert!(wheel.set("blades", 2.5).is_err());
    assert!(wheel.set("baffles", 4.0).is_err());
}

/// The case that solves one part of the turn: its sides must meet, one turned from the other, and
/// that part must be the whole one over the times it goes into it.
fn repeats(part: &Geometry, whole: &Geometry, times: usize, what: &str) {
    let made = |geometry: &Geometry| {
        let dir = tempfile::tempdir().unwrap();
        create(dir.path(), geometry).unwrap_or_else(|e| panic!("{what}: {e}"));
        let mesh = PolyMesh::read_case(dir.path()).unwrap();
        let sizes = MeshGeometry::compute(&mesh);
        assert!(sizes.cell_volumes.iter().all(|&v| v > 0.0), "{what}");
        let bad = check(&mesh, &sizes).unsolvable();
        assert!(bad.is_empty(), "{what}: {bad:?}");
        let turning = turning_cells(dir.path());
        assert!(!turning.is_empty() && turning.len() < mesh.n_cells());
        (dir, mesh, sizes)
    };
    let (dir, mesh, sizes) = made(part);
    for side in ["side1", "side2"] {
        let patch = mesh.patch(side).unwrap();
        assert_eq!(patch.kind, vortia_mesh::PatchKind::Cyclic, "{what}");
        assert!(patch.size > 0, "{what}");
    }
    assert_eq!(mesh.passages(&sizes).unwrap(), times, "{what}");
    let (_dir, all, all_sizes) = made(whole);
    assert_eq!(all.passages(&all_sizes).unwrap(), 1, "{what}");
    let ratio = times as f64 * sizes.total_volume() / all_sizes.total_volume();
    assert!((ratio - 1.0).abs() < 2.0e-3, "{what}: {ratio}");
    // Opening it joins the sides, which refuses them if their faces do not match.
    end_at(dir.path(), 3);
    let case = vortia_solvers::Case::open(dir.path()).unwrap();
    vortia_solvers::run(&case, |_| {}).unwrap_or_else(|e| panic!("{what}: {e}"));
}

#[test]
fn one_passage_of_a_wheel_stands_for_all_of_them() {
    for (what, settings) in [
        ("a section", vec![]),
        ("to the right", vec![("rpm", -725.0), ("blades", 5.0)]),
        (
            "straight blades",
            vec![("inlet-angle", 90.0), ("outlet-angle", 90.0)],
        ),
        (
            "a blower",
            vec![
                ("inlet-diameter", 0.113),
                ("outlet-diameter", 0.14),
                ("inlet-height", 0.05),
                ("outlet-height", 0.05),
                ("blades", 32.0),
                ("blade-thickness", 0.001),
                ("inlet-angle", 60.0),
                ("outlet-angle", 120.0),
            ],
        ),
        ("two blades", vec![("blades", 2.0)]),
        (
            "whole",
            vec![("whole", 1.0), ("cells", 40.0), ("y-plus", 100.0)],
        ),
    ] {
        let mut wheel = Impeller {
            cells: 60,
            ..Impeller::default()
        };
        for (name, value) in settings {
            wheel.set(name, value).unwrap();
        }
        let all = Geometry::Impeller(wheel.clone());
        wheel.set("passage", 1.0).unwrap();
        repeats(&Geometry::Impeller(wheel.clone()), &all, wheel.blades, what);
    }
    let mut housed = Impeller::default();
    housed.set("passage", 1.0).unwrap();
    housed.set("casing", 1.0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let said = create(dir.path(), &Geometry::Impeller(housed)).unwrap_err();
    assert!(said.to_string().contains("no two passages"), "{said}");
}

#[test]
fn the_part_of_a_tank_that_repeats_stands_for_all_of_it() {
    for (what, blades, baffles, times, whole) in [
        ("the usual one", 6, 4, 2, false),
        ("as many of each", 3, 3, 3, false),
        ("no baffles", 4, 0, 4, false),
        ("no blades", 0, 4, 4, false),
        ("in 3D", 6, 4, 2, true),
    ] {
        let mut tank = StirredTank {
            blades,
            baffles,
            cells: 60,
            viscosity: 1.0e-3,
            ..StirredTank::default()
        };
        if whole {
            tank.set("whole", 1.0).unwrap();
            tank.set("cells", 24.0).unwrap();
        }
        let all = Geometry::StirredTank(tank.clone());
        tank.set("passage", 1.0).unwrap();
        assert_eq!(tank.times(), times);
        repeats(&Geometry::StirredTank(tank), &all, times, what);
    }
    for (blades, baffles, told) in [(0, 0, "no part"), (5, 4, "do not repeat")] {
        let tank = StirredTank {
            blades,
            baffles,
            passage: true,
            ..StirredTank::default()
        };
        let dir = tempfile::tempdir().unwrap();
        let said = create(dir.path(), &Geometry::StirredTank(tank)).unwrap_err();
        assert!(said.to_string().contains(told), "{said}");
    }
}
