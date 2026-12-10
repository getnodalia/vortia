// SPDX-License-Identifier: GPL-3.0-or-later
//! A plain-text report of a solved structure, in kN, m, mm and MPa.

use crate::buckling::{Buckling, SecondOrder};
use crate::modal::Modal;
use crate::model::Model;
use crate::solver::Solution;
use crate::space::{SpaceBuckling, SpaceModal, SpaceModel, SpaceSolution};
use std::fmt::Write;

/// Writes the reactions, the displacements and each member's extremes as text.
pub fn render(model: &Model, solution: &Solution) -> String {
    let mut out = String::new();
    if !model.title.is_empty() {
        let _ = writeln!(out, "{}", model.title);
    }
    let _ = writeln!(
        out,
        "{} nodes, {} members, {} supports\n",
        model.nodes.len(),
        model.members.len(),
        model.supports.len()
    );

    let _ = writeln!(out, "Reactions (kN, kN·m)");
    for r in &solution.reactions {
        let name = model.nodes.get(r.node).map_or("?", |n| n.name.as_str());
        let cell = |i: usize| match (r.held.get(i), r.f.get(i)) {
            (Some(true), Some(v)) => format!("{:>10.3}", v / 1e3),
            _ => format!("{:>10}", "-"),
        };
        let _ = writeln!(
            out,
            "  {name:<8} Fx {} Fy {} Mz {}",
            cell(0),
            cell(1),
            cell(2)
        );
    }

    let _ = writeln!(out, "\nDisplacements (mm, mrad)");
    for (n, d) in model.nodes.iter().zip(&solution.displacements) {
        let _ = writeln!(
            out,
            "  {:<8} ux {:>9.3} uy {:>9.3} rz {:>9.3}",
            n.name,
            d[0] * 1e3,
            d[1] * 1e3,
            d[2] * 1e3
        );
    }

    let _ = writeln!(out, "\nMembers: extremes (kN, kN·m, mm, MPa)");
    for (m, r) in model.members.iter().zip(&solution.members) {
        let e = &r.extremes;
        let _ = writeln!(out, "  {}  L = {:.3} m", m.name, r.length);
        let _ = writeln!(
            out,
            "    N  {:>10.3} .. {:>10.3}    V  {:>10.3} .. {:>10.3}",
            e.n_min.value / 1e3,
            e.n_max.value / 1e3,
            e.v_min.value / 1e3,
            e.v_max.value / 1e3
        );
        let _ = writeln!(
            out,
            "    M  {:>10.3} .. {:>10.3}    deflection {:>8.3} at x = {:.3} m",
            e.m_min.value / 1e3,
            e.m_max.value / 1e3,
            e.defl.value * 1e3,
            e.defl.at
        );
        let use_text = r.utilisation.map_or(String::new(), |u| {
            format!("  ({:.0} % of yield)", u * 100.0)
        });
        let _ = writeln!(
            out,
            "    stress {:.1} MPa, shear {:.1} MPa{use_text}",
            r.max_stress / 1e6,
            r.max_shear_stress / 1e6
        );
    }

    let worst = solution
        .residual
        .iter()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let _ = writeln!(
        out,
        "\nEquilibrium check: largest unbalanced force or moment {:.2e} (loads and reactions of about {:.3e})",
        worst, solution.scale
    );
    for n in &solution.notes {
        let _ = writeln!(out, "note: {n}");
    }
    out
}

/// Writes the natural frequencies and the effective masses of a modal analysis as text.
pub fn render_modes(model: &Model, modal: &Modal) -> String {
    let mut out = String::new();
    if !model.title.is_empty() {
        let _ = writeln!(out, "{}", model.title);
    }
    let _ = writeln!(
        out,
        "{} modes, mass {:.1} kg, {} free degrees of freedom\n",
        modal.modes.len(),
        modal.total_mass,
        modal.free_dofs
    );
    let _ = writeln!(
        out,
        "Mode  Frequency (Hz)  Period (s)  Omega (rad/s)  Mass x (%)  Mass y (%)"
    );
    for m in &modal.modes {
        let _ = writeln!(
            out,
            "{:>4}  {:>14.4}  {:>10.5}  {:>13.3}  {:>10.1}  {:>10.1}",
            m.number,
            m.frequency,
            m.period,
            m.omega,
            m.mass_ratio[0] * 100.0,
            m.mass_ratio[1] * 100.0
        );
    }
    let _ = writeln!(
        out,
        "\nCumulative effective mass: {:.1} % horizontal, {:.1} % vertical",
        modal.cumulative[0] * 100.0,
        modal.cumulative[1] * 100.0
    );
    for n in &modal.notes {
        let _ = writeln!(out, "note: {n}");
    }
    out
}

/// Writes the buckling load factors of a plane frame as text.
pub fn render_buckling(model: &Model, b: &Buckling) -> String {
    let mut out = String::new();
    if !model.title.is_empty() {
        let _ = writeln!(out, "{}", model.title);
    }
    let _ = writeln!(
        out,
        "{} buckling modes, {} free degrees of freedom\n",
        b.modes.len(),
        b.free_dofs
    );
    if !b.modes.is_empty() {
        let _ = writeln!(out, "Mode  Load factor");
        for m in &b.modes {
            let _ = writeln!(out, "{:>4}  {:>11.4}", m.number, m.factor);
        }
        let _ = writeln!(
            out,
            "\nThe loads of the model times the load factor buckle the structure."
        );
    }
    let _ = writeln!(out, "\nMembers under the reference loads (kN)");
    let _ = writeln!(out, "  Member    Axial force   Euler load (member alone)");
    for (m, r) in model.members.iter().zip(&b.members) {
        let euler = r
            .euler
            .map_or_else(|| format!("{:>10}", "-"), |e| format!("{:>10.1}", e / 1e3));
        let _ = writeln!(out, "  {:<8} {:>12.3}   {euler}", m.name, r.axial / 1e3);
    }
    for n in &b.notes {
        let _ = writeln!(out, "note: {n}");
    }
    out
}

/// Writes the second-order (P-Δ) solution next to the first-order one as text.
pub fn render_second_order(model: &Model, r: &SecondOrder) -> String {
    let mut out = String::new();
    if !model.title.is_empty() {
        let _ = writeln!(out, "{}", model.title);
    }
    let _ = writeln!(
        out,
        "Second-order analysis: {} iterations, displacements amplified by {:.4}\n",
        r.iterations, r.amplification
    );
    let _ = writeln!(
        out,
        "Displacements, second order against first order (mm, mrad)"
    );
    for ((node, second), first) in model
        .nodes
        .iter()
        .zip(&r.solution.displacements)
        .zip(&r.first.displacements)
    {
        let _ = writeln!(
            out,
            "  {:<8} ux {:>9.3} ({:>9.3})  uy {:>9.3} ({:>9.3})  rz {:>9.3} ({:>9.3})",
            node.name,
            second[0] * 1e3,
            first[0] * 1e3,
            second[1] * 1e3,
            first[1] * 1e3,
            second[2] * 1e3,
            first[2] * 1e3
        );
    }
    let _ = writeln!(out, "\nReactions (kN, kN·m), second order");
    for rc in &r.solution.reactions {
        let name = model.nodes.get(rc.node).map_or("?", |n| n.name.as_str());
        let _ = writeln!(
            out,
            "  {name:<8} Fx {:>10.3} Fy {:>10.3} Mz {:>10.3}",
            rc.f[0] / 1e3,
            rc.f[1] / 1e3,
            rc.f[2] / 1e3
        );
    }
    out
}

/// Writes the buckling load factors of a space frame as text.
pub fn render_space_buckling(model: &SpaceModel, b: &SpaceBuckling) -> String {
    let mut out = String::new();
    if !model.title.is_empty() {
        let _ = writeln!(out, "{}", model.title);
    }
    let _ = writeln!(
        out,
        "{} buckling modes, {} free degrees of freedom\n",
        b.modes.len(),
        b.free_dofs
    );
    if !b.modes.is_empty() {
        let _ = writeln!(out, "Mode  Load factor");
        for m in &b.modes {
            let _ = writeln!(out, "{:>4}  {:>11.4}", m.number, m.factor);
        }
        let _ = writeln!(
            out,
            "\nThe loads of the model times the load factor buckle the structure."
        );
    }
    let _ = writeln!(out, "\nMembers under the reference loads (kN)");
    let _ = writeln!(
        out,
        "  Member    Axial force   Euler load about z   Euler load about y"
    );
    for (m, r) in model.members.iter().zip(&b.members) {
        let [strong, weak] = r.euler.map_or(["-".to_string(), "-".to_string()], |e| {
            [format!("{:.1}", e[0] / 1e3), format!("{:.1}", e[1] / 1e3)]
        });
        let _ = writeln!(
            out,
            "  {:<8} {:>12.3}   {strong:>18}   {weak:>18}",
            m.name,
            r.axial / 1e3
        );
    }
    for n in &b.notes {
        let _ = writeln!(out, "note: {n}");
    }
    out
}

/// Writes the natural modes of a space frame as text.
pub fn render_space_modes(model: &SpaceModel, modal: &SpaceModal) -> String {
    let mut out = String::new();
    if !model.title.is_empty() {
        let _ = writeln!(out, "{}", model.title);
    }
    let _ = writeln!(
        out,
        "{} modes, mass {:.1} kg, {} free degrees of freedom\n",
        modal.modes.len(),
        modal.total_mass,
        modal.free_dofs
    );
    let _ = writeln!(
        out,
        "Mode  Frequency (Hz)  Period (s)  Omega (rad/s)  Mass x (%)  Mass y (%)  Mass z (%)"
    );
    for m in &modal.modes {
        let _ = writeln!(
            out,
            "{:>4}  {:>14.4}  {:>10.5}  {:>13.3}  {:>10.1}  {:>10.1}  {:>10.1}",
            m.number,
            m.frequency,
            m.period,
            m.omega,
            m.mass_ratio[0] * 100.0,
            m.mass_ratio[1] * 100.0,
            m.mass_ratio[2] * 100.0
        );
    }
    let _ = writeln!(
        out,
        "\nCumulative effective mass: {:.1} % along x, {:.1} % along y, {:.1} % along z",
        modal.cumulative[0] * 100.0,
        modal.cumulative[1] * 100.0,
        modal.cumulative[2] * 100.0
    );
    for n in &modal.notes {
        let _ = writeln!(out, "note: {n}");
    }
    out
}

fn range(values: &[f64]) -> (f64, f64) {
    values
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(*v), hi.max(*v))
        })
}

/// Writes the reactions, the displacements and each member's extremes of a space frame as text.
pub fn render_space(model: &SpaceModel, solution: &SpaceSolution) -> String {
    let mut out = String::new();
    if !model.title.is_empty() {
        let _ = writeln!(out, "{}", model.title);
    }
    let _ = writeln!(
        out,
        "{} nodes, {} members, {} supports\n",
        model.nodes.len(),
        model.members.len(),
        model.supports.len()
    );
    let _ = writeln!(out, "Reactions (kN, kN·m)");
    for r in &solution.reactions {
        let name = model.nodes.get(r.node).map_or("?", |n| n.name.as_str());
        let _ = writeln!(
            out,
            "  {name:<8} Fx {:>9.3} Fy {:>9.3} Fz {:>9.3} Mx {:>9.3} My {:>9.3} Mz {:>9.3}",
            r.f[0] / 1e3,
            r.f[1] / 1e3,
            r.f[2] / 1e3,
            r.f[3] / 1e3,
            r.f[4] / 1e3,
            r.f[5] / 1e3
        );
    }
    let _ = writeln!(out, "\nDisplacements (mm, mrad)");
    for (n, d) in model.nodes.iter().zip(&solution.displacements) {
        let _ = writeln!(
            out,
            "  {:<8} ux {:>8.3} uy {:>8.3} uz {:>8.3} rx {:>8.3} ry {:>8.3} rz {:>8.3}",
            n.name,
            d[0] * 1e3,
            d[1] * 1e3,
            d[2] * 1e3,
            d[3] * 1e3,
            d[4] * 1e3,
            d[5] * 1e3
        );
    }
    let _ = writeln!(out, "\nMembers: extremes (kN, kN·m, mm, MPa)");
    for (m, r) in model.members.iter().zip(&solution.members) {
        let _ = writeln!(out, "  {}  L = {:.3} m", m.name, r.length);
        for (label, values) in [("N ", &r.n), ("Vy", &r.vy), ("Vz", &r.vz), ("T ", &r.t)] {
            let (lo, hi) = range(values);
            let _ = write!(out, "    {label} {:>10.3} .. {:>10.3}", lo / 1e3, hi / 1e3);
        }
        let _ = writeln!(out);
        for (label, values) in [("My", &r.my), ("Mz", &r.mz)] {
            let (lo, hi) = range(values);
            let _ = write!(out, "    {label} {:>10.3} .. {:>10.3}", lo / 1e3, hi / 1e3);
        }
        let deflection =
            r.dy.iter()
                .zip(&r.dz)
                .fold(0.0_f64, |m, (y, z)| m.max(y.hypot(*z)));
        let _ = writeln!(out, "    deflection {:>8.3}", deflection * 1e3);
        let use_text = if r.utilisation > 0.0 {
            format!("  ({:.0} % of yield)", r.utilisation * 100.0)
        } else {
            String::new()
        };
        let _ = writeln!(out, "    stress {:.1} MPa{use_text}", r.max_stress / 1e6);
    }
    let worst = solution
        .residual
        .iter()
        .fold(0.0_f64, |m, v| m.max(v.abs()));
    let _ = writeln!(
        out,
        "\nEquilibrium check: largest unbalanced force or moment {:.2e} (loads and reactions of about {:.3e})",
        worst, solution.scale
    );
    for n in &solution.notes {
        let _ = writeln!(out, "note: {n}");
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_report_names_the_reactions_of_a_simple_beam() {
        let e = crate::examples::find("simple").unwrap();
        let model = crate::text::parse(e.text).unwrap();
        let s = crate::solve(&model).unwrap();
        let text = super::render(&model, &s);
        assert!(text.contains("Reactions"), "{text}");
        assert!(text.contains("60.000"), "wL/2 = 60 kN: {text}");
    }
}
