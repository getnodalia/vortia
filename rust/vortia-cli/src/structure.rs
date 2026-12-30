// SPDX-License-Identifier: GPL-3.0-or-later
//! `vortia struct`: beams, frames and trusses (`vortia-struct`) on the command line.

use std::io::Write as _;
use std::process::ExitCode;

use vortia_struct::exchange::{self, Format};
use vortia_struct::{examples, report, sections, text};
use vortia_struct::{is_space, parse_space, solve_space, space_buckling, space_modal};

use crate::usage_error;

/// `vortia struct examples|sections|example ID|FILE`.
pub fn run(args: &[&str]) -> ExitCode {
    match args {
        [] | ["examples"] => show(&list_examples()),
        ["sections"] => show(&list_sections()),
        ["example", id] => match examples::find(id).or_else(|| examples::find_space(id)) {
            Some(e) => show(e.text),
            None => usage_error(&format!(
                "struct has no example '{id}'; `vortia struct examples` names them"
            )),
        },
        ["modes", file] => modes(file, DEFAULT_MODES),
        ["modes", file, count] => match count.parse::<usize>() {
            Ok(n) => modes(file, n),
            Err(_) => usage_error(&format!(
                "struct modes takes a whole number of modes, got '{count}'"
            )),
        },
        ["buckling", file] => buckling(file, DEFAULT_MODES),
        ["buckling", file, count] => match count.parse::<usize>() {
            Ok(n) => buckling(file, n),
            Err(_) => usage_error(&format!(
                "struct buckling takes a whole number of modes, got '{count}'"
            )),
        },
        ["second-order", file] => second_order(file),
        ["convert", from, to] => convert(from, to),
        ["solve", file] | [file] => solve(file),
        _ => usage_error(
            "struct takes examples, sections, example ID, modes, buckling, second-order, convert or a model FILE",
        ),
    }
}

/// `vortia struct convert FROM TO`: a model from one format to another, by their extensions
/// (`.vor` or the older `.vstruct`, `.bdf` for Nastran, `.inp` for Abaqus).
fn convert(from: &str, to: &str) -> ExitCode {
    let Some(source) = read_source(from) else {
        return ExitCode::FAILURE;
    };
    let target = Format::of(std::path::Path::new(to));
    let (contents, counts) = if is_space(&source) {
        let model = match parse_space(&source) {
            Ok(m) => m,
            Err(e) => {
                fail!("{from}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let counts = (model.nodes.len(), model.members.len());
        let contents = match target {
            Some(format) => format.write_space(&model),
            None => Ok(vortia_struct::space_to_text(&model)),
        };
        (contents, counts)
    } else {
        let model = match text::parse(&source) {
            Ok(m) => m,
            Err(e) => {
                fail!("{from}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let counts = (model.nodes.len(), model.members.len());
        let contents = match target {
            Some(format) => format.write(&model),
            None => Ok(text::to_text(&model)),
        };
        (contents, counts)
    };
    let contents = match contents {
        Ok(t) => t,
        Err(e) => {
            fail!("cannot write {to}: {e}");
            return ExitCode::FAILURE;
        }
    };
    match std::fs::write(to, contents) {
        Ok(()) => {
            println!("{to}: {} nodes, {} members", counts.0, counts.1);
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("cannot write {to}: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The modes shown when the command line does not say how many.
const DEFAULT_MODES: usize = 6;

/// The text of a model: an example id or a file.
fn read_source(file: &str) -> Option<String> {
    // A bare example id works too, so `vortia struct portal` is enough.
    match examples::find(file).or_else(|| examples::find_space(file)) {
        Some(e) => Some(e.text.to_string()),
        None if Format::of(std::path::Path::new(file)).is_some() => {
            let format = Format::of(std::path::Path::new(file))?;
            match exchange::import_as_text(format, std::path::Path::new(file)) {
                Ok(t) => {
                    for line in t.lines().filter(|l| l.starts_with("# Import: ")) {
                        eprintln!("note: {}", &line["# Import: ".len()..]);
                    }
                    Some(t)
                }
                Err(e) => {
                    fail!("cannot read {file}: {e}");
                    None
                }
            }
        }
        None => match std::fs::read_to_string(file) {
            Ok(t) => Some(t),
            Err(e) => {
                fail!("cannot read {file}: {e}");
                None
            }
        },
    }
}

fn modes(file: &str, count: usize) -> ExitCode {
    let Some(source) = read_source(file) else {
        return ExitCode::FAILURE;
    };
    if is_space(&source) {
        let result = parse_space(&source).and_then(|m| space_modal(&m, count).map(|d| (m, d)));
        return match result {
            Ok((model, modal)) => show(&report::render_space_modes(&model, &modal)),
            Err(e) => {
                fail!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let result = text::parse(&source).and_then(|m| vortia_struct::modal(&m, count).map(|d| (m, d)));
    match result {
        Ok((model, modal)) => show(&report::render_modes(&model, &modal)),
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// A plane model from a file or an example id; space frames are refused for now.
fn plane_model(file: &str, what: &str) -> Option<vortia_struct::Model> {
    let source = read_source(file)?;
    if is_space(&source) {
        fail!(
            "{what} takes plane models today; space frames have modes, buckling and seismic analysis"
        );
        return None;
    }
    match text::parse(&source) {
        Ok(m) => Some(m),
        Err(e) => {
            fail!("{e}");
            None
        }
    }
}

fn buckling(file: &str, count: usize) -> ExitCode {
    let Some(source) = read_source(file) else {
        return ExitCode::FAILURE;
    };
    if is_space(&source) {
        let result = parse_space(&source).and_then(|m| space_buckling(&m, count).map(|b| (m, b)));
        return match result {
            Ok((model, b)) => show(&report::render_space_buckling(&model, &b)),
            Err(e) => {
                fail!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let Some(model) = plane_model(file, "buckling") else {
        return ExitCode::FAILURE;
    };
    match vortia_struct::buckling(&model, count) {
        Ok(b) => show(&report::render_buckling(&model, &b)),
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn second_order(file: &str) -> ExitCode {
    let Some(model) = plane_model(file, "second-order") else {
        return ExitCode::FAILURE;
    };
    match vortia_struct::second_order(&model) {
        Ok(r) => show(&report::render_second_order(&model, &r)),
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn solve(file: &str) -> ExitCode {
    let Some(source) = read_source(file) else {
        return ExitCode::FAILURE;
    };
    if is_space(&source) {
        let result = parse_space(&source).and_then(|m| solve_space(&m).map(|s| (m, s)));
        return match result {
            Ok((model, solution)) => show(&report::render_space(&model, &solution)),
            Err(e) => {
                fail!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let result = text::parse(&source).and_then(|m| vortia_struct::solve(&m).map(|s| (m, s)));
    match result {
        Ok((model, solution)) => show(&report::render(&model, &solution)),
        Err(e) => {
            fail!("{e}");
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
    out.push_str("Space frames\n");
    for e in examples::SPACE {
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
    fn the_modes_of_an_example_are_listed_and_bad_counts_fail() {
        assert_eq!(run(&["modes", "storeys"]), ExitCode::SUCCESS);
        assert_eq!(run(&["modes", "storeys", "3"]), ExitCode::SUCCESS);
        assert_eq!(run(&["modes", "storeys", "many"]), ExitCode::from(2));
        assert_eq!(run(&["modes", "storeys", "0"]), ExitCode::FAILURE);
        // A known steel brings its density, so even this beam has modes.
        assert_eq!(run(&["modes", "simple"]), ExitCode::SUCCESS);
    }

    #[test]
    fn buckling_and_second_order_run_on_the_column_and_refuse_bad_input() {
        assert_eq!(run(&["buckling", "column"]), ExitCode::SUCCESS);
        assert_eq!(run(&["buckling", "column", "2"]), ExitCode::SUCCESS);
        assert_eq!(run(&["buckling", "column", "many"]), ExitCode::from(2));
        assert_eq!(run(&["buckling", "column", "0"]), ExitCode::FAILURE);
        assert_eq!(run(&["second-order", "column"]), ExitCode::SUCCESS);
        assert_eq!(run(&["buckling", "no-such-example"]), ExitCode::FAILURE);
    }

    #[test]
    fn a_space_frame_solves_and_its_example_prints() {
        for e in examples::SPACE {
            assert_eq!(run(&[e.id]), ExitCode::SUCCESS, "{}", e.id);
            assert_eq!(run(&["example", e.id]), ExitCode::SUCCESS, "{}", e.id);
        }
        // Their natural modes print too.
        assert_eq!(run(&["modes", "tower"]), ExitCode::SUCCESS);
        assert_eq!(run(&["modes", "frame3d", "3"]), ExitCode::SUCCESS);
        // And so does their buckling, with the same refusals as the plane analysis.
        assert_eq!(run(&["buckling", "frame3d", "3"]), ExitCode::SUCCESS);
        assert_eq!(run(&["buckling", "tripod"]), ExitCode::SUCCESS);
        assert_eq!(run(&["buckling", "frame3d", "0"]), ExitCode::FAILURE);
    }

    #[test]
    fn a_missing_file_fails_without_a_panic() {
        assert_eq!(run(&["/no/such/model.txt"]), ExitCode::FAILURE);
    }
}
