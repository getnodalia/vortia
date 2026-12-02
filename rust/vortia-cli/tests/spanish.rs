// SPDX-License-Identifier: GPL-3.0-or-later
//! What `vortia` says when it refuses, in the language of the terminal, run as the binary a user
//! runs: Spanish when the environment names it, English otherwise.

use std::process::Command;

/// The first line of stderr of `vortia args` with the language variables set as given.
fn stderr_of(language: &[(&str, &str)], args: &[&str]) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vortia"));
    command.args(args);
    for name in ["VORTIA_LANG", "LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
        command.env_remove(name);
    }
    for (name, value) in language {
        command.env(name, value);
    }
    let output = command.output().expect("vortia runs");
    assert!(!output.status.success(), "{args:?} should have failed");
    String::from_utf8_lossy(&output.stderr)
        .lines()
        .next()
        .unwrap_or("")
        .to_owned()
}

#[test]
fn an_engine_refusal_is_said_in_spanish_when_the_terminal_speaks_it() {
    let line = stderr_of(
        &[("LANG", "es_ES.UTF-8")],
        &["calc", "isa", "altitude=-90000"],
    );
    assert_eq!(
        line,
        "vortia: la atmósfera estándar está definida de -5000 m a 84852 m geopotenciales, no -90000 m"
    );
}

#[test]
fn a_usage_error_of_the_command_line_is_said_in_spanish() {
    let line = stderr_of(&[("LC_ALL", "es_MX.UTF-8")], &["calc", "nada"]);
    assert_eq!(
        line,
        "vortia: calc no tiene la herramienta 'nada'; `vortia calc list` las nombra"
    );
}

#[test]
fn a_refusal_of_a_model_file_is_said_in_spanish() {
    let dir = std::env::temp_dir().join(format!("vortia-spanish-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("bad.vstruct");
    std::fs::write(&file, "node A 0 0\n").expect("write model");
    let path = file.to_string_lossy().into_owned();
    let line = stderr_of(&[("VORTIA_LANG", "es")], &["struct", &path]);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(line, "vortia: El modelo no tiene barras");
}

#[test]
fn english_stays_english_unless_the_terminal_asks() {
    let line = stderr_of(&[("LANG", "en_US.UTF-8")], &["calc", "nada"]);
    assert_eq!(
        line,
        "vortia: calc has no tool 'nada'; `vortia calc list` names them"
    );
    // An explicit choice beats the system's.
    let line = stderr_of(
        &[("VORTIA_LANG", "en"), ("LANG", "es_ES.UTF-8")],
        &["calc", "nada"],
    );
    assert!(line.starts_with("vortia: calc has no tool"), "{line}");
}
