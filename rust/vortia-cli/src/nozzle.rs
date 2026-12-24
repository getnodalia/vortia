//! `vortia nozzle`: what a nozzle's practice asks for once the case is solved, in one folder.
//! The profiles across the exit and along the axis as CSV and charts, the maps, the flow and the
//! thrust, and the profiles of Ansys next to them when their charts are given.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::json;
use vortia_post::{
    Case, Curve, CurveChart, Difference, GasPoint, Line, MAX_REFERENCE_BYTES, MapText, Metric,
    NozzleAnalysis, NozzleOptions, Quantity, Reference, Stroke, Window, seal,
};

use crate::{say, shown, usage_error};

const SCHEMA: &str = "vortia.nozzle-report";

/// Runs `nozzle`; the arguments are those after the word.
pub fn run(args: &[&str]) -> ExitCode {
    let request = match parse(args) {
        Ok(request) => request,
        Err(message) => return usage_error(&message),
    };
    match make(&request) {
        Ok(text) => {
            out!("{text}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            fail!("{}", shown(&message));
            ExitCode::FAILURE
        }
    }
}

#[derive(Default)]
struct Request {
    case: PathBuf,
    folder: Option<PathBuf>,
    time: Option<String>,
    options: NozzleOptions,
    references: Vec<PathBuf>,
}

fn parse(args: &[&str]) -> Result<Request, String> {
    let [case, rest @ ..] = args else {
        return Err("nozzle needs a case".into());
    };
    let mut request = Request {
        case: PathBuf::from(case),
        ..Request::default()
    };
    for word in rest {
        let Some((name, value)) = word.split_once('=') else {
            if request.folder.replace(PathBuf::from(word)).is_some() {
                return Err("nozzle takes one folder for its results".into());
            }
            continue;
        };
        let number = || {
            value
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("{name} needs a number"))
        };
        match name {
            "time" => request.time = Some(value.to_owned()),
            "exit" => request.options.exit = Some(number()?),
            "ambient" => request.options.ambient = Some(number()?),
            "reference" => request.references.push(PathBuf::from(value)),
            _ => return Err(format!("unknown option '{}'", shown(name))),
        }
    }
    Ok(request)
}

/// A reference that was read, with the name its curve has and how far the case is from it.
struct Compared {
    label: String,
    reference: Reference,
    difference: Option<Difference>,
}

fn references(files: &[PathBuf], nozzle: &NozzleAnalysis) -> Result<Vec<Compared>, String> {
    files
        .iter()
        .map(|file| {
            let name = file.display();
            let size = std::fs::metadata(file)
                .map_err(|e| format!("could not read {name}: {e}"))?
                .len();
            if size > MAX_REFERENCE_BYTES {
                return Err(format!("could not read {name}: the file is too large"));
            }
            let bytes = std::fs::read(file).map_err(|e| format!("could not read {name}: {e}"))?;
            let reference = Reference::cfd_post(&String::from_utf8_lossy(&bytes))
                .map_err(|e| format!("could not read {name}: {e}"))?;
            Ok(Compared {
                label: file
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
                difference: reference.against(nozzle),
                reference,
            })
        })
        .collect()
}

/// The numbers of the report, in the order they are read.
fn metrics(n: &NozzleAnalysis) -> Vec<Metric> {
    let mut out = Vec::new();
    let mut add = |key, title, unit, value: f64| {
        out.push(Metric {
            key,
            title,
            unit,
            value,
        });
    };
    add("massFlow", "Mass flow", "kg/s", n.mass_flow);
    if let (Some(ambient), Some(thrust)) = (n.ambient, n.thrust) {
        add(
            "ambientPressure",
            "Pressure around the nozzle",
            "Pa",
            ambient,
        );
        add("thrust", "Thrust against that pressure", "N", thrust);
        add(
            "specificImpulse",
            "Specific impulse",
            "s",
            n.specific_impulse(thrust),
        );
    }
    add("vacuumThrust", "Thrust in a vacuum", "N", n.vacuum_thrust);
    add(
        "vacuumSpecificImpulse",
        "Specific impulse in a vacuum",
        "s",
        n.specific_impulse(n.vacuum_thrust),
    );
    add(
        "exitPressure",
        "Mean pressure at the exit",
        "Pa",
        n.mean_pressure,
    );
    add(
        "exitTemperature",
        "Mean temperature at the exit",
        "K",
        n.mean_temperature,
    );
    add("exitSpeed", "Mean speed at the exit", "m/s", n.mean_speed);
    add("exitMach", "Mean Mach number at the exit", "", n.mean_mach);
    add("throatRadius", "Radius of the throat", "m", n.throat_radius);
    add("exitRadius", "Radius of the exit", "m", n.exit_radius);
    if let Some(ideal) = &n.ideal {
        add(
            "idealMassFlow",
            "Mass flow in one-dimensional theory",
            "kg/s",
            ideal.mass_flow,
        );
        add(
            "dischargeCoefficient",
            "Mass flow over the one in theory",
            "",
            n.mass_flow / ideal.mass_flow,
        );
        add(
            "idealExitPressure",
            "Exit pressure in one-dimensional theory",
            "Pa",
            ideal.exit_pressure,
        );
        add(
            "idealExitMach",
            "Exit Mach number in one-dimensional theory",
            "",
            ideal.exit_mach,
        );
    }
    out
}

fn profile_csv(first: &str, points: &[GasPoint]) -> String {
    let mut out = format!("{first},pressure_Pa,temperature_K,speed_m_s,mach\n");
    for g in points {
        let _ = writeln!(
            out,
            "{},{},{},{},{}",
            g.at, g.pressure, g.temperature, g.speed, g.mach
        );
    }
    out
}

/// The chart of a quantity across the exit or along the axis. Across the exit the radius goes
/// up, as in the practice's own charts.
fn chart(n: &NozzleAnalysis, quantity: Quantity, line: Line, others: &[Compared]) -> CurveChart {
    let curve = |points: &[GasPoint]| -> Vec<(f64, f64)> {
        points
            .iter()
            .map(|g| match line {
                Line::Exit => (g.value(quantity), g.at),
                Line::Axis => (g.at, g.value(quantity)),
            })
            .collect()
    };
    let mut curves = vec![Curve {
        label: "Vortia".into(),
        stroke: Stroke::Full,
        points: curve(match line {
            Line::Exit => &n.exit,
            Line::Axis => &n.axis,
        }),
    }];
    if let (Line::Axis, Some(ideal)) = (line, &n.ideal) {
        curves.push(Curve {
            label: say("One-dimensional theory"),
            stroke: Stroke::Dashed,
            points: curve(&ideal.axis),
        });
    }
    for other in others {
        if other.reference.quantity == quantity && other.reference.line == line {
            curves.push(Curve {
                label: other.label.clone(),
                stroke: Stroke::Marked,
                points: other
                    .reference
                    .points
                    .iter()
                    .map(|&(at, value)| match line {
                        Line::Exit => (value, at),
                        Line::Axis => (at, value),
                    })
                    .collect(),
            });
        }
    }
    let name = say(quantity.title());
    let (title, x_label, y_label) = match line {
        Line::Exit => (
            say("Profile across the exit"),
            name,
            say("Distance to the axis [m]"),
        ),
        Line::Axis => (say("Profile along the axis"), say("x [m]"), name),
    };
    CurveChart {
        title,
        x_label,
        y_label,
        log_y: line == Line::Axis && quantity == Quantity::Pressure,
        curves,
    }
}

/// What the solver said about the convergence of the case, in a sentence.
fn convergence(case: &Path) -> String {
    let status = std::fs::read(case.join("vortia-convergence.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("status")?.as_str().map(str::to_owned));
    match status.as_deref() {
        Some("converged") => "The solver declared this run converged.",
        Some(_) => "The solver did not declare this run converged: these numbers may still change.",
        None => "This run has no record of its convergence.",
    }
    .to_owned()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn percent(v: f64) -> String {
    format!("{:.2} %", 100.0 * v)
}

fn make(request: &Request) -> Result<String, String> {
    let case = Case::open(&request.case).map_err(|e| e.to_string())?;
    let time = match &request.time {
        Some(t) => t.clone(),
        None => case.latest_time().map_err(|e| e.to_string())?,
    };
    let nozzle = case
        .nozzle(&time, &request.options)
        .map_err(|e| e.to_string())?;
    let compared = references(&request.references, &nozzle)?;
    let folder = request.folder.clone().unwrap_or_else(|| {
        request
            .case
            .join("postProcessing")
            .join("nozzle")
            .join(&time)
    });
    std::fs::create_dir_all(&folder)
        .map_err(|e| format!("could not make {}: {e}", folder.display()))?;
    let write = |name: &str, body: &str| {
        let path = folder.join(name);
        std::fs::write(&path, body).map_err(|e| format!("could not write {}: {e}", path.display()))
    };

    write("exit.csv", &profile_csv("radius_m", &nozzle.exit))?;
    write("axis.csv", &profile_csv("x_m", &nozzle.axis))?;
    if let Some(ideal) = &nozzle.ideal {
        write("axis-theory.csv", &profile_csv("x_m", &ideal.axis))?;
    }
    let mut figures = String::new();
    for (line, word) in [(Line::Exit, "exit"), (Line::Axis, "axis")] {
        for quantity in Quantity::ALL {
            let svg = chart(&nozzle, quantity, line, &compared).svg();
            write(&format!("{word}-{}.svg", quantity.key()), &svg)?;
            let _ = writeln!(figures, "<figure>{svg}</figure>");
        }
    }
    let mut maps = String::new();
    for (name, body) in maps_of(&case, &time, &nozzle)? {
        write(&name, &body)?;
        let _ = writeln!(maps, "<figure>{body}</figure>");
    }

    let name = request
        .case
        .canonicalize()
        .ok()
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let numbers = metrics(&nozzle);
    let state = convergence(&request.case);
    write(
        "nozzle.json",
        &record(&name, &time, &nozzle, &numbers, &compared, &state),
    )?;
    write(
        "index.html",
        &page(
            &name, &time, &nozzle, &numbers, &compared, &state, &maps, &figures,
        ),
    )?;

    let mut text = format!("{} {}\n", say("Time"), shown(&time));
    for m in &numbers {
        let _ = writeln!(text, "    {:<46} {:.6} {}", say(m.title), m.value, m.unit);
    }
    for c in &compared {
        let _ = writeln!(text, "    {}", said(c));
    }
    let _ = writeln!(text, "{}", say(&state));
    let _ = write!(
        text,
        "{}",
        say(&format!(
            "Wrote {}",
            shown(&folder.join("index.html").display().to_string())
        ))
    );
    Ok(text)
}

/// A line on how far the case is from a reference.
fn said(c: &Compared) -> String {
    let what = say(c.reference.quantity.title());
    match &c.difference {
        Some(d) => format!(
            "{} · {what} · {}",
            shown(&c.label),
            say(&format!(
                "{} points, {} off on average and {} at most, at {:.4} m",
                d.points,
                percent(d.mean),
                percent(d.worst),
                d.worst_at
            ))
        ),
        None => format!(
            "{} · {what} · {}",
            shown(&c.label),
            say("none of its points is inside the case")
        ),
    }
}

/// The Mach number, the pressure and the temperature: the whole domain and the nozzle.
fn maps_of(
    case: &Case,
    time: &str,
    nozzle: &NozzleAnalysis,
) -> Result<Vec<(String, String)>, String> {
    let bounds = case.bounds();
    let whole = Window {
        from: bounds.min.x,
        to: bounds.max.x,
        // What is far from the axis is still gas: a few exits away is enough to see the jet.
        radius: (5.0 * nozzle.exit_radius).min(bounds.max.y),
    };
    let length = nozzle.exit_x - bounds.min.x;
    let near = Window {
        from: bounds.min.x,
        to: (nozzle.exit_x + 0.5 * length).min(bounds.max.x),
        radius: (2.0 * nozzle.exit_radius).min(bounds.max.y),
    };
    let mut out = Vec::new();
    for quantity in [
        Quantity::Mach,
        Quantity::Pressure,
        Quantity::Temperature,
        Quantity::Speed,
    ] {
        let values = case.gas_values(time, quantity).map_err(|e| e.to_string())?;
        for (window, word) in [(near, "nozzle"), (whole, "jet")] {
            if word == "jet" && near == whole {
                continue;
            }
            let text = MapText {
                title: say(quantity.title()),
                along: say("x [m]"),
                across: say("Distance to the axis [m]"),
                logarithmic: quantity == Quantity::Pressure,
            };
            let svg = case
                .map_svg(&values, window, &text)
                .map_err(|e| e.to_string())?;
            out.push((format!("map-{}-{word}.svg", quantity.key()), svg));
        }
    }
    Ok(out)
}

fn record(
    case: &str,
    time: &str,
    n: &NozzleAnalysis,
    numbers: &[Metric],
    compared: &[Compared],
    state: &str,
) -> String {
    let metrics: serde_json::Map<String, serde_json::Value> = numbers
        .iter()
        .map(|m| (m.key.to_owned(), json!(m.value)))
        .collect();
    let references: Vec<serde_json::Value> = compared
        .iter()
        .map(|c| {
            json!({
                "name": c.label,
                "quantity": c.reference.quantity.key(),
                "line": if c.reference.line == Line::Exit { "exit" } else { "axis" },
                "points": c.difference.as_ref().map(|d| d.points),
                "pointsOutside": c.difference.as_ref().map(|d| d.left_out),
                "meanDifference": c.difference.as_ref().map(|d| d.mean),
                "worstDifference": c.difference.as_ref().map(|d| d.worst),
                "worstAt": c.difference.as_ref().map(|d| d.worst_at),
            })
        })
        .collect();
    seal(
        SCHEMA,
        json!({
            "label": case,
            "case": case,
            "time": time,
            "options": {
                "exit": n.exit_x,
                "ambient": n.ambient,
                "gamma": n.gamma,
                "gasConstant": n.gas_constant,
            },
            "metrics": metrics,
            "references": references,
            "assessment": state,
        }),
    )
}

#[allow(clippy::too_many_arguments)]
fn page(
    case: &str,
    time: &str,
    n: &NozzleAnalysis,
    numbers: &[Metric],
    compared: &[Compared],
    state: &str,
    maps: &str,
    figures: &str,
) -> String {
    let t = |text: &str| escape(&say(text));
    let mut rows = String::new();
    for m in numbers {
        let _ = writeln!(
            rows,
            "<tr><td>{}</td><td class=\"n\">{}</td><td>{}</td></tr>",
            t(m.title),
            significant(m.value),
            escape(m.unit)
        );
    }
    let mut against = String::new();
    if !compared.is_empty() {
        let _ = writeln!(
            against,
            "<h2>{}</h2>\n<p>{}</p>\n<table><tr><th>{}</th><th>{}</th><th>{}</th><th>{}</th><th>{}</th></tr>",
            t("Against the reference profiles"),
            t("Each difference is over the mean size of the reference's values."),
            t("Profile"),
            t("Quantity"),
            t("Points"),
            t("Mean difference"),
            t("Largest difference"),
        );
        for c in compared {
            let (points, mean, worst) = match &c.difference {
                Some(d) => (
                    format!("{} / {}", d.points, d.points + d.left_out),
                    percent(d.mean),
                    format!("{} ({:.4} m)", percent(d.worst), d.worst_at),
                ),
                None => ("0".into(), "—".into(), "—".into()),
            };
            let _ = writeln!(
                against,
                "<tr><td>{}</td><td>{}</td><td class=\"n\">{points}</td><td class=\"n\">{mean}</td><td class=\"n\">{worst}</td></tr>",
                escape(&c.label),
                t(c.reference.quantity.title()),
            );
        }
        against.push_str("</table>\n");
    }
    let theory = if n.ideal.is_some() {
        t(
            "The theory is that of a gas without friction or heat through the wall that chokes at the throat, for the same wall, from the state at the start of the axis.",
        )
    } else {
        t(
            "The gas leaves below the speed of sound on the axis, so the theory of a choked nozzle is left out.",
        )
    };
    format!(
        "<!doctype html>\n<html lang=\"{lang}\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>{title} · {case}</title>\n\
         <style>body{{font:16px/1.5 system-ui,sans-serif;max-width:1120px;margin:40px auto;padding:0 24px;color:#1d2733;background:#fff}}\
         h1{{margin-bottom:0}}h2{{margin-top:44px}}table{{border-collapse:collapse;width:100%}}\
         td,th{{border-bottom:1px solid #d9dfe6;padding:8px 10px;text-align:left}}td.n{{font-variant-numeric:tabular-nums;text-align:right}}\
         figure{{margin:0;min-width:0}}figure svg{{width:100%;height:auto}}.two{{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,480px),1fr));gap:24px}}\
         .state{{background:#eef2f5;border-radius:10px;padding:12px 16px}}</style>\n\
         <h1>{title}</h1>\n<p>{case} · {word} {time}</p>\n<p class=\"state\">{state}</p>\n\
         <table>{rows}</table>\n<p>{theory}</p>\n{against}\
         <h2>{maps_title}</h2>\n<div class=\"two\">{maps}</div>\n\
         <h2>{profiles}</h2>\n<div class=\"two\">{figures}</div>\n</html>\n",
        lang = if vortia_lang::environment_is_spanish() {
            "es"
        } else {
            "en"
        },
        title = t("Nozzle results"),
        case = escape(case),
        word = t("Time"),
        time = escape(time),
        state = t(state),
        maps_title = t("Maps"),
        profiles = t("Profiles"),
    )
}

/// Six figures, without an exponent where a person would not write one.
fn significant(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return v.to_string();
    }
    let size = v.abs().log10().floor() as i32;
    if !(-4..9).contains(&size) {
        return format!("{v:.5e}");
    }
    format!("{v:.*}", (5 - size).clamp(0, 9) as usize)
}
