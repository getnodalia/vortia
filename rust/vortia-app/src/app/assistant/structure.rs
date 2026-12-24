// SPDX-License-Identifier: GPL-3.0-or-later
//! Beams, trusses and frames as tools: a model in Vortia's plain text, solved on the Structures
//! page, and the analyses that go further than the static one.

use serde_json::{Value, json};
use vortia_struct::spectral::{Direction, Ground, Kind};
use vortia_struct::{SpaceDirection, report};

use super::input::{add, head, maybe_number, maybe_text, text};
use crate::app::VortiaApp;
use crate::structures::{Outcome, Structures};

/// The longest report handed over: past it the largest values are still in the summary.
const MOST: usize = 24_000;

/// Reads and solves a model on a page of its own, so a model that does not read or stand leaves
/// the one on screen as it was.
pub(super) fn solved(model: &str) -> Result<Structures, String> {
    let mut page = Structures::new("");
    page.load_text(model.to_owned());
    if matches!(page.outcome, Outcome::Waiting(_) | Outcome::SpaceWaiting(_)) {
        page.solve_now();
    }
    match &page.outcome {
        Outcome::Solved(_) | Outcome::Space(_) => Ok(page),
        Outcome::Failed(why) => Err(why.clone()),
        Outcome::Waiting(_) | Outcome::SpaceWaiting(_) => {
            Err("the model is too large to solve here".to_owned())
        }
    }
}

pub(super) fn build(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
    let page = solved(text(input, "model")?)?;
    let answer = static_report(&page)?;
    app.clear_pages();
    app.structures = Some(page);
    Ok(answer)
}

fn page(app: &mut VortiaApp) -> Result<&mut Structures, String> {
    app.structures
        .as_mut()
        .filter(|p| matches!(p.outcome, Outcome::Solved(_) | Outcome::Space(_)))
        .ok_or_else(|| {
            "no solved structure is on screen: make one with build_structure first".to_owned()
        })
}

fn told(kind: &str, report: &str, more: Value) -> Value {
    let cut = head(report, MOST);
    let mut out = json!({"analysis": kind, "report": cut});
    if cut.len() < report.len() {
        add(
            &mut out,
            "cut",
            json!("the report goes on; ask about fewer members at a time"),
        );
    }
    if let (Some(to), Value::Object(from)) = (out.as_object_mut(), more) {
        to.extend(from);
    }
    out
}

fn static_report(page: &Structures) -> Result<Value, String> {
    match &page.outcome {
        Outcome::Solved(both) => Ok(told("static", &report::render(&both.0, &both.1), json!({}))),
        Outcome::Space(both) => Ok(told(
            "static",
            &report::render_space(&both.0, &both.1),
            json!({}),
        )),
        _ => Err("the structure is not solved".to_owned()),
    }
}

/// `static`, `second_order`, `modes`, `buckling` or `seismic` on the structure on screen.
pub(super) fn analyse(app: &mut VortiaApp, input: &Value) -> Result<Value, String> {
    let kind = text(input, "analysis")?;
    let page = page(app)?;
    match kind {
        "static" => static_report(page),
        "second_order" => {
            let Outcome::Solved(both) = &page.outcome else {
                return Err(
                    "the second-order analysis is for plane structures; for a space \
                            frame look at its buckling load factors"
                        .to_owned(),
                );
            };
            let found = vortia_struct::second_order(&both.0).map_err(|e| e.to_string())?;
            let text = report::render_second_order(&both.0, &found);
            Ok(told(kind, &text, json!({})))
        }
        "modes" => {
            page.ensure_modes();
            page.ensure_space_modes();
            let text = match (&page.outcome, &page.modal, &page.space_modal) {
                (Outcome::Solved(both), Some(found), _) => {
                    report::render_modes(&both.0, found.as_ref().map_err(Clone::clone)?)
                }
                (Outcome::Space(both), _, Some(found)) => {
                    report::render_space_modes(&both.0, found.as_ref().map_err(Clone::clone)?)
                }
                _ => return Err("the modes were not found".to_owned()),
            };
            Ok(told(kind, &text, json!({})))
        }
        "buckling" => {
            page.ensure_buckling();
            let text = match (&page.outcome, &page.buckling) {
                (Outcome::Solved(both), Some(found)) => {
                    report::render_buckling(&both.0, found.as_ref().map_err(Clone::clone)?)
                }
                (Outcome::Space(both), _) => {
                    let found =
                        vortia_struct::space_buckling(&both.0, crate::structures::MODES_SHOWN)
                            .map_err(|e| e.to_string())?;
                    report::render_space_buckling(&both.0, &found)
                }
                _ => return Err("the load factors were not found".to_owned()),
            };
            Ok(told(kind, &text, json!({})))
        }
        "seismic" => seismic(page, input),
        other => Err(format!(
            "\"{other}\" is not an analysis: static, second_order, modes, buckling or seismic"
        )),
    }
}

/// The peak response to a design spectrum of Eurocode 8, with the page's own choices changed to
/// the ones asked for, so the Seismic view shows the same.
fn seismic(page: &mut Structures, input: &Value) -> Result<Value, String> {
    let mut setup = page.quake_setup.clone();
    if let Some(word) = maybe_text(input, "ground")? {
        setup.ground = match word {
            "A" => Ground::A,
            "B" => Ground::B,
            "C" => Ground::C,
            "D" => Ground::D,
            "E" => Ground::E,
            _ => return Err("\"ground\" is A, B, C, D or E".to_owned()),
        };
    }
    if let Some(kind) = maybe_number(input, "spectrum")? {
        setup.kind = match kind {
            1.0 => Kind::One,
            2.0 => Kind::Two,
            _ => return Err("\"spectrum\" is 1 or 2".to_owned()),
        };
    }
    for (key, value) in [
        ("acceleration_g", &mut setup.acceleration),
        ("damping", &mut setup.damping),
        ("behaviour", &mut setup.behaviour),
    ] {
        if let Some(given) = maybe_number(input, key)? {
            *value = given;
        }
    }
    let asked = setup.clone();
    setup.clamp();
    if setup != asked {
        return Err(
            "the spectrum is outside what is analysed: acceleration_g from 0.001 to 5, \
                    behaviour from 1 up and a damping ratio such as 0.05"
                .to_owned(),
        );
    }
    let axis = maybe_text(input, "axis")?.unwrap_or("x");
    (setup.direction, page.space_axis) = match axis {
        "x" => (Direction::Horizontal, SpaceDirection::X),
        "y" => (Direction::Vertical, SpaceDirection::Y),
        "z" if page.is_space() => (Direction::Horizontal, SpaceDirection::Z),
        _ => return Err("\"axis\" is x or y (up), or z too in a space frame".to_owned()),
    };
    page.quake_setup = setup;
    page.quake = None;
    page.space_quake = None;
    page.ensure_quake();
    page.ensure_space_quake();
    match (&page.outcome, &page.quake, &page.space_quake) {
        (Outcome::Solved(both), Some(found), _) => {
            let s = found.as_ref().map_err(Clone::clone)?;
            let (node, most) = s.largest_displacement;
            Ok(json!({
                "analysis": "seismic",
                "base_shear_kn": s.base_shear / 1e3,
                "weight_kn": s.weight / 1e3,
                "mass_captured": s.mass_captured,
                "largest_displacement": {
                    "node": both.0.nodes.get(node).map(|n| n.name.clone()), "mm": most * 1e3},
                "modes": s.modes.iter().map(|m| json!({
                    "number": m.number, "period_s": m.period, "mass_ratio": m.mass_ratio,
                    "base_shear_kn": m.base_shear / 1e3})).collect::<Vec<_>>(),
                "members": both.0.members.iter().zip(&s.members).map(|(m, e)| json!({
                    "member": m.name, "axial_kn": e.largest[0] / 1e3,
                    "shear_kn": e.largest[1] / 1e3, "moment_knm": e.largest[2] / 1e3
                })).take(200).collect::<Vec<_>>(),
                "notes": s.notes,
            }))
        }
        (Outcome::Space(both), _, Some(found)) => {
            let s = found.as_ref().map_err(Clone::clone)?;
            let (node, most) = s.largest_displacement;
            Ok(json!({
                "analysis": "seismic",
                "base_shear_kn": s.base_shear / 1e3,
                "weight_kn": s.weight / 1e3,
                "mass_captured": s.mass_captured,
                "largest_displacement": {
                    "node": both.0.nodes.get(node).map(|n| n.name.clone()), "mm": most * 1e3},
                "notes": s.notes,
            }))
        }
        _ => Err("the response was not found".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::app;
    use super::*;

    pub(super) const BEAM: &str = "title Beam\nmaterial S355\nsection IPE300\nnode A 0 0\n\
        node B 6 0\nmember AB A B\nsupport A pin\nsupport B roller\nload member AB udl w=-12\n";

    #[test]
    fn a_beam_is_solved_on_its_page_and_every_analysis_answers() {
        let mut app = app();
        let out = build(&mut app, &json!({"model": BEAM})).unwrap();
        // wL²/8 = 54 kN·m.
        assert!(out["report"].as_str().unwrap().contains("54"), "{out}");
        assert!(app.home && app.structures.is_some());
        for kind in ["static", "second_order", "modes", "seismic"] {
            let out = analyse(&mut app, &json!({"analysis": kind}));
            assert!(out.is_ok(), "{kind}: {out:?}");
        }
        let hard = json!({"analysis": "seismic", "ground": "D", "acceleration_g": 0.5});
        let soft = json!({"analysis": "seismic", "ground": "A", "acceleration_g": 0.1});
        let shear = |app: &mut VortiaApp, i: &Value| {
            analyse(app, i).unwrap()["base_shear_kn"].as_f64().unwrap()
        };
        let vertical = json!({"analysis": "seismic", "axis": "y"});
        assert!(shear(&mut app, &vertical) > 0.0);
        assert!(shear(&mut app, &hard) >= shear(&mut app, &soft));
    }

    #[test]
    fn a_model_that_does_not_stand_leaves_the_one_on_screen() {
        let mut app = app();
        build(&mut app, &json!({"model": BEAM})).unwrap();
        let loose = BEAM.replace("support A pin\nsupport B roller\n", "");
        assert!(build(&mut app, &json!({"model": loose})).is_err());
        assert!(build(&mut app, &json!({"model": "node A 0"})).is_err());
        assert_eq!(app.structures.as_ref().unwrap().text, BEAM);
        assert!(analyse(&mut app, &json!({"analysis": "magic"})).is_err());
        app.structures = None;
        let none = analyse(&mut app, &json!({"analysis": "static"}));
        assert!(none.unwrap_err().contains("build_structure"));
    }

    #[test]
    fn a_space_frame_takes_the_same_analyses() {
        let mut app = app();
        let model = "space\nmaterial S355\nsection HEA200\nnode A 0 0 0\nnode B 0 4 0\n\
            member AB A B\nsupport A fixed\nmass B m=1200\nload node B fx=5 fy=-20\n";
        build(&mut app, &json!({"model": model})).unwrap();
        for kind in ["static", "modes", "buckling", "seismic"] {
            let out = analyse(&mut app, &json!({"analysis": kind, "axis": "x"}));
            assert!(out.is_ok(), "{kind}: {out:?}");
        }
        assert!(analyse(&mut app, &json!({"analysis": "second_order"})).is_err());
    }
}
