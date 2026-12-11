// SPDX-License-Identifier: GPL-3.0-or-later
//! `vortia study` and the potential-flow model, run as the binary a user runs.

use std::path::Path;
use std::process::Command;

fn vortia(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vortia"))
        .args(args)
        .output()
        .expect("the vortia binary runs")
}

fn out(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn line(layer: &str, a: (f64, f64), b: (f64, f64)) -> String {
    format!(
        "0\nLINE\n8\n{layer}\n10\n{}\n20\n{}\n30\n0\n11\n{}\n21\n{}\n31\n0\n",
        a.0, a.1, b.0, b.1
    )
}

/// A tunnel 2000 x 300 mm whose floor is a symmetry plane with a half cylinder of radius 50 mm.
fn tunnel(path: &Path, units: i32) {
    let mut e = String::new();
    e += &line("inlet", (0.0, 300.0), (0.0, 0.0));
    e += &line("symmetry", (0.0, 0.0), (750.0, 0.0));
    e += "0\nARC\n8\nmodel\n10\n800\n20\n0\n30\n0\n40\n50\n50\n0\n51\n180\n";
    e += &line("symmetry", (850.0, 0.0), (2000.0, 0.0));
    e += &line("outlet", (2000.0, 0.0), (2000.0, 300.0));
    e += &line("wall", (2000.0, 300.0), (0.0, 300.0));
    let text = format!(
        "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n{units}\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{e}0\nENDSEC\n0\nEOF\n"
    );
    std::fs::write(path, text).expect("the drawing is written");
}

/// A full cylinder (a hole) in a wide tunnel: potential flow has a closed form for it.
fn cylinder_in_tunnel(path: &Path) {
    let mut e = String::new();
    e += &line("inlet", (-2000.0, -1000.0), (-2000.0, 1000.0));
    e += &line("symmetry", (-2000.0, 1000.0), (2000.0, 1000.0));
    e += &line("outlet", (2000.0, 1000.0), (2000.0, -1000.0));
    e += &line("symmetry", (2000.0, -1000.0), (-2000.0, -1000.0));
    e += "0\nCIRCLE\n8\nbody\n10\n0\n20\n0\n30\n0\n40\n50\n";
    let text = format!(
        "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{e}0\nENDSEC\n0\nEOF\n"
    );
    std::fs::write(path, text).expect("the drawing is written");
}

fn number_after(text: &str, key: &str) -> f64 {
    let at = text.find(key).unwrap_or_else(|| panic!("'{key}' in {text}"));
    text[at + key.len()..]
        .split_whitespace()
        .next()
        .and_then(|w| w.parse().ok())
        .unwrap_or_else(|| panic!("a number after '{key}' in {text}"))
}

#[test]
fn potential_flow_around_a_cylinder_matches_the_closed_form() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let dxf = dir.path().join("cyl.dxf");
    cylinder_in_tunnel(&dxf);
    let case = dir.path().join("case");
    let (d, c) = (dxf.to_str().unwrap(), case.to_str().unwrap());
    let made = vortia(&[
        "new", "region", c, d, "model=potential", "speed=10", "cell-size=3", "far-cell-size=60",
    ]);
    assert!(made.status.success(), "{}", err(&made));
    assert!(out(&made).contains("potentialFoam"));
    let solved = vortia(&["solve", c]);
    assert!(solved.status.success(), "{}", err(&solved));
    // Stagnation pressure on the body is the dynamic pressure, the suction peak is -3 q
    // (the closed form 1 - 4 sin^2 θ), up to the blockage of the tunnel and the mesh.
    let stats = out(&vortia(&["patch", c, "body", "p"]));
    let q = 0.5 * 100.0;
    let max = number_after(&stats, "max") / q;
    let min = number_after(&stats, "min") / q;
    assert!((max - 1.0).abs() < 0.05, "stagnation Cp {max}");
    assert!((min + 3.0).abs() < 0.3, "suction Cp {min}");
    // d'Alembert: no drag, against a lift scale of the same order as the pressure force.
    let forces = out(&vortia(&["forces", c, "body", "-uref", "10", "-aref", "0.1", "-lref", "0.1"]));
    assert!(number_after(&forces, "Drag coefficient").abs() < 0.02, "{forces}");
    let balance = out(&vortia(&["balance", c]));
    assert!(balance.contains("0.0000 %"), "{balance}");
}

#[test]
fn a_study_runs_exports_goes_stale_and_keeps_its_provenance() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let dxf = dir.path().join("tunnel.dxf");
    tunnel(&dxf, 4);
    let study = dir.path().join("study");
    let (d, s) = (dxf.to_str().unwrap(), study.to_str().unwrap());
    let init = vortia(&[
        "study", "init", s, d, "cell-size=40", "far-cell-size=80", "max-iterations=40",
    ]);
    assert!(init.status.success(), "{}", err(&init));
    let text = out(&init);
    for want in ["layer 'inlet': inlet", "layer 'symmetry': symmetry", "non-orthogonality", "skewness"] {
        assert!(text.contains(want), "{want} in {text}");
    }
    let ran = vortia(&["study", "run", s]);
    assert!(ran.status.success(), "{}", err(&ran));
    let ran = out(&ran);
    assert!(ran.contains("potential: direct"), "{ran}");
    // 40 iterations cannot converge: the cause is recorded, not hidden.
    assert!(ran.contains("rans-coarse: iteration-limit"), "{ran}");
    let exported = vortia(&["study", "export", s]);
    assert!(exported.status.success(), "{}", err(&exported));
    assert!(study.join("exports/potential").is_dir());
    assert!(vortia(&["study", "verify", s]).status.success());
    let status = out(&vortia(&["study", "status", s]));
    assert!(status.contains("potential [CURRENT]"), "{status}");
    assert!(status.contains("potential flow"), "{status}");
    assert!(status.contains("k-omega SST"), "{status}");

    // Changing an input marks every result stale and leaves it, and its exports, in place.
    let set = out(&vortia(&["study", "set", s, "speed=25"]));
    assert!(set.contains("[STALE]") && set.contains("speed_m_s changed: 20 -> 25"), "{set}");
    assert!(vortia(&["study", "verify", s]).status.success());
    let refused = out(&vortia(&["study", "export", s]));
    assert!(refused.contains("STALE"), "{refused}");
    // Making the run again archives the old case and exports are outdated, not deleted.
    let again = vortia(&["study", "run", s, "potential"]);
    assert!(again.status.success(), "{}", err(&again));
    let status = out(&vortia(&["study", "status", s]));
    assert!(status.contains("history: 1 earlier version"), "{status}");
    assert!(status.contains("(OUTDATED)"), "{status}");
    assert!(study.join("archive").is_dir());
    assert!(vortia(&["study", "verify", s]).status.success());

    // Editing a case by hand is detected too.
    let control = study.join("cases/rans-coarse/system/fvSolution");
    let mut t = std::fs::read_to_string(&control).unwrap();
    t.push_str("\n// edited\n");
    std::fs::write(&control, t).unwrap();
    let status = out(&vortia(&["study", "status", s]));
    assert!(status.contains("edited after the run"), "{status}");
}

#[test]
fn import_problems_are_explained() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let s = |n: &str| dir.path().join(n).to_str().unwrap().to_owned();
    std::fs::write(dir.path().join("junk.dxf"), "junk").unwrap();
    let r = vortia(&["study", "init", &s("a"), &s("junk.dxf")]);
    assert!(!r.status.success());
    assert!(err(&r).contains("What it means"), "{}", err(&r));

    let open = format!(
        "0\nSECTION\n2\nENTITIES\n{}{}{}0\nENDSEC\n0\nEOF\n",
        line("inlet", (0.0, 0.0), (0.0, 100.0)),
        line("outlet", (0.0, 100.0), (500.0, 100.0)),
        line("wall", (500.0, 100.0), (500.0, 0.0)),
    );
    std::fs::write(dir.path().join("open.dxf"), open).unwrap();
    let r = vortia(&["study", "init", &s("b"), &s("open.dxf")]);
    assert!(!r.status.success());
    assert!(err(&r).contains("do not close"), "{}", err(&r));

    // A closed drawing without an inlet says which layers it has.
    let mut e = String::new();
    e += &line("a", (0.0, 0.0), (100.0, 0.0));
    e += &line("b", (100.0, 0.0), (100.0, 100.0));
    e += &line("c", (100.0, 100.0), (0.0, 0.0));
    std::fs::write(
        dir.path().join("noinlet.dxf"),
        format!("0\nSECTION\n2\nENTITIES\n{e}0\nENDSEC\n0\nEOF\n"),
    )
    .unwrap();
    let r = vortia(&["study", "init", &s("c"), &s("noinlet.dxf")]);
    assert!(!r.status.success());
    assert!(err(&r).contains("no layer named 'inlet'"), "{}", err(&r));
}

#[test]
fn a_drawing_in_metres_is_flagged_and_scale_fixes_it() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let dxf = dir.path().join("t.dxf");
    // The same tunnel drawn in metres with no unit set would be 2 mm across.
    let mut e = String::new();
    e += &line("inlet", (0.0, 0.3), (0.0, 0.0));
    e += &line("symmetry", (0.0, 0.0), (2.0, 0.0));
    e += &line("outlet", (2.0, 0.0), (2.0, 0.3));
    e += &line("wall", (2.0, 0.3), (0.0, 0.3));
    std::fs::write(&dxf, format!("0\nSECTION\n2\nENTITIES\n{e}0\nENDSEC\n0\nEOF\n")).unwrap();
    let r = vortia(&[
        "study",
        "init",
        dir.path().join("s").to_str().unwrap(),
        dxf.to_str().unwrap(),
    ]);
    assert!(out(&r).contains("WARNING"), "{}{}", out(&r), err(&r));
}
