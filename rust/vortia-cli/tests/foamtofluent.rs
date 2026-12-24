// SPDX-License-Identifier: GPL-3.0-or-later
//! `vortia foamtofluent`, run as the binary a user runs, and read back by `fluenttofoam`.

use std::process::Command;

use vortia_core::{Aabb, Vec3};
use vortia_foamfile::RawPolyMesh;
use vortia_mesh::blocks;

fn vortia(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_vortia"))
        .args(args)
        .output()
        .expect("the vortia binary runs")
}

#[test]
fn a_case_goes_to_fluent_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let case = dir.path().join("case");
    let back = dir.path().join("back");
    let msh = dir.path().join("box.msh");
    let raw = blocks::structured_box_raw(
        Aabb {
            min: Vec3::new(0.0, 0.0, 0.0),
            max: Vec3::new(2.0, 1.0, 1.0),
        },
        [4, 2, 2],
    )
    .unwrap();
    raw.write_case(&case).unwrap();

    let (case_s, msh_s, back_s) = (
        case.to_str().unwrap(),
        msh.to_str().unwrap(),
        back.to_str().unwrap(),
    );
    let out = vortia(&[
        "foamtofluent",
        "-type",
        "xMin=velocity-inlet",
        msh_s,
        case_s,
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The five patches it had to guess are named; the one the person typed is not.
    let note = String::from_utf8_lossy(&out.stderr);
    assert!(note.contains("`xMax` as pressure-outlet"), "{note}");
    assert!(!note.contains("`xMin`"), "{note}");

    let out = vortia(&["fluenttofoam", msh_s, back_s]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let again = RawPolyMesh::read_case(&back).unwrap();
    assert_eq!(again.points, raw.points);
    assert_eq!(again.faces.len(), raw.faces.len());
    assert_eq!(again.patches.len(), raw.patches.len());
}

#[test]
fn a_bad_call_or_a_bad_type_fails_with_a_message() {
    let out = vortia(&["foamtofluent"]);
    assert_eq!(out.status.code(), Some(2));
    let out = vortia(&["foamtofluent", "-type", "noequals", "x.msh"]);
    assert_eq!(out.status.code(), Some(2));
    let out = vortia(&["foamtofluent", "x.msh", "/no/such/case"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!out.stderr.is_empty());
}

#[test]
fn fluent_hdf5_and_ascii_import_the_same_scaled_mesh() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-mesh/tests");
    let mut meshes = Vec::new();
    for file in ["hex.msh", "hex.cas.h5", "hex.MSH.H5"] {
        let source = if file == "hex.msh" {
            "fluent/hex.msh"
        } else {
            "cff/hex.cas.h5"
        };
        let input = dir.path().join(file);
        std::fs::copy(fixtures.join(source), &input).unwrap();
        let out = dir.path().join(format!("{file}-case"));
        let run = vortia(&[
            "fluenttofoam",
            "-scale",
            "2",
            input.to_str().unwrap(),
            out.to_str().unwrap(),
        ]);
        assert!(run.status.success(), "{run:?}");
        meshes.push(RawPolyMesh::read_case(&out).unwrap());
    }
    for m in &meshes[1..] {
        assert_eq!(m.points, meshes[0].points);
        assert_eq!(m.faces, meshes[0].faces);
        assert_eq!(m.owner, meshes[0].owner);
        assert_eq!(m.neighbour, meshes[0].neighbour);
        assert_eq!(m.patches.len(), 3);
    }
    let out = dir.path().join("invalid");
    for file in ["hex.dat.h5", "no-c0.cas.h5"] {
        let run = vortia(&[
            "fluenttofoam",
            fixtures.join("cff").join(file).to_str().unwrap(),
            out.to_str().unwrap(),
        ]);
        assert!(!run.status.success());
        assert!(!out.exists());
    }
}

#[test]
fn workbench_reports_missing_references_without_reading_fields() {
    let dir = tempfile::tempdir().unwrap();
    let index = dir.path().join("P.wbpj");
    let mut xml = String::from("<Storage>");
    for (i, name) in ["a.cas.h5", "a-012.dat.h5"].iter().enumerate() {
        xml.push_str(&format!(r#"<Object Name="/FileContainer/FileReference:F{i}"><member-data valType="String">{{"DisplayText": "{name}", "Location": "{name}"}}</member-data></Object>"#));
    }
    std::fs::write(&index, xml + "</Storage>").unwrap();
    let check = || vortia(&["workbench", index.to_str().unwrap()]);
    assert!(!check().status.success());
    std::fs::write(dir.path().join("a.cas.h5"), "").unwrap();
    assert_eq!(check().status.code(), Some(3));
    std::fs::write(dir.path().join("a-012.dat.h5"), "").unwrap();
    let run = check();
    assert!(run.status.success());
    assert!(String::from_utf8_lossy(&run.stdout).contains("Data candidate by name only"));
    let verify = vortia(&["workbench", "--verify-archive", index.to_str().unwrap()]);
    assert_eq!(verify.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&verify.stdout).contains("data_files=0"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn export_archived_scalar_without_display_rounding() {
    let dir = tempfile::tempdir().unwrap();
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-mesh/tests");
    let case = dir.path().join("hex.cas.h5");
    let data = dir.path().join("step.dat.h5");
    let output = dir.path().join("pressure.csv");
    std::fs::copy(fixtures.join("cff/hex.cas.h5"), &case).unwrap();
    std::fs::copy("tests/step.dat.h5", &data).unwrap();
    let run = |name| {
        vortia(&[
            "workbench",
            "--export-csv",
            case.to_str().unwrap(),
            data.to_str().unwrap(),
            name,
            output.to_str().unwrap(),
        ])
    };
    assert!(!run("SV_UNKNOWN").status.success());
    assert!(!output.exists());
    let saved = run("SV_P");
    assert!(saved.status.success(), "{saved:?}");
    assert!(!run("SV_P").status.success());
    assert_eq!(
        std::fs::read_to_string(output).unwrap(),
        "cell_id,SV_P\n1,1.0000000000000002\n"
    );
}

#[test]
fn archived_table_pairs_the_unit_cube_and_preserves_input() {
    let dir = tempfile::tempdir().unwrap();
    let case = dir.path().join("hex.cas.h5");
    let wrong = dir.path().join("other.cas.h5");
    let data = dir.path().join("step.dat.h5");
    let out = dir.path().join("all.csv");
    std::fs::copy("../vortia-mesh/tests/cff/hex.cas.h5", &case).unwrap();
    std::fs::copy(&case, &wrong).unwrap();
    std::fs::copy("tests/step.dat.h5", &data).unwrap();
    let run = |mesh: &std::path::Path| {
        vortia(&[
            "workbench",
            "--export-table",
            mesh.to_str().unwrap(),
            data.to_str().unwrap(),
            out.to_str().unwrap(),
        ])
    };
    assert!(!run(&wrong).status.success());
    assert!(!out.exists());
    let saved = run(&case);
    assert!(saved.status.success(), "{saved:?}");
    assert!(!run(&case).status.success());
    let csv = std::fs::read_to_string(out).unwrap();
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("archived_cell_id,x,y,z,SV_P"));
    let row = lines.next().unwrap();
    let mut fields = row.split(',');
    assert_eq!(fields.next(), Some("1"));
    for _ in 0..3 {
        assert!((fields.next().unwrap().parse::<f64>().unwrap() - 0.5).abs() < 1e-12);
    }
    assert_eq!(fields.next(), Some("1.0000000000000002"));
    assert!(fields.next().is_none() && lines.next().is_none());
    assert_eq!(
        std::fs::read(data).unwrap(),
        std::fs::read("tests/step.dat.h5").unwrap()
    );
}
