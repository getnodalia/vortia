//! `vortia convergence` as a user runs it.

use std::process::{Command, Output};

fn vortia(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vortia"))
        .arg("convergence")
        .args(args)
        .env("VORTIA_LANG", "en")
        .output()
        .expect("vortia runs")
}

fn said(args: &[&str]) -> String {
    let out = vortia(args);
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn three_meshes_get_the_index_and_more_get_a_fit() {
    // The values Vortia's own check of the index uses, out of order.
    let three = said(&["2=0.95", "1=0.97", "4=0.9"]);
    assert!(three.contains("order of convergence 1.32"), "{three}");
    assert!(three.contains("(1.72 %)"), "{three}");
    // The drag of the cylinder at Re = 20: benchmarks/cylinder-wake-re100.
    let six = said(&[
        "11.314=1.0673817",
        "8=1.0839812",
        "5.657=1.0944362",
        "4=1.0989413",
        "2.828=1.1058844",
        "2=1.1097902",
    ]);
    assert!(six.contains("order of convergence 0.99"), "{six}");
    assert!(six.contains("(1.13 %)"), "{six}");
    assert!(!six.contains("regularly"), "{six}");
    // The drag of its wake, which follows no order.
    let wake = said(&["8=3.1673", "5.657=3.1497", "4=3.1977", "2.828=3.1792"]);
    assert!(wake.contains("do not converge regularly"), "{wake}");
}

#[test]
fn what_is_not_a_series_of_meshes_is_refused_with_the_reason() {
    for (args, reason) in [
        (&["1=2", "2=3"][..], "three meshes or more"),
        (&["1=2", "2=3", "x"][..], "SIZE=VALUE"),
        (&["1=2", "2=3", "3=nan"][..], "SIZE=VALUE"),
        (&["1=2", "2=3", "3=1"][..], "oscillate"),
        (&["0=2", "2=3", "3=5"][..], "above zero"),
        (&["1=2", "2=3", "2=5", "4=6"][..], "its own size"),
    ] {
        let out = vortia(args);
        let text = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success() && text.contains(reason), "{text}");
    }
}
