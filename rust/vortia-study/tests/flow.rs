// SPDX-License-Identifier: MIT OR Apache-2.0
//! The whole study path on a small synthetic wind tunnel.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::path::Path;
use vortia_study::{State, new, run, status};

fn tunnel(layer_inlet: &str) -> String {
    let lines = [
        (layer_inlet, (0.0, 0.0), (0.0, 300.0)),
        ("wall", (0.0, 300.0), (600.0, 300.0)),
        ("wall", (600.0, 300.0), (1000.0, 150.0)),
        ("wall", (1000.0, 150.0), (1800.0, 150.0)),
        ("outlet", (1800.0, 150.0), (1800.0, 0.0)),
        ("symmetry", (1800.0, 0.0), (0.0, 0.0)),
    ];
    let mut out = String::from("0\nSECTION\n2\nENTITIES\n");
    for (layer, a, b) in lines {
        out.push_str(&format!(
            "0\nLINE\n8\n{layer}\n10\n{}\n20\n{}\n30\n0\n11\n{}\n21\n{}\n31\n0\n",
            a.0, a.1, b.0, b.1
        ));
    }
    out.push_str("0\nENDSEC\n0\nEOF\n");
    out
}

fn manifest(dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("study.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_curved_wind_tunnel_converges_on_the_default_meshes() {
    let tmp = tempfile::tempdir().unwrap();
    let dxf = tmp.path().join("tunnel.dxf");
    std::fs::write(&dxf, include_bytes!("data/curved-tunnel.dxf")).unwrap();
    let dir = tmp.path().join("study");
    new(&dir, &dxf, &[]).unwrap();
    run(&dir, &mut |_| {}).unwrap();

    let record = manifest(&dir);
    let cases = record["payload"]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 3);
    for case in cases {
        assert_eq!(case["run"]["converged"], true, "{case}");
        let imbalance = case["verification"]["mass_balance_percent"]
            .as_f64()
            .unwrap();
        assert!(imbalance.abs() < 0.1, "{case}");
    }
}

#[test]
fn a_study_runs_both_models_exports_and_goes_stale_when_an_input_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let dxf = tmp.path().join("tunnel.dxf");
    std::fs::write(&dxf, tunnel("inlet")).unwrap();
    let dir = tmp.path().join("study");
    new(&dir, &dxf, &[("cell-size".to_string(), 40.0)]).unwrap();

    let first = run(&dir, &mut |_| {}).unwrap();
    assert!(first.archived.is_none());
    for f in [
        "summary.md",
        "comparison.csv",
        "potential.vtu",
        "rans.vtu",
        "rans-fine.vtu",
    ] {
        assert!(dir.join("results").join(f).is_file(), "missing {f}");
    }
    let m = manifest(&dir);
    let text = m.to_string();
    assert!(
        text.contains("potential") && text.contains("rans-fine"),
        "{text}"
    );
    assert!(matches!(status(&dir).unwrap().state, State::Current));
    let payload = &m["payload"];
    let cases = payload["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 3);
    for c in cases {
        let v = &c["verification"];
        assert!(
            v["mass_balance_percent"].as_f64().unwrap().abs() < 1e-3,
            "{c}"
        );
        assert!(
            c["model"].as_str().unwrap().len() > 10,
            "every case says what ran"
        );
        assert!(c["mesh"]["sha256"].as_str().unwrap().len() == 64);
    }
    assert!(cases[1]["model"].as_str().unwrap().contains("RANS"));
    assert!(cases[0]["model"].as_str().unwrap().contains("potential"));

    let csv = dir.join("results/comparison.csv");
    let original = std::fs::read(&csv).unwrap();
    std::fs::write(&csv, "edited").unwrap();
    let changed = status(&dir).unwrap();
    assert_eq!(changed.state, State::Modified);
    assert!(changed.reasons.iter().any(|r| r.contains("comparison.csv")));
    std::fs::remove_file(&csv).unwrap();
    assert_eq!(status(&dir).unwrap().state, State::Modified);
    std::fs::write(&csv, &original).unwrap();
    assert_eq!(status(&dir).unwrap().state, State::Current);

    // An input changes: the verdict flips, the old results stay.
    let settings = dir.join("study-settings.json");
    let edited = std::fs::read_to_string(&settings)
        .unwrap()
        .replace("20.0", "25.0");
    std::fs::write(&settings, edited).unwrap();
    assert!(matches!(status(&dir).unwrap().state, State::Stale));
    assert!(dir.join("results/summary.md").is_file());

    // Running again keeps the earlier run as history.
    let second = run(&dir, &mut |_| {}).unwrap();
    assert!(second.archived.is_some_and(|p| p.is_dir()));
    assert!(matches!(status(&dir).unwrap().state, State::Current));
}

#[test]
fn a_drawing_without_an_inlet_is_refused_with_the_layers_found() {
    let tmp = tempfile::tempdir().unwrap();
    let dxf = tmp.path().join("bad.dxf");
    std::fs::write(&dxf, tunnel("entrada")).unwrap();
    let err = new(&tmp.path().join("s"), &dxf, &[])
        .unwrap_err()
        .to_string();
    assert!(err.contains("inlet") && err.contains("entrada"), "{err}");
}

#[test]
fn checking_an_empty_directory_leaves_it_available_for_a_new_study() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(status(tmp.path()).is_err());
    assert!(run(tmp.path(), &mut |_| {}).is_err());
    assert!(std::fs::read_dir(tmp.path()).unwrap().next().is_none());
}

#[test]
fn an_incomplete_rerun_keeps_the_previous_record_and_solver_logs() {
    let tmp = tempfile::tempdir().unwrap();
    let dxf = tmp.path().join("tunnel.dxf");
    std::fs::write(&dxf, tunnel("inlet")).unwrap();
    let dir = tmp.path().join("study");
    new(&dir, &dxf, &[("cell-size".to_owned(), 40.0)]).unwrap();
    run(&dir, &mut |_| {}).unwrap();
    let previous = manifest(&dir);
    let settings = dir.join("study-settings.json");
    let export = dir.join("results/comparison.csv");
    let comparison = std::fs::read(&export).unwrap();
    let mut changed = false;
    let error = run(&dir, &mut |line| {
        if !changed && line.starts_with("== rans:") {
            let busy = status(&dir).unwrap_err();
            assert!(busy.0.contains("already in use"), "{busy}");
            let input = std::fs::read_to_string(&settings).unwrap();
            std::fs::write(&settings, input.replace("20.0", "25.0")).unwrap();
            changed = true;
        }
    })
    .unwrap_err();
    assert!(error.0.contains("inputs changed"), "{error}");
    assert_eq!(manifest(&dir), previous);
    assert_eq!(std::fs::read(&export).unwrap(), comparison);
    assert_eq!(status(&dir).unwrap().state, State::Stale);
    let attempt = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(".vortia-run-"))
        })
        .unwrap();
    assert!(attempt.join("cases/rans/log.vortia").is_file());
}

#[test]
fn a_conflicting_archive_leaves_the_previous_results_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    let dxf = tmp.path().join("tunnel.dxf");
    std::fs::write(&dxf, tunnel("inlet")).unwrap();
    let dir = tmp.path().join("study");
    new(&dir, &dxf, &[("cell-size".to_owned(), 40.0)]).unwrap();
    run(&dir, &mut |_| {}).unwrap();
    let old = manifest(&dir);
    let archive = dir.join("archive/001");
    std::fs::create_dir_all(&archive).unwrap();
    std::fs::write(archive.join("previous.log"), "keep this archive").unwrap();
    let settings = dir.join("study-settings.json");
    let contents = std::fs::read_to_string(&settings).unwrap();
    std::fs::write(&settings, contents.replace("20.0", "25.0")).unwrap();

    assert!(run(&dir, &mut |_| {}).is_err());
    assert_eq!(manifest(&dir), old);
    assert!(dir.join("cases/potential/log.vortia").is_file());
    assert!(dir.join("results/summary.md").is_file());
    assert_eq!(
        std::fs::read_to_string(archive.join("previous.log")).unwrap(),
        "keep this archive"
    );
}
