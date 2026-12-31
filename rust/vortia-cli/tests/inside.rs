//! The flow inside a part read from a file, the way a user makes it: `vortia new inside` on an STL
//! with no names, run by `vortia-solvers` and read by `vortia openings`, against the pressure drop
//! of a square duct (Shah, Journal of Fluids Engineering 100, 1978) and a balance of heat.

use std::path::Path;
use std::process::{Command, Output};

use vortia_post::Case;

/// A square duct along x, 0.2 m long and 0.05 m on each side, in millimetres.
fn write_duct(file: &Path) {
    let corner = |i: u32| {
        let at = |bit: u32, far: u32| if i & bit == 0 { 0 } else { far };
        format!("vertex {} {} {}\n", at(1, 200), at(2, 50), at(4, 50))
    };
    let sides: [[u32; 4]; 6] = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    let mut text = String::from("solid duct\n");
    for [a, b, c, d] in sides {
        for triangle in [[a, b, c], [a, c, d]] {
            text.push_str("facet normal 0 0 0\nouter loop\n");
            triangle.map(corner).iter().for_each(|v| text.push_str(v));
            text.push_str("endloop\nendfacet\n");
        }
    }
    text.push_str("endsolid duct\n");
    std::fs::write(file, text).expect("the surface is written");
}

fn vortia(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vortia"))
        .args(args)
        .env("VORTIA_LANG", "en")
        .output()
        .expect("vortia runs")
}

fn said(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_part_from_a_file_drops_the_pressure_and_takes_the_heat_it_should() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("duct.stl");
    write_duct(&file);
    let case = dir.path().join("case");
    let (file, folder) = (file.to_string_lossy(), case.to_string_lossy());

    // With nothing said of its pieces, it lists them and writes no case.
    let asked = vortia(&["new", "inside", &folder, &file, "scale=0.001"]);
    assert!(!asked.status.success() && !case.exists());
    let list = said(&asked.stdout);
    assert!(list.contains("face-6: 2.5000e-3 m2"), "{list}");
    assert!(said(&asked.stderr).contains("one inlet and one outlet"));

    // Faces 1 to 4 are the sides, in some order; one of them heats the water.
    let made = vortia(&[
        "new",
        "inside",
        &folder,
        &file,
        "scale=0.001",
        "face-5=inlet",
        "face-6=outlet",
        "face-5.speed=0.02",
        "face-1.heat-flux=500",
        "cell=0.004",
    ]);
    assert!(made.status.success(), "{}", said(&made.stderr));
    assert!(said(&made.stdout).contains("Reynolds number 1.000e3"));

    let solver = vortia_solvers::Case::open(&case).expect("the solver opens it");
    let mut settled = false;
    vortia_solvers::run(&solver, |line| {
        settled |= line.contains("solution converged");
    })
    .expect("the run finishes");
    assert!(settled, "it did not settle");

    let read = Case::open(&case).expect("the results open");
    let time = read.latest_time().expect("a time was written");
    let report = read.openings(&time).expect("it has openings");
    let [inlet, outlet] = report.openings.as_slice() else {
        panic!("{:?}", report.openings);
    };
    assert!((inlet.flux + 5.0e-5).abs() < 1.0e-9, "{inlet:?}");
    assert!((outlet.speed - 0.02).abs() < 1.0e-5, "{outlet:?}");
    assert!(report.imbalance.abs() < 0.01, "{}", report.imbalance);

    // The drop of a duct that starts with a flat profile: x⁺ = L/(D Re).
    let x: f64 = 0.2 / (0.05 * 1000.0);
    let start = 3.44 / x.sqrt();
    let friction = (start + (1.43 / (4.0 * x) + 14.227 - start) / (1.0 + 2.9e-4 / (x * x))) / 1.0e3;
    let drop = 4.0 * friction * 0.2 / 0.05 * 0.5 * 0.02 * 0.02;
    let found = inlet.pressure - outlet.pressure;
    assert!((found / drop - 1.0).abs() < 0.04, "{found} against {drop}");

    // 500 W/m² on 0.01 m² warm 5e-5 m³/s of water by q A / (ρ cp Q).
    let warmed = |t: Option<vortia_post::OpeningTemperature>| t.expect("a temperature").mean;
    let rise = warmed(outlet.temperature) - warmed(inlet.temperature);
    let due = 500.0 * 0.01 / (4.18e6 * 5.0e-5);
    assert!((rise / due - 1.0).abs() < 0.005, "{rise} against {due}");
    assert!(outlet.temperature.expect("a temperature").spread > 0.0);

    let table = dir.path().join("openings.csv");
    let told = vortia(&["openings", &folder, "-csv", &table.to_string_lossy()]);
    assert!(told.status.success(), "{}", said(&told.stderr));
    assert!(said(&told.stdout).contains("face-6\n    out: 5.0"));
    let rows = std::fs::read_to_string(&table).expect("the table");
    assert_eq!(rows.lines().count(), 3, "{rows}");
}

#[test]
fn an_elbow_is_made_and_a_wrong_one_is_refused() {
    let dir = tempfile::tempdir().expect("a folder");
    let case = dir.path().join("elbow");
    let folder = case.to_string_lossy();
    let refused = vortia(&[
        "new",
        "elbow",
        &folder,
        "diameter=0.05",
        "side-diameter=0.045",
    ]);
    assert!(!refused.status.success() && !case.exists());
    assert!(said(&refused.stderr).contains("the side pipe has to be thinner"));

    let made = vortia(&[
        "new",
        "elbow",
        &folder,
        "inlet-length=0.3",
        "cell=0.012",
        "layers=0",
    ]);
    assert!(made.status.success(), "{}", said(&made.stderr));
    let told = said(&made.stdout);
    assert!(
        told.contains("Once mixed, the streams are at 296.3"),
        "{told}"
    );
    assert!(told.contains("k-omega SST"), "{told}");
    let other = dir.path().join("realizable");
    let other_folder = other.to_string_lossy();
    let model = [
        "new",
        "elbow",
        &other_folder,
        "cell=0.012",
        "realizable-k-epsilon=1",
    ];
    let refused = vortia(&[&model[..], &["y-plus=1"]].concat());
    assert!(!refused.status.success() && !other.exists());
    assert!(said(&refused.stderr).contains("needs wall functions"));
    let made = vortia(&[&model[..], &["layers=0"]].concat());
    assert!(made.status.success(), "{}", said(&made.stderr));
    let told = said(&made.stdout);
    assert!(told.contains("realizable k-epsilon"), "{told}");
    // Not solved yet: there is nothing to read.
    let early = vortia(&["openings", &folder]);
    assert!(said(&early.stderr).contains("solve it first"));
}

#[test]
fn a_solid_part_gives_the_space_inside_it() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("block.stl");
    let block = include_bytes!("../../vortia-cases/tests/data/block.stl");
    std::fs::write(&file, block).expect("the part is written");
    let case = dir.path().join("case");
    let (file, folder) = (file.to_string_lossy(), case.to_string_lossy());
    let new = |more: &[&str]| {
        let made = vortia(&[&["new", "inside", &folder, &file, "scale=0.001"], more].concat());
        (
            made.status.success(),
            said(&made.stdout),
            said(&made.stderr),
        )
    };

    // Taken for the space, the block has no openings, and it says what may be wrong.
    let (made, _, problem) = new(&[]);
    assert!(!made && problem.contains("add solid=1"), "{problem}");
    let (made, list, _) = new(&["solid=1"]);
    assert!(!made && !case.exists());
    assert!(
        list.contains("passage 1: 5.0000e-4 m3, 2 openings, the one taken"),
        "{list}"
    );
    assert!(list.contains("passage 2: 1.0000e-4 m3"), "{list}");
    assert!(list.contains("opening-2: 2.5000e-3 m2"), "{list}");
    for (wrong, why) in [("passage=3", "it has 2"), ("passage=x", "whole number")] {
        let (made, _, problem) = new(&[wrong]);
        assert!(!made && problem.contains(why), "{problem}");
    }

    let (made, told, problem) = new(&["passage=2", "opening-1=inlet", "cell=0.004", "layers=0"]);
    assert!(made, "{problem}");
    assert!(told.contains("opening-1"), "{told}");
    let boundary = std::fs::read_to_string(case.join("constant/polyMesh/boundary")).unwrap();
    assert!(boundary.contains("opening-2") && boundary.contains("wall-4"));
}
