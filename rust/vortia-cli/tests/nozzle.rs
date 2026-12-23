//! `vortia nozzle` on a nozzle drawn in a DXF, run as the binary a user runs.

use std::fmt::Write as _;
use std::path::Path;
use std::process::{Command, Output};

fn vortia(args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vortia"));
    for name in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
        command.env_remove(name);
    }
    command
        .env("VORTIA_LANG", "en")
        .args(args)
        .output()
        .expect("the vortia binary runs")
}

fn done(args: &[&str]) -> String {
    let out = vortia(args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// 20 mm at the inlet, 10 mm at the throat and 17 mm at the exit, in millimetres.
fn drawing(file: &Path) {
    let mut text = String::from("0\nSECTION\n2\nENTITIES\n");
    for (layer, a, b) in [
        ("inlet", (0.0, 0.0), (0.0, 20.0)),
        ("wall", (0.0, 20.0), (40.0, 10.0)),
        ("wall", (40.0, 10.0), (100.0, 17.0)),
        ("outlet", (100.0, 17.0), (100.0, 0.0)),
        ("axis", (100.0, 0.0), (0.0, 0.0)),
    ] {
        let _ = write!(
            text,
            "0\nLINE\n8\n{layer}\n10\n{}\n20\n{}\n11\n{}\n21\n{}\n",
            a.0, a.1, b.0, b.1
        );
    }
    text.push_str("0\nENDSEC\n0\nEOF\n");
    std::fs::write(file, text).expect("the drawing is written");
}

#[test]
fn a_drawn_nozzle_gives_its_report_in_one_folder() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let at = |name: &str| dir.path().join(name).to_str().expect("utf-8").to_owned();
    let (file, case, folder) = (at("nozzle.dxf"), at("case"), at("results"));
    drawing(Path::new(&file));
    done(&[
        "new",
        "region",
        &case,
        &file,
        "total-pressure=1000000",
        "total-temperature=300",
        "back-pressure=20000",
        "cell-size=2.5",
        "iterations=300",
    ]);
    done(&["solve", &case]);
    let first = done(&["nozzle", &case, &folder, "ambient=20000"]);
    assert!(
        first.contains("Mass flow") && first.contains("Thrust"),
        "{first}"
    );

    let read = |name: &str| {
        std::fs::read_to_string(Path::new(&folder).join(name))
            .unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let record: serde_json::Value =
        serde_json::from_str(&read("nozzle.json")).expect("the record is JSON");
    let flow = record["payload"]["metrics"]["massFlow"]
        .as_f64()
        .expect("a mass flow");
    let ideal = record["payload"]["metrics"]["idealMassFlow"]
        .as_f64()
        .expect("a theory");
    // The choked flow of air through a throat of 10 mm: 0.7329 kg/s (0.040418 p0 A / sqrt(T0)).
    assert!((ideal / 0.7331 - 1.0).abs() < 0.01, "{ideal}");
    assert!((flow / ideal - 1.0).abs() < 0.12, "{flow} {ideal}");
    let page = read("index.html");
    for word in [
        "map-mach-nozzle.svg",
        "axis-theory.csv",
        "exit-mach.svg",
        "axis.csv",
    ] {
        assert!(Path::new(&folder).join(word).is_file(), "{word}");
    }
    // The page needs nothing else to be opened.
    assert!(
        !page.contains("http://") || !page.contains("src="),
        "{}",
        page.len()
    );

    // The case's own exit, as CFD-Post would write it, is no distance from the case.
    let mut chart = String::from("[Name]\nSeries 1\n\n[Data]\nTemperature [ K ],Y [ m ]\n");
    for row in read("exit.csv").lines().skip(1) {
        let cells: Vec<&str> = row.split(',').collect();
        let _ = writeln!(chart, "{},{}", cells[2], cells[0]);
    }
    let own = at("own <1>.csv");
    std::fs::write(&own, chart).expect("the chart is written");
    let again = done(&["nozzle", &case, &format!("reference={own}")]);
    assert!(again.contains("0.00 % off on average"), "{again}");
    let made = Path::new(&case).join("postProcessing/nozzle");
    let made = made
        .read_dir()
        .expect("the default folder")
        .next()
        .expect("one time")
        .expect("readable")
        .path();
    let page = std::fs::read_to_string(made.join("index.html")).expect("the page");
    assert!(page.contains("own &lt;1&gt;") && !page.contains("own <1>"));

    for (args, word) in [
        (vec!["nozzle"], "needs a case"),
        (vec!["nozzle", &case, "exit=far"], "exit needs a number"),
        (vec!["nozzle", &case, "colour=red"], "unknown option"),
        (vec!["nozzle", &case, "exit=5"], "along the wall"),
        (
            vec!["nozzle", &case, "reference=none.csv"],
            "could not read",
        ),
        (vec!["nozzle", &file], ""),
    ] {
        let out = vortia(&args);
        assert!(!out.status.success(), "{args:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(word), "{args:?}: {said}");
    }
}
