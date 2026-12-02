// SPDX-License-Identifier: GPL-3.0-or-later
//! `vortia calc`: the engineering toolbox (`vortia-eng`) on the command line.

use std::io::Write as _;
use std::process::ExitCode;

use vortia_eng::calc::{self, Group, Tool};

use crate::usage_error;

/// `vortia calc list`, `vortia calc help TOOL` and `vortia calc TOOL [NAME=VALUE...]`.
pub fn run(args: &[&str]) -> ExitCode {
    match args {
        [] | ["list"] => show(&list()),
        ["help", id] | [id, "--help" | "-h"] => match calc::find(id) {
            Some(tool) => show(&help(tool)),
            None => unknown(id),
        },
        [id, settings @ ..] => match calc::find(id) {
            Some(tool) => match calc::parse_settings(settings).and_then(|given| tool.run(&given)) {
                Ok(report) => show(&render(tool, &given_or_default(tool, settings), &report)),
                Err(e) => {
                    eprintln!("vortia: {e}");
                    ExitCode::FAILURE
                }
            },
            None => unknown(id),
        },
    }
}

fn unknown(id: &str) -> ExitCode {
    usage_error(&format!(
        "calc has no tool '{id}'; `vortia calc list` names them"
    ))
}

fn show(text: &str) -> ExitCode {
    let _ = std::io::stdout().write_all(text.as_bytes());
    ExitCode::SUCCESS
}

fn list() -> String {
    let mut text = String::new();
    for group in Group::ALL {
        text.push_str(&format!("{}\n", group.title()));
        for tool in calc::tools().iter().filter(|t| t.group == group) {
            text.push_str(&format!("  {:<14} {}\n", tool.id, tool.title));
        }
        text.push('\n');
    }
    text.push_str("vortia calc help TOOL     what a tool takes, with units and defaults\n");
    text.push_str(
        "vortia calc TOOL NAME=VALUE...   run it (inputs left out take their defaults)\n",
    );
    text
}

fn help(tool: &Tool) -> String {
    let mut text = format!("{}: {}\n{}\n\n", tool.id, tool.title, tool.summary);
    for input in tool.inputs {
        let unit = if input.unit.is_empty() {
            String::new()
        } else {
            format!(" [{}]", input.unit)
        };
        text.push_str(&format!(
            "  {:<10} {}{}  (default {})\n",
            input.name, input.label, unit, input.default
        ));
    }
    text
}

/// The inputs as they were run: those given, then the defaults for the rest, in the tool's order.
fn given_or_default(tool: &Tool, settings: &[&str]) -> Vec<(String, f64)> {
    let given = calc::parse_settings(settings).unwrap_or_default();
    tool.inputs
        .iter()
        .map(|input| {
            let value = given
                .iter()
                .rev()
                .find(|(name, _)| name == input.name)
                .map_or(input.default, |(_, v)| *v);
            (input.name.to_owned(), value)
        })
        .collect()
}

fn render(tool: &Tool, inputs: &[(String, f64)], report: &calc::Report) -> String {
    let mut text = format!("{}\n", tool.title);
    for input in tool.inputs {
        let value = inputs
            .iter()
            .find(|(n, _)| n == input.name)
            .map_or(input.default, |(_, v)| *v);
        text.push_str(&format!(
            "  {:<34} {} {}\n",
            input.label,
            number(value),
            input.unit
        ));
    }
    text.push('\n');
    for row in &report.rows {
        text.push_str(&format!(
            "  {:<34} {} {}\n",
            row.label,
            number(row.value),
            row.unit
        ));
    }
    for note in &report.notes {
        text.push_str(&format!("\n  {note}\n"));
    }
    text
}

/// Four to six significant figures, switching to scientific notation for very large or small.
fn number(value: f64) -> String {
    let a = value.abs();
    if a == 0.0 {
        "0".to_owned()
    } else if !(1.0e-3..1.0e7).contains(&a) {
        format!("{value:.5e}")
    } else if a >= 1000.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.5}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listing_names_every_tool_and_group() {
        let text = list();
        for tool in calc::tools() {
            assert!(text.contains(tool.id), "{} missing", tool.id);
        }
        for group in Group::ALL {
            assert!(text.contains(group.title()));
        }
    }

    #[test]
    fn a_run_prints_the_inputs_and_the_results() {
        let tool = calc::find("normal-shock").map(|t| t.run(&[]));
        assert!(matches!(tool, Some(Ok(_))));
        let t = calc::find("normal-shock");
        assert!(t.is_some());
        if let Some(t) = t {
            let text = render(
                t,
                &given_or_default(t, &["mach=3"]),
                &t.run(&[("mach".into(), 3.0)]).unwrap_or_default(),
            );
            assert!(text.contains("Upstream Mach number"));
            assert!(text.contains("3 "));
            assert!(text.contains("p2 / p1"));
        }
    }

    #[test]
    fn numbers_are_readable_at_every_scale() {
        assert_eq!(number(0.0), "0");
        assert_eq!(number(1.5), "1.50000");
        assert_eq!(number(101_325.0), "101325.00");
        assert!(number(1.8e-5).contains('e'));
        assert!(number(3.0e9).contains('e'));
    }
}
