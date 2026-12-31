// SPDX-License-Identifier: GPL-3.0-or-later
//! What the island beside a drawing that is being edited has: what the tool in hand needs before
//! the next click, and the properties of what is picked. Everything here only reads and changes the
//! editor's state and asks the page to edit the model; what an edit does lives in
//! `structures_edit` and `vortia_struct::edit`.

use super::module_frame;
use crate::i18n::{tr, trf};
use crate::structures::Structures;
use crate::structures_edit::{LoadMode, MAX_LOAD, Selection, Spread, Tool};
use eframe::egui::{self, RichText};
use nodalia_theme::engineering::{self as eng, Look};
use nodalia_theme::{for_egui, space};
use vortia_struct::edit::SupportKind;
use vortia_struct::{Kind, LoadKind, Model};

/// The tools this drawing offers.
pub(super) fn tools(is_space: bool) -> &'static [Tool] {
    if is_space { &Tool::SPACE } else { &Tool::PLANE }
}

/// Whether the tool in hand has anything to set before the click.
pub(super) fn has_options(tool: Tool, is_space: bool) -> bool {
    match tool {
        Tool::Load => true,
        Tool::Member | Tool::Support => !is_space,
        _ => false,
    }
}

/// One of a few things, picked from a menu: each with its English name.
fn one_of<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    now: &mut T,
    all: &[(T, &'static str)],
) {
    let name = all.iter().find(|(v, _)| v == now).map_or("", |(_, n)| *n);
    egui::ComboBox::from_id_salt(("vortia_structure_tool", id))
        .width(150.0)
        .selected_text(tr(name))
        .show_ui(ui, |ui| {
            for (value, name) in all {
                ui.selectable_value(now, *value, tr(name));
            }
        });
}

/// What the tool in hand needs to know before the next click.
pub(super) fn options(ui: &mut egui::Ui, look: &Look, state: &mut Structures, is_space: bool) {
    let editor = &mut state.editor;
    let tool = editor.tool;
    module_frame::panel(ui, look, tr(tool.title()), |ui| {
        eng::properties(ui, "structure-tool", |ui| match tool {
            Tool::Member => {
                let all = [(Kind::Frame, "Beam"), (Kind::Truss, "Truss bar")];
                eng::property(ui, look, tr("Kind"), |ui| {
                    one_of(ui, "bar", &mut editor.bar, &all);
                });
            }
            Tool::Support => {
                let all = SupportKind::ALL.map(|k| (k, k.title()));
                eng::property(ui, look, tr("Kind"), |ui| {
                    one_of(ui, "support", &mut editor.support, &all);
                });
                if editor.support == SupportKind::Spring {
                    for (value, (name, unit)) in editor.spring.iter_mut().zip([
                        ("kx", " kN/m"),
                        ("ky", " kN/m"),
                        ("kθ", " kN·m/rad"),
                    ]) {
                        eng::property(ui, look, name, |ui| {
                            ui.add(
                                egui::DragValue::new(value)
                                    .speed(100.0)
                                    .range(0.0..=1.0e12)
                                    .suffix(unit),
                            );
                        });
                    }
                }
            }
            Tool::Load => {
                if !is_space {
                    let all = LoadMode::ALL.map(|m| (m, m.title()));
                    eng::property(ui, look, tr("Direction"), |ui| {
                        one_of(ui, "direction", &mut editor.load_mode, &all);
                    });
                    if editor.load_mode != LoadMode::Moment {
                        let all = [Spread::Uniform, Spread::Point].map(|s| (s, s.title()));
                        eng::property(ui, look, tr("On a member"), |ui| {
                            one_of(ui, "spread", &mut editor.spread, &all);
                        });
                    }
                }
                let unit = if is_space {
                    " kN"
                } else {
                    editor.load_mode.unit()
                };
                eng::property(ui, look, tr("Value"), |ui| {
                    ui.add(
                        egui::DragValue::new(&mut editor.load)
                            .speed(0.5)
                            .range(-MAX_LOAD..=MAX_LOAD)
                            .suffix(unit),
                    );
                });
            }
            _ => {}
        });
        module_frame::hint(ui, look, tr(tool.hint_for(is_space)));
    });
}

// --- the properties of what is picked ---------------------------------------------------------

/// What the properties panel asks the page to do to the model.
enum Act {
    Move(usize, f64, f64),
    Support(usize, Option<SupportKind>, [f64; 3]),
    Settle(usize, [f64; 3]),
    NodeLoad(usize, [f64; 3]),
    Hinge(usize, bool),
    Kind(usize, Kind),
    Properties(usize, usize, usize),
    RemoveLoad(usize),
    Delete(Selection),
}

impl Act {
    fn run(self, m: &mut Model) -> vortia_struct::Result<()> {
        match self {
            Act::Move(n, x, y) => m.move_node(n, x, y),
            Act::Support(n, Some(kind), spring) => m.set_support(n, kind, spring).map(|_| ()),
            Act::Support(n, None, _) => m.clear_support(n),
            Act::Settle(n, s) => m.set_settlement(n, s),
            Act::NodeLoad(n, f) => m.set_node_load(n, f),
            Act::Hinge(i, at_start) => m.toggle_hinge(i, at_start).map(|_| ()),
            Act::Kind(i, kind) => m.set_member_kind(i, kind),
            Act::Properties(i, material, section) => m.set_member_properties(i, material, section),
            Act::RemoveLoad(i) => m.remove_member_load(i),
            Act::Delete(Selection::Node(n)) => m.remove_node(n),
            Act::Delete(Selection::Member(i)) => m.remove_member(i),
        }
    }
}

/// A number field in a properties row. Returns the new value when it changed; the first change of
/// a drag, or of typing, starts an undo step and the rest of it joins that step.
fn field(
    ui: &mut egui::Ui,
    state: &mut Structures,
    value: f64,
    speed: f64,
    suffix: &str,
) -> Option<(f64, bool)> {
    let mut v = value;
    let r = ui.add(egui::DragValue::new(&mut v).speed(speed).suffix(suffix));
    if r.drag_started() || r.gained_focus() {
        state.begin_edit();
    }
    (r.changed() && v.is_finite()).then_some((v, false))
}

/// The properties of the node or member that is picked, or a word on how to pick one.
pub(super) fn inspector(ui: &mut egui::Ui, look: &Look, state: &mut Structures) {
    let Some(model) = state.draft.clone() else {
        return;
    };
    // An undo, or a line typed into the model, may have left the pick pointing at nothing.
    state.editor.selection = state.editor.selection.filter(|s| match s {
        Selection::Node(n) => *n < model.nodes.len(),
        Selection::Member(i) => *i < model.members.len(),
    });
    let mut act: Option<(Act, bool)> = None;
    let title = match state.editor.selection {
        None => tr("Properties"),
        Some(Selection::Node(_)) => tr("Node"),
        Some(Selection::Member(_)) => tr("Member"),
    };
    module_frame::panel(ui, look, title, |ui| match state.editor.selection {
        None => {
            module_frame::hint(
                ui,
                look,
                tr("Pick a node or a member with the select tool to see and change it."),
            );
        }
        Some(Selection::Node(n)) => act = node_properties(ui, look, state, &model, n),
        Some(Selection::Member(i)) => act = member_properties(ui, look, &model, i),
    });
    if let Some((act, joins)) = act {
        let delete = matches!(act, Act::Delete(_));
        if state.edit_draft(!joins, |m| act.run(m)) && delete {
            state.editor.selection = None;
        }
    }
}

fn node_properties(
    ui: &mut egui::Ui,
    look: &Look,
    state: &mut Structures,
    model: &Model,
    n: usize,
) -> Option<(Act, bool)> {
    let node = model.nodes.get(n)?;
    let mut act = None;
    eng::properties(ui, "structure-node", |ui| {
        eng::property(ui, look, tr("Name"), |ui| eng::value(ui, look, &node.name));
        let (mut x, mut y) = (node.x, node.y);
        eng::property(ui, look, "x", |ui| {
            if let Some((v, joins)) = field(ui, state, x, 0.05, " m") {
                x = v;
                act = Some((Act::Move(n, x, y), joins));
            }
        });
        eng::property(ui, look, "y", |ui| {
            if let Some((v, joins)) = field(ui, state, y, 0.05, " m") {
                y = v;
                act = Some((Act::Move(n, x, y), joins));
            }
        });
        let support = model.supports.iter().find(|s| s.node == n);
        let current = support.and_then(SupportKind::of);
        eng::property(ui, look, tr("Support"), |ui| {
            let shown = match (support, current) {
                (None, _) => tr("None"),
                (Some(_), Some(kind)) => tr(kind.title()),
                (Some(_), None) => tr("Custom"),
            };
            egui::ComboBox::from_id_salt(("structure-support", n))
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(support.is_none(), tr("None")).clicked() {
                        act = Some((Act::Support(n, None, [0.0; 3]), false));
                    }
                    for kind in SupportKind::ALL {
                        let spring = support.map_or([0.0; 3], |s| s.spring);
                        let spring = if spring.iter().any(|k| *k > 0.0) {
                            spring
                        } else {
                            state.editor.spring.map(|k| k * 1000.0)
                        };
                        if ui
                            .selectable_label(current == Some(kind), tr(kind.title()))
                            .clicked()
                        {
                            act = Some((Act::Support(n, Some(kind), spring), false));
                        }
                    }
                });
        });
        if let Some(s) = support {
            // Springs: only where the support is one.
            if current == Some(SupportKind::Spring) {
                for (d, name, unit) in [
                    (0, "kx", " kN/m"),
                    (1, "ky", " kN/m"),
                    (2, "kθ", " kN·m/rad"),
                ] {
                    eng::property(ui, look, name, |ui| {
                        let k = s.spring.get(d).copied().unwrap_or(0.0) / 1000.0;
                        if let Some((v, joins)) = field(ui, state, k, 100.0, unit) {
                            let mut spring = s.spring;
                            if let Some(slot) = spring.get_mut(d) {
                                *slot = v.max(0.0) * 1000.0;
                            }
                            act = Some((Act::Support(n, Some(SupportKind::Spring), spring), joins));
                        }
                    });
                }
            }
            // Settlements: only along what the support holds.
            for (d, name, scale, unit) in [
                (0, "Settlement x", 1000.0, " mm"),
                (1, "Settlement y", 1000.0, " mm"),
                (2, "Settlement θ", 1000.0, " mrad"),
            ] {
                if !s.fixed.get(d).copied().unwrap_or(false) {
                    continue;
                }
                eng::property(ui, look, tr(name), |ui| {
                    let now = s.prescribed.get(d).copied().unwrap_or(0.0) * scale;
                    if let Some((v, joins)) = field(ui, state, now, 0.5, unit) {
                        let mut settle = s.prescribed;
                        if let Some(slot) = settle.get_mut(d) {
                            *slot = v / scale;
                        }
                        act = Some((Act::Settle(n, settle), joins));
                    }
                });
            }
        }
        let load = model
            .node_loads
            .iter()
            .find(|l| l.node == n)
            .map_or([0.0; 3], |l| l.f);
        for (d, name, unit) in [
            (0, "Force x", " kN"),
            (1, "Force y", " kN"),
            (2, "Moment", " kN·m"),
        ] {
            eng::property(ui, look, tr(name), |ui| {
                let now = load.get(d).copied().unwrap_or(0.0) / 1000.0;
                if let Some((v, joins)) = field(ui, state, now, 0.5, unit) {
                    let mut f = load;
                    if let Some(slot) = f.get_mut(d) {
                        *slot = v * 1000.0;
                    }
                    act = Some((Act::NodeLoad(n, f), joins));
                }
            });
        }
    });
    delete_button(ui, &mut act, Selection::Node(n));
    act
}

fn member_properties(
    ui: &mut egui::Ui,
    look: &Look,
    model: &Model,
    i: usize,
) -> Option<(Act, bool)> {
    let member = model.members.get(i)?;
    let name_of = |n: usize| model.nodes.get(n).map_or("?", |n| n.name.as_str());
    let mut act = None;
    eng::properties(ui, "structure-member", |ui| {
        eng::property(ui, look, tr("Name"), |ui| {
            eng::value(ui, look, &member.name)
        });
        eng::property(ui, look, tr("Joins"), |ui| {
            eng::value(
                ui,
                look,
                &format!("{} → {}", name_of(member.start), name_of(member.end)),
            )
        });
        eng::property(ui, look, tr("Length"), |ui| {
            let length = model.member_length(i).unwrap_or(0.0);
            eng::value(ui, look, &format!("{length:.3} m"))
        });
        eng::property(ui, look, tr("Type"), |ui| {
            ui.horizontal(|ui| {
                for (kind, name) in [(Kind::Frame, "Beam"), (Kind::Truss, "Truss bar")] {
                    if ui.selectable_label(member.kind == kind, tr(name)).clicked()
                        && member.kind != kind
                    {
                        act = Some((Act::Kind(i, kind), false));
                    }
                }
            });
        });
        let beam = member.kind == Kind::Frame;
        eng::property(ui, look, tr("Hinges"), |ui| {
            ui.add_enabled_ui(beam, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(member.release_start, tr("Start"))
                        .clicked()
                    {
                        act = Some((Act::Hinge(i, true), false));
                    }
                    if ui.selectable_label(member.release_end, tr("End")).clicked() {
                        act = Some((Act::Hinge(i, false), false));
                    }
                });
            });
        });
        let (mut material, mut section) = (member.material, member.section);
        eng::property(ui, look, tr("Material"), |ui| {
            let shown = model
                .materials
                .get(material)
                .map_or("?", |m| m.name.as_str());
            egui::ComboBox::from_id_salt(("structure-material", i))
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (k, m) in model.materials.iter().enumerate() {
                        if ui.selectable_label(material == k, &m.name).clicked() {
                            material = k;
                            act = Some((Act::Properties(i, material, section), false));
                        }
                    }
                });
        });
        eng::property(ui, look, tr("Section"), |ui| {
            let shown = model.sections.get(section).map_or("?", |s| s.name.as_str());
            egui::ComboBox::from_id_salt(("structure-section", i))
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (k, s) in model.sections.iter().enumerate() {
                        if ui.selectable_label(section == k, &s.name).clicked() {
                            section = k;
                            act = Some((Act::Properties(i, material, section), false));
                        }
                    }
                });
        });
    });
    // The loads on it, each with the button that takes it off.
    let loads: Vec<(usize, String)> = model
        .member_loads
        .iter()
        .enumerate()
        .filter(|(_, l)| l.member == i)
        .map(|(k, l)| (k, describe(l.kind)))
        .collect();
    if !loads.is_empty() {
        ui.add_space(space::SM);
        ui.label(
            RichText::new(tr("Loads on it")).color(for_egui::color(look.palette.text_secondary)),
        );
        for (k, text) in loads {
            ui.horizontal(|ui| {
                ui.label(text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        act = Some((Act::RemoveLoad(k), false));
                    }
                });
            });
        }
    }
    delete_button(ui, &mut act, Selection::Member(i));
    act
}

fn delete_button(ui: &mut egui::Ui, act: &mut Option<(Act, bool)>, what: Selection) {
    ui.add_space(space::SM);
    if ui.button(tr("Delete")).clicked() {
        *act = Some((Act::Delete(what), false));
    }
}

/// A load on a member in a line: what it is, how much, and where.
fn describe(kind: LoadKind) -> String {
    let n = |v: f64| {
        let v = v / 1000.0;
        let text = format!("{v:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    let at = |v: f64| format!("{v:.2}");
    match kind {
        LoadKind::Distributed { w1, w2, from, .. } if w1 == w2 && from == 0.0 => {
            trf("Uniform {} kN/m", &[&n(w1)])
        }
        LoadKind::Distributed { w1, w2, from, to } => trf(
            "Distributed {} to {} kN/m from {} to {} m",
            &[&n(w1), &n(w2), &at(from), &at(to)],
        ),
        LoadKind::Point { p, a } => trf("Point {} kN at {} m", &[&n(p), &at(a)]),
        LoadKind::Moment { m, a } => trf("Moment {} kN·m at {} m", &[&n(m), &at(a)]),
        LoadKind::AxialUniform { q } => trf("Axial {} kN/m", &[&n(q)]),
        LoadKind::AxialPoint { p, a } => trf("Axial {} kN at {} m", &[&n(p), &at(a)]),
    }
}
