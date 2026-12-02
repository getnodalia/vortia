// SPDX-License-Identifier: GPL-3.0-or-later
//! `vortia struct`: beams, frames and trusses (`vortia-struct`) on the command line.

use std::io::Write as _;
use std::process::ExitCode;

use vortia_struct::{examples, report, sections, text};

use crate::usage_error;

/// `vortia struct examples|sections|example ID|FILE`.
pub fn run(args: &[&str]) -> ExitCode {
    match args {
        [] | ["examples"] => show(&list_examples()),
        ["sections"] => show(&list_sections()),
        ["example", id] => match examples::find(id) {
            Some(e) => show(e.text),
            None => usage_error(&format!(
                "struct has no example '{id}'; `vortia struct examples` names them"
            )),
        },
        ["solve", file] | [file] => solve(file),
        _ => usage_error("struct takes examples, sections, example ID or a model FILE"),
    }
}

fn solve(file: &str) -> ExitCode {
    // A bare example id works too, so `vortia struct portal` is enough.
    let source = match examples::find(file) {
        Some(e) => e.text.to_string(),
        None => match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("vortia: cannot read {file}: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    let result = text::parse(&source).and_then(|m| vortia_struct::solve(&m).map(|s| (m, s)));
    match result {
        Ok((model, solution)) => show(&report::render(&model, &solution)),
        Err(e) => {
            eprintln!("vortia: {e}");
            ExitCode::FAILURE
        }
    }
}

fn show(text: &str) -> ExitCode {
    let _ = std::io::stdout().write_all(text.as_bytes());
    ExitCode::SUCCESS
}

fn list_examples() -> String {
    let mut out = String::from(
        "Examples (`vortia struct ID` solves one, `vortia struct example ID` prints its model)\n",
    );
    for e in examples::ALL {
        out.push_str(&format!("  {:<12} {}\n", e.id, e.title));
    }
    out
}

fn list_sections() -> String {
    let mut out = String::from("Rolled sections (designation, area cm², Iy cm⁴, depth mm)\n");
    for r in sections::ROLLED {
        if let Some(s) = sections::rolled(r.name) {
            out.push_str(&format!(
                "  {:<8} {:>8.1} {:>10.0} {:>6.0}\n",
                s.name,
                s.a * 1e4,
                s.i * 1e8,
                s.depth * 1e3
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_example_solves_from_the_command_line() {
        for e in examples::ALL {
            assert_eq!(run(&[e.id]), ExitCode::SUCCESS, "{}", e.id);
        }
    }

    #[test]
    fn a_missing_file_fails_without_a_panic() {
        assert_eq!(run(&["/no/such/model.txt"]), ExitCode::FAILURE);
    }
}
