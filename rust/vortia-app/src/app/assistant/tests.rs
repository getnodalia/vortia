// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::Path;

use eframe::egui::{RawInput, pos2, vec2};
use nodalia_assistant::Settings;

use super::*;
use crate::prefs::Prefs;

/// The app with nothing of the person's: no saved choices, no keychain and no folder of theirs.
pub(super) fn app() -> VortiaApp {
    let mut app = VortiaApp::with_prefs(Prefs::default(), None);
    app.assistant_rt.cases = PathBuf::from("no-such-folder");
    app
}

fn app_in(cases: &Path) -> VortiaApp {
    let mut app = app();
    app.assistant_rt.cases = cases.to_path_buf();
    app
}

/// What the shared component does with one call: waits until it is ready, then makes it.
fn go(app: &mut VortiaApp, tool: &str, input: &Value) -> Result<Value, String> {
    let ctx = Context::default();
    for _ in 0..12_000 {
        if let Screen::Case(case) = &mut app.screen {
            case.poll();
        }
        let mut hands = Hands { app, ctx: &ctx };
        if hands.ready(tool, input) {
            return hands.call(tool, input);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("{tool} never got ready");
}

fn undo(app: &mut VortiaApp, steps: usize) -> Result<(), String> {
    let ctx = Context::default();
    Hands { app, ctx: &ctx }.undo(steps)
}

fn depth(app: &mut VortiaApp) -> usize {
    let ctx = Context::default();
    Hands { app, ctx: &ctx }.undo_depth()
}

const BEAM: &str = "material S355\nsection IPE300\nnode A 0 0\nnode B 6 0\nmember AB A B\n\
    support A pin\nsupport B roller\nload member AB udl w=-12\n";

fn plate(width: f64) -> Value {
    json!({"kind": "stress", "width_mm": width, "height_mm": 50, "thickness_mm": 5,
           "material": "steel", "fineness": "coarse", "conditions": {
               "left": {"kind": "fixed"}, "right": {"kind": "force", "fx": 1000}}})
}

fn small_channel(name: &str) -> Value {
    json!({"kind": "channel", "name": name, "settings": {
        "length": 0.2, "height": 0.02, "speed": 0.05, "viscosity": 1e-4,
        "cells-x": 20, "cells-y": 8}})
}

#[test]
fn every_tool_is_described_and_is_one_the_host_has() {
    let mut app = app();
    let ctx = Context::default();
    let mut hands = Hands {
        app: &mut app,
        ctx: &ctx,
    };
    let tools = hands.tools();
    let mut names: Vec<_> = tools.iter().map(|t| t.name.clone()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), tools.len());
    for tool in &tools {
        assert_eq!(tool.schema["type"], "object", "{}", tool.name);
        assert_eq!(tool.schema["additionalProperties"], false, "{}", tool.name);
        for key in tool.schema["required"].as_array().unwrap() {
            let key = key.as_str().unwrap();
            assert!(
                tool.schema["properties"].get(key).is_some(),
                "{} {key}",
                tool.name
            );
        }
        assert!(
            hands.describe(&tool.name, &json!({})).is_some(),
            "{}",
            tool.name
        );
        if tool.name != "view" {
            let said = hands.call(&tool.name, &json!({}));
            assert!(
                !said.is_err_and(|e| e.contains("has no tool")),
                "{}",
                tool.name
            );
        }
    }
    assert!(hands.call("format_disk", &json!({})).is_err());
    let long = hands.guide().len();
    assert!(long < 12_000, "{long}");
}

#[test]
fn hostile_calls_are_errors_and_change_nothing() {
    let base = tempfile::tempdir().unwrap();
    let mut app = app_in(base.path());
    let junk = [
        json!(null),
        json!([]),
        json!("x"),
        json!({"model": 5, "analysis": [], "id": {}, "kind": "stress", "thickness_mm": -1}),
        json!({"kind": "heat", "thickness_mm": 1e300, "width_mm": 1e-300, "height_mm": 1,
               "material": "steel", "conditions": {"left": 4}}),
        json!({"kind": "region", "name": "../../x", "outline": [[0, 0], [1, 1], [0, 1], [1, 0]]}),
        json!({"kind": "channel", "name": "..", "settings": {"cells-x": 1e18}}),
        json!({"kind": "body", "name": "a", "file": "/etc/passwd"}),
        json!({"kind": "around", "name": "a", "file": "relative.dxf"}),
        json!({"size_mm": [1, 2], "material": {}, "conditions": []}),
        json!({"case": "/etc", "file": "../../etc/passwd", "find": "", "replace": ""}),
        json!({"probes_mm": [[1]], "probes": [{"at": 1}], "slice": {"axis": "w"}}),
    ];
    let tools: Vec<_> = schema::tools().into_iter().map(|t| t.name).collect();
    for input in &junk {
        for tool in tools.iter().filter(|t| *t != "view") {
            if !tool.starts_with("list_") {
                assert!(go(&mut app, tool, input).is_err(), "{tool} {input}");
            }
        }
        let ctx = Context::default();
        let mut hands = Hands {
            app: &mut app,
            ctx: &ctx,
        };
        hands.ready("view", input);
        hands.review();
        hands.context().unwrap();
    }
    assert_eq!(depth(&mut app), 0);
    assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 0);
}

#[test]
fn each_change_is_a_step_to_take_back() {
    let mut app = app();
    go(&mut app, "build_structure", &json!({"model": BEAM})).unwrap();
    let longer = BEAM.replace("node B 6", "node B 8");
    go(&mut app, "build_structure", &json!({"model": longer})).unwrap();
    go(&mut app, "study_plate", &plate(200.0)).unwrap();
    go(&mut app, "study_results", &json!({})).unwrap();
    assert!(app.structures.is_none() && app.stress.is_some());
    assert_eq!(depth(&mut app), 3);
    undo(&mut app, 1).unwrap();
    assert_eq!(app.structures.as_ref().unwrap().text, longer);
    undo(&mut app, 2).unwrap();
    assert!(app.structures.is_none() && app.stress.is_none());
    assert_eq!(depth(&mut app), 0);
    // A call that fails is not a step.
    assert!(go(&mut app, "build_structure", &json!({"model": "node"})).is_err());
    assert_eq!(depth(&mut app), 0);
}

#[test]
fn what_the_person_changed_since_stays() {
    let mut app = app();
    go(&mut app, "study_plate", &plate(200.0)).unwrap();
    // Solving it, and drawing it, is not a change of the person's.
    go(&mut app, "study_results", &json!({})).unwrap();
    app.stress.as_mut().unwrap().setup.width = 0.3;
    assert!(undo(&mut app, 1).is_err());
    assert_eq!(app.stress.as_ref().unwrap().setup.width, 0.3);
    app.stress.as_mut().unwrap().setup.width = 0.2;
    undo(&mut app, 1).unwrap();
    assert!(app.stress.is_none());
}

#[test]
fn a_part_that_yields_is_found_by_the_review() {
    let mut app = app();
    let mut input = plate(200.0);
    input["conditions"]["right"]["fx"] = json!(200_000);
    go(&mut app, "study_plate", &input).unwrap();
    go(&mut app, "study_results", &json!({})).unwrap();
    assert!(review(&app).unwrap().contains("yields"));
    go(&mut app, "study_plate", &plate(200.0)).unwrap();
    go(&mut app, "study_results", &json!({})).unwrap();
    assert_eq!(review(&app), None);
}

#[test]
fn a_flow_case_is_made_changed_run_and_read() {
    let base = tempfile::tempdir().unwrap();
    let mut app = app_in(base.path());
    let made = go(&mut app, "create_flow_case", &small_channel("Water duct")).unwrap();
    assert_eq!(made["cells"], 160);
    let dir = base.path().join("Water-duct");
    assert!(dir.join("system/controlDict").is_file());
    assert!(!app.home && matches!(&app.screen, Screen::Case(c) if c.dir == dir));

    let listed = go(&mut app, "list_cases", &json!({})).unwrap();
    assert_eq!(listed["cases"], json!([dir]));
    let read = go(&mut app, "read_case", &json!({})).unwrap();
    assert!(
        read["files"]
            .as_array()
            .unwrap()
            .contains(&json!("system/controlDict")),
        "{read}"
    );
    let text = go(
        &mut app,
        "read_case",
        &json!({"file": "system/controlDict"}),
    )
    .unwrap();
    assert_eq!(text["whole"], true);
    assert!(
        go(
            &mut app,
            "read_case",
            &json!({"file": "constant/polyMesh/points"})
        )
        .is_err()
    );
    assert!(go(&mut app, "read_case", &json!({"file": "/etc/passwd"})).is_err());

    // A change, what would break the file, and the change taken back.
    let path = dir.join("system/controlDict");
    let before = std::fs::read_to_string(&path).unwrap();
    let end = before
        .lines()
        .find(|l| l.trim_start().starts_with("endTime"))
        .unwrap()
        .to_owned();
    let edit = |to: &str| json!({"file": "system/controlDict", "find": end, "replace": to});
    go(&mut app, "edit_case", &edit("endTime 3000;")).unwrap();
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("endTime 3000;")
    );
    undo(&mut app, 1).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    assert!(go(&mut app, "edit_case", &edit("endTime {")).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

    go(&mut app, "run_case", &json!({})).unwrap();
    assert!(
        go(&mut app, "run_case", &json!({}))
            .unwrap_err()
            .contains("stop_case")
    );
    // A run that outlasts the patience of a program outside is told as it is, not waited for.
    let ctx = Context::default();
    let long_ago = Instant::now().checked_sub(RUN_PATIENCE + Duration::from_secs(1));
    app.assistant_rt.waiting = Some(long_ago.unwrap());
    let mut hands = Hands {
        app: &mut app,
        ctx: &ctx,
    };
    assert!(hands.ready("case_results", &json!({})));
    let how = hands.call("case_results", &json!({})).unwrap();
    assert_eq!(how["status"]["run"], "running", "{how}");
    assert!(how["next"].as_str().unwrap().contains("case_results"));
    assert!(!hands.ready("case_results", &json!({})));

    let how = go(&mut app, "case_results", &json!({"wait": false})).unwrap();
    assert!(how["status"]["run"].is_string());
    let out = go(
        &mut app,
        "case_results",
        &json!({"walls": [], "probes": [{"field": "U", "at": [0.19, 0.01, 0.0]}],
                "line": {"field": "p", "from": [0, 0.01, 0], "to": [0.2, 0.01, 0], "points": 5}}),
    )
    .unwrap();
    assert_eq!(out["status"]["run"], "finished", "{out}");
    let left = out["status"]["residuals"]["p"].as_f64().unwrap();
    assert!(left < 1e-5, "{out}");
    // Laminar flow between walls is a parabola: 1.5 times the mean speed in the middle.
    let middle = out["probes"][0]["value"][0].as_f64().unwrap();
    assert!((middle - 0.075).abs() < 0.004, "{out}");
    assert!(
        out["mass_balance"]["percent_off"].as_f64().unwrap().abs() < 1.0,
        "{out}"
    );
    assert!(out["fields"]["U"].is_object());
    assert_eq!(out["line"]["samples"].as_array().unwrap().len(), 5);
    assert_eq!(review(&app), None);

    // Taking back the case closes it and keeps its folder.
    undo(&mut app, 1).unwrap();
    assert!(matches!(app.screen, Screen::Welcome));
    assert!(dir.is_dir());
    go(&mut app, "open_case", &json!({"case": "Water-duct"})).unwrap();
    assert!(matches!(&app.screen, Screen::Case(c) if c.dir == dir));
}

#[test]
fn a_drawn_flow_a_flow_around_and_an_airfoil_are_meshed() {
    let base = tempfile::tempdir().unwrap();
    let mut app = app_in(base.path());
    let step = json!({"kind": "region", "name": "step", "physics": "laminar",
        "outline": [{"at": [0, 0], "name": "wall"}, {"at": [40, 0], "name": "wall"},
                    {"at": [40, -10], "name": "wall"}, {"at": [160, -10], "name": "outlet"},
                    {"at": [160, 20], "name": "wall"}, {"at": [0, 20], "name": "inlet"}],
        "settings": {"cell-size": 4, "speed": 0.05, "viscosity": 1e-5}});
    let around = json!({"kind": "around", "name": "cylinder", "physics": "potential",
        "outline": [{"at": [0, 0], "centre": [5, 0]}, {"at": [10, 0], "centre": [5, 0]}],
        "settings": {"cell-size": 1.5, "speed": 1}});
    let airfoil = json!({"kind": "airfoil", "name": "wing", "settings": {
        "naca": 2412, "alpha": 5, "cells-chord": 30, "cells-normal": 24, "cells-wake": 16}});
    let fast = json!({"kind": "airfoil-compressible", "name": "fast wing", "profile": "rae2822",
        "settings": {"mach": 0.75, "model": 0, "cells-chord": 24, "cells-normal": 24, "cells-wake": 12}});
    for input in [step, around, airfoil, fast] {
        let out =
            go(&mut app, "create_flow_case", &input).unwrap_or_else(|e| panic!("{input}: {e}"));
        assert!(out["cells"].as_u64().unwrap() > 100, "{out}");
        assert!(out["mesh"]["patches"].is_array(), "{out}");
    }
    // A setting its kind does not have leaves no folder behind.
    let mut wrong = small_channel("wrong");
    wrong["settings"]["reynolds"] = json!(5);
    assert!(go(&mut app, "create_flow_case", &wrong).is_err());
    assert_eq!(std::fs::read_dir(base.path()).unwrap().count(), 4);
}

/// One frame of the window, and the names of what is in it.
fn frame(app: &mut VortiaApp, ctx: &Context) -> Vec<String> {
    ctx.enable_accesskit();
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0));
    let input = RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| app.ui(ui));
    out.textures_delta.clear();
    let tree = out.platform_output.accesskit_update.unwrap();
    tree.nodes
        .iter()
        .filter_map(|(_, n)| n.label().or(n.value()).map(str::to_owned))
        .collect()
}

#[test]
fn the_title_bar_opens_the_chat_beside_the_work() {
    let mut app = app();
    let ctx = Context::default();
    let button = lang().t("Assistant").to_owned();
    assert!(!frame(&mut app, &ctx).contains(&button));
    app.toggle_assistant();
    assert!(matches!(app.dialog, Some(Dialog::Preferences)));
    app.dialog = None;

    app.set_assistant(Assistant::with_settings(
        Settings::default(),
        Arc::new(|| {}),
    ));
    app.assistant_rt
        .assistant
        .as_mut()
        .unwrap()
        .settings
        .enabled = true;
    assert!(frame(&mut app, &ctx).contains(&button));
    let wide = app.assistant_rt.content.width();
    app.toggle_assistant();
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    let beside = app.assistant_rt.content.width();
    assert!(
        wide - beside > nodalia_assistant::ui::PANEL_WIDTH,
        "{wide} {beside}"
    );
}

#[test]
fn a_closed_drawing_with_a_hot_and_a_cold_edge_is_a_convection_case() {
    let base = tempfile::tempdir().unwrap();
    let mut app = app_in(base.path());
    let room = |physics: &str, right: &str| {
        json!({"kind": "region", "name": "Room", "physics": physics,
            "settings": {"cell-size": 4, "hot-temperature": 310},
            "outline": [{"at": [0, 0], "name": "floor"}, {"at": [40, 0], "name": right},
                {"at": [40, 40], "name": "ceiling"}, {"at": [0, 40], "name": "hot"}]})
    };
    let refused = go(&mut app, "create_flow_case", &room("convection", "wall")).unwrap_err();
    assert!(refused.contains("'cold'"), "{refused}");
    assert!(!base.path().join("Room").exists());
    go(&mut app, "create_flow_case", &room("convection", "cold")).unwrap();
    let dir = base.path().join("Room");
    let control = std::fs::read_to_string(dir.join("system/controlDict")).unwrap();
    assert!(control.contains("buoyantBoussinesqSimpleFoam"));
    let t = std::fs::read_to_string(dir.join("0/T")).unwrap();
    assert!(t.contains("uniform 310;"), "{t}");
    assert!(dir.join("sketch.vortia-sketch").is_file());
    let channel = json!({"kind": "channel", "name": "Duct", "physics": "convection"});
    assert!(go(&mut app, "create_flow_case", &channel).is_err());
}

#[test]
fn the_inside_of_a_file_says_its_pieces_until_it_knows_the_openings() {
    let base = tempfile::tempdir().unwrap();
    let mut app = app_in(base.path());
    let file = base.path().join("duct.stl");
    let mut text = String::from("solid duct\n");
    for [a, b, c, d] in [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ] {
        for triangle in [[a, b, c], [a, c, d]] {
            text.push_str("facet normal 0 0 0\nouter loop\n");
            for i in triangle {
                let at = |bit: i32, far: i32| if i & bit == 0 { 0 } else { far };
                text.push_str(&format!(
                    "vertex {} {} {}\n",
                    at(1, 90),
                    at(2, 30),
                    at(4, 30)
                ));
            }
            text.push_str("endloop\nendfacet\n");
        }
    }
    text.push_str("endsolid duct\n");
    std::fs::write(&file, text).unwrap();

    let mut duct = json!({"kind": "inside", "name": "duct", "file": file, "scale": 0.001,
        "settings": {"cell": 0.005}});
    let asked = go(&mut app, "create_flow_case", &duct).unwrap_err();
    assert!(
        asked.contains("face-1") && asked.contains("face-6"),
        "{asked}"
    );
    assert!(!base.path().join("duct").exists());

    duct["pieces"] = json!({"face-5": "inlet", "face-6": "outlet"});
    duct["settings"]["face-5.speed"] = json!(0.02);
    let made = go(&mut app, "create_flow_case", &duct).unwrap();
    assert!(made["cells"].as_u64().unwrap() > 100, "{made}");

    // The same, taking the file for the solid part.
    let block = base.path().join("block.stl");
    let solid = include_bytes!("../../../../vortia-cases/tests/data/block.stl");
    std::fs::write(&block, solid).unwrap();
    let mut slot = json!({"kind": "inside", "name": "slot", "file": block, "scale": 0.001,
        "passage": 2, "settings": {"cell": 0.004, "layers": 0}});
    let asked = go(&mut app, "create_flow_case", &slot).unwrap_err();
    assert!(asked.contains("opening-1"), "{asked}");
    slot["pieces"] = json!({"opening-1": "inlet"});
    for (passage, made) in [(json!(0), false), (json!(3), false), (json!(2), true)] {
        slot["passage"] = passage;
        let done = go(&mut app, "create_flow_case", &slot);
        assert_eq!(done.is_ok(), made, "{done:?}");
    }

    let elbow = json!({"kind": "mixing-elbow", "name": "elbow",
        "settings": {"inlet-length": 0.3, "hot-inlet.speed": 2, "cell": 0.012, "layers": 0}});
    let made = go(&mut app, "create_flow_case", &elbow).unwrap();
    assert!(made.to_string().contains("hot-inlet"), "{made}");
    let mut channel = small_channel("other");
    channel["pieces"] = json!({"face-5": "inlet"});
    assert!(go(&mut app, "create_flow_case", &channel).is_err());
}
