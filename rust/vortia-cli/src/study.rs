//! `vortia study`: a reproducible CFD study from a DXF (see the `vortia-study` crate).

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use crate::usage_error;

pub fn run(args: &[&str]) -> ExitCode {
    match args {
        ["new", dir, file, settings @ ..] => new(dir, file, settings),
        ["inspect", file, settings @ ..] => inspect(file, settings),
        ["run", dir] => run_study(dir),
        ["status", dir] => status(dir),
        _ => usage_error(
            "study needs `new DIR FILE.dxf [NAME=VALUE...]`, `inspect FILE.dxf [scale=F]`, `run DIR` or `status DIR`",
        ),
    }
}

fn numbers(settings: &[&str]) -> Result<Vec<(String, f64)>, String> {
    settings
        .iter()
        .map(|s| {
            let (name, value) = s
                .split_once('=')
                .ok_or_else(|| format!("'{s}' is not NAME=VALUE"))?;
            let number: f64 = value
                .parse()
                .map_err(|_| format!("'{value}' in '{s}' is not a number"))?;
            Ok((name.to_owned(), number))
        })
        .collect()
}

fn say(text: &str) {
    let _ = std::io::stdout().write_all(text.as_bytes());
}

/// What the drawing is as a flow region, with its size, unit and boundaries; nothing is written.
fn inspect(file: &str, settings: &[&str]) -> ExitCode {
    let result = numbers(settings).and_then(|n| {
        let scale = n.iter().find(|(k, _)| k == "scale").map_or(1.0, |x| x.1);
        let bytes = std::fs::read(file).map_err(|e| format!("cannot read {file}: {e}"))?;
        vortia_study::inspect(&bytes, scale)
            .map(|i| i.text(scale))
            .map_err(|e| e.to_string())
    });
    match result {
        Ok(text) => {
            say(&text);
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn new(dir: &str, file: &str, settings: &[&str]) -> ExitCode {
    let result = numbers(settings).and_then(|n| {
        vortia_study::new(Path::new(dir), Path::new(file), &n).map_err(|e| e.to_string())
    });
    match result {
        Ok(found) => {
            say(&found.text(1.0));
            say(&format!(
                "Wrote the study to {dir}; edit {dir}/study-settings.json if needed, then `vortia study run {dir}`\n"
            ));
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run_study(dir: &str) -> ExitCode {
    match vortia_study::run(Path::new(dir), &mut |line| say(line)) {
        Ok(done) => {
            say(&format!("\n{}", done.summary));
            if done.warnings.is_empty() {
                say("\nAll checks passed.\n");
            } else {
                for w in &done.warnings {
                    fail!("warning: {w}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn status(dir: &str) -> ExitCode {
    match vortia_study::status(Path::new(dir)) {
        Ok(s) => {
            say(&format!("{}\n", s.state.word()));
            for r in &s.reasons {
                say(&format!("  {r}\n"));
            }
            // A stale or modified study is not an error of the command, but a script can tell.
            if s.state == vortia_study::State::Current {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(3)
            }
        }
        Err(e) => {
            fail!("{e}");
            ExitCode::FAILURE
        }
    }
}
