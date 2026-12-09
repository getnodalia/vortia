// SPDX-License-Identifier: GPL-3.0-or-later
//! Parametric generators: a structure described by a handful of numbers, written out as the plain
//! text model of [`crate::text`], so the engineer starts from their own case and edits it on.
//!
//! Each generator checks its numbers (finite, positive, counts bounded) and the text it writes is
//! read back by the parser, so what comes out is always a model the page can open.

use crate::{Error, Result};

/// The most spans, bays, storeys or panels a generator accepts.
pub const MAX_COUNT: usize = 40;

/// The shape of a plane truss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrussKind {
    /// Verticals and diagonals sloping down towards the middle.
    Pratt,
    /// Diagonals alternating, no verticals.
    Warren,
    /// Verticals and diagonals sloping up towards the middle.
    Howe,
}

impl TrussKind {
    pub const ALL: [TrussKind; 3] = [TrussKind::Pratt, TrussKind::Warren, TrussKind::Howe];

    pub fn title(self) -> &'static str {
        match self {
            TrussKind::Pratt => "Pratt",
            TrussKind::Warren => "Warren",
            TrussKind::Howe => "Howe",
        }
    }
}

/// A structure to write out.
#[derive(Clone, Debug, PartialEq)]
pub enum Generator {
    /// A beam over several supports.
    ContinuousBeam {
        /// The spans in metres.
        spans: Vec<f64>,
        /// The uniform load in kN/m (negative is downwards).
        udl: f64,
        material: String,
        section: String,
    },
    /// A plane frame of bays and storeys.
    Frame {
        /// The bay widths in metres.
        bays: Vec<f64>,
        /// The storey heights in metres.
        storeys: Vec<f64>,
        /// The uniform load on every beam in kN/m (negative is downwards).
        beam_load: f64,
        /// A horizontal force in kN on the left column at every floor.
        lateral: f64,
        /// Fixed bases when true, pinned otherwise.
        fixed_base: bool,
        material: String,
        column_section: String,
        beam_section: String,
    },
    /// A plane truss with a flat bottom chord.
    Truss {
        kind: TrussKind,
        span: f64,
        height: f64,
        /// The panels along the span (even, so the middle falls on a node).
        panels: usize,
        /// The load in kN on each top node (negative is downwards).
        load: f64,
        material: String,
        section: String,
    },
    /// A space frame of bays along x and z and storeys.
    SpaceFrame {
        bays_x: Vec<f64>,
        bays_z: Vec<f64>,
        storeys: Vec<f64>,
        /// The uniform load on every floor beam in kN/m (negative is downwards).
        beam_load: f64,
        /// A horizontal force in kN along x on every top-floor node.
        lateral: f64,
        material: String,
        column_section: String,
        beam_section: String,
    },
}

fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

fn lengths(_what: &str, values: &[f64]) -> Result<()> {
    if values.is_empty() {
        return bad("Give at least one length (a span, a bay or a storey)");
    }
    if values.len() > MAX_COUNT {
        return bad(format!("A list takes at most {MAX_COUNT} values"));
    }
    if values
        .iter()
        .any(|v| !(v.is_finite() && *v > 0.0 && *v <= 1000.0))
    {
        return bad("Every length must be between 0 and 1000 m");
    }
    Ok(())
}

fn finite(_what: &str, v: f64) -> Result<()> {
    if v.is_finite() && v.abs() <= 1e6 {
        Ok(())
    } else {
        bad("A load or force is not a usable number")
    }
}

/// A name or a section description goes into one line of the text, so it may not carry anything
/// that could start another statement or a comment.
fn word(_what: &str, s: &str) -> Result<()> {
    let s = s.trim();
    let ok = !s.is_empty()
        && s.len() <= 80
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '=' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        bad("A material or section name is not valid")
    }
}

fn g(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl Generator {
    /// The text of the model.
    pub fn text(&self) -> Result<String> {
        let text = match self {
            Generator::ContinuousBeam {
                spans,
                udl,
                material,
                section,
            } => {
                lengths("span", spans)?;
                finite("load", *udl)?;
                word("material", material)?;
                word("section", section)?;
                let mut t = format!(
                    "title Continuous beam\nmaterial {}\nsection {}\n",
                    material.trim(),
                    section.trim()
                );
                let mut x = 0.0;
                t.push_str("node N0 0 0\n");
                for (i, s) in spans.iter().enumerate() {
                    x += s;
                    t.push_str(&format!("node N{} {} 0\n", i + 1, g(x)));
                }
                for i in 0..spans.len() {
                    t.push_str(&format!("member S{} N{} N{}\n", i + 1, i, i + 1));
                }
                t.push_str("support N0 pin\n");
                for i in 1..=spans.len() {
                    t.push_str(&format!("support N{i} roller\n"));
                }
                if *udl != 0.0 {
                    for i in 0..spans.len() {
                        t.push_str(&format!("load member S{} udl w={}\n", i + 1, g(*udl)));
                    }
                }
                t
            }
            Generator::Frame {
                bays,
                storeys,
                beam_load,
                lateral,
                fixed_base,
                material,
                column_section,
                beam_section,
            } => {
                lengths("bay", bays)?;
                lengths("storey", storeys)?;
                finite("load", *beam_load)?;
                finite("lateral force", *lateral)?;
                word("material", material)?;
                word("column section", column_section)?;
                word("beam section", beam_section)?;
                let mut t = format!(
                    "title Frame\nmaterial {}\nsection {}\nsection {}\n",
                    material.trim(),
                    column_section.trim(),
                    beam_section.trim()
                );
                let mut xs = vec![0.0];
                for b in bays {
                    xs.push(xs.last().copied().unwrap_or(0.0) + b);
                }
                let mut ys = vec![0.0];
                for h in storeys {
                    ys.push(ys.last().copied().unwrap_or(0.0) + h);
                }
                for (i, x) in xs.iter().enumerate() {
                    for (j, y) in ys.iter().enumerate() {
                        t.push_str(&format!("node C{i}L{j} {} {}\n", g(*x), g(*y)));
                    }
                }
                let col = column_section.trim();
                let beam = beam_section.trim();
                let section_name = |s: &str| s.split_whitespace().next().unwrap_or(s).to_string();
                for i in 0..xs.len() {
                    for j in 1..ys.len() {
                        t.push_str(&format!(
                            "member K{i}L{j} C{i}L{} C{i}L{j} section={}\n",
                            j - 1,
                            section_name(col)
                        ));
                    }
                }
                for i in 0..bays.len() {
                    for j in 1..ys.len() {
                        t.push_str(&format!(
                            "member B{i}L{j} C{i}L{j} C{}L{j} section={}\n",
                            i + 1,
                            section_name(beam)
                        ));
                    }
                }
                for i in 0..xs.len() {
                    t.push_str(&format!(
                        "support C{i}L0 {}\n",
                        if *fixed_base { "fixed" } else { "pin" }
                    ));
                }
                if *beam_load != 0.0 {
                    for i in 0..bays.len() {
                        for j in 1..ys.len() {
                            t.push_str(&format!("load member B{i}L{j} udl w={}\n", g(*beam_load)));
                        }
                    }
                }
                if *lateral != 0.0 {
                    for j in 1..ys.len() {
                        t.push_str(&format!("load node C0L{j} fx={}\n", g(*lateral)));
                    }
                }
                t
            }
            Generator::Truss {
                kind,
                span,
                height,
                panels,
                load,
                material,
                section,
            } => {
                lengths("span", &[*span])?;
                lengths("height", &[*height])?;
                finite("load", *load)?;
                word("material", material)?;
                word("section", section)?;
                if *panels < 2 || *panels > MAX_COUNT || panels % 2 != 0 {
                    return bad(format!(
                        "A truss needs an even number of panels from 2 to {MAX_COUNT}"
                    ));
                }
                let n = *panels;
                let dx = span / n as f64;
                let mut t = format!(
                    "title {} truss\nmaterial {}\nsection {}\n",
                    kind.title(),
                    material.trim(),
                    section.trim()
                );
                // Warren trusses put the top chord nodes midway between the bottom ones.
                let top: Vec<usize> = match kind {
                    TrussKind::Warren => (0..n).collect(),
                    _ => (0..=n).collect(),
                };
                for i in 0..=n {
                    t.push_str(&format!("node B{i} {} 0\n", g(dx * i as f64)));
                }
                for &i in &top {
                    let x = match kind {
                        TrussKind::Warren => dx * (i as f64 + 0.5),
                        _ => dx * i as f64,
                    };
                    t.push_str(&format!("node T{i} {} {}\n", g(x), g(*height)));
                }
                let mut members: Vec<(String, String)> = Vec::new();
                for i in 0..n {
                    members.push((format!("B{i}"), format!("B{}", i + 1)));
                }
                for w in top.windows(2) {
                    members.push((format!("T{}", w[0]), format!("T{}", w[1])));
                }
                match kind {
                    TrussKind::Warren => {
                        for i in 0..n {
                            members.push((format!("B{i}"), format!("T{i}")));
                            members.push((format!("T{i}"), format!("B{}", i + 1)));
                        }
                    }
                    TrussKind::Pratt | TrussKind::Howe => {
                        for i in 0..=n {
                            members.push((format!("B{i}"), format!("T{i}")));
                        }
                        for i in 0..n {
                            // Diagonals lean towards the middle (Howe) or away from it (Pratt):
                            // a Pratt diagonal falls towards the middle of the span.
                            let left = i < n / 2;
                            let (b, tp) = match (kind, left) {
                                (TrussKind::Pratt, true) => (i + 1, i),
                                (TrussKind::Pratt, false) => (i, i + 1),
                                (_, true) => (i, i + 1),
                                (_, false) => (i + 1, i),
                            };
                            members.push((format!("B{b}"), format!("T{tp}")));
                        }
                    }
                }
                for (i, (a, b)) in members.iter().enumerate() {
                    t.push_str(&format!("member E{} {a} {b} truss\n", i + 1));
                }
                t.push_str("support B0 pin\n");
                t.push_str(&format!("support B{n} roller\n"));
                if *load != 0.0 {
                    for &i in &top {
                        t.push_str(&format!("load node T{i} fy={}\n", g(*load)));
                    }
                }
                t
            }
            Generator::SpaceFrame {
                bays_x,
                bays_z,
                storeys,
                beam_load,
                lateral,
                material,
                column_section,
                beam_section,
            } => {
                lengths("bay along x", bays_x)?;
                lengths("bay along z", bays_z)?;
                lengths("storey", storeys)?;
                finite("load", *beam_load)?;
                finite("lateral force", *lateral)?;
                word("material", material)?;
                word("column section", column_section)?;
                word("beam section", beam_section)?;
                let nodes = (bays_x.len() + 1) * (bays_z.len() + 1) * (storeys.len() + 1);
                if nodes > 2000 {
                    return bad("The space frame would have more than 2000 nodes");
                }
                let mut t = format!(
                    "space\ntitle Space frame\nmaterial {}\nsection {}\nsection {}\n",
                    material.trim(),
                    column_section.trim(),
                    beam_section.trim()
                );
                let cum = |v: &[f64]| {
                    let mut out = vec![0.0];
                    for s in v {
                        out.push(out.last().copied().unwrap_or(0.0) + s);
                    }
                    out
                };
                let (xs, zs, ys) = (cum(bays_x), cum(bays_z), cum(storeys));
                let name = |i: usize, k: usize, j: usize| format!("N{i}_{k}_{j}");
                for (i, x) in xs.iter().enumerate() {
                    for (k, z) in zs.iter().enumerate() {
                        for (j, y) in ys.iter().enumerate() {
                            t.push_str(&format!(
                                "node {} {} {} {}\n",
                                name(i, k, j),
                                g(*x),
                                g(*y),
                                g(*z)
                            ));
                        }
                    }
                }
                let first = |s: &str| s.split_whitespace().next().unwrap_or(s).to_string();
                let (col, beam) = (first(column_section), first(beam_section));
                for i in 0..xs.len() {
                    for k in 0..zs.len() {
                        for j in 1..ys.len() {
                            t.push_str(&format!(
                                "member K{i}_{k}_{j} {} {} section={col}\n",
                                name(i, k, j - 1),
                                name(i, k, j)
                            ));
                        }
                    }
                }
                for j in 1..ys.len() {
                    for k in 0..zs.len() {
                        for i in 0..bays_x.len() {
                            t.push_str(&format!(
                                "member X{i}_{k}_{j} {} {} section={beam}\n",
                                name(i, k, j),
                                name(i + 1, k, j)
                            ));
                        }
                    }
                    for i in 0..xs.len() {
                        for k in 0..bays_z.len() {
                            t.push_str(&format!(
                                "member Z{i}_{k}_{j} {} {} section={beam}\n",
                                name(i, k, j),
                                name(i, k + 1, j)
                            ));
                        }
                    }
                }
                for i in 0..xs.len() {
                    for k in 0..zs.len() {
                        t.push_str(&format!("support {} fixed\n", name(i, k, 0)));
                    }
                }
                if *beam_load != 0.0 {
                    for j in 1..ys.len() {
                        for k in 0..zs.len() {
                            for i in 0..bays_x.len() {
                                t.push_str(&format!(
                                    "load member X{i}_{k}_{j} udl wy={} global\n",
                                    g(*beam_load)
                                ));
                            }
                        }
                        for i in 0..xs.len() {
                            for k in 0..bays_z.len() {
                                t.push_str(&format!(
                                    "load member Z{i}_{k}_{j} udl wy={} global\n",
                                    g(*beam_load)
                                ));
                            }
                        }
                    }
                }
                if *lateral != 0.0 {
                    let top = ys.len() - 1;
                    for i in 0..xs.len() {
                        for k in 0..zs.len() {
                            t.push_str(&format!(
                                "load node {} fx={}\n",
                                name(i, k, top),
                                g(*lateral)
                            ));
                        }
                    }
                }
                t
            }
        };
        // What is written must be a model the page opens.
        if crate::is_space(&text) {
            crate::parse_space(&text)?;
        } else {
            crate::text::parse(&text)?;
        }
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solve;

    fn beam(spans: Vec<f64>, udl: f64) -> Generator {
        Generator::ContinuousBeam {
            spans,
            udl,
            material: "S275".into(),
            section: "IPE300".into(),
        }
    }

    fn reactions(text: &str) -> (Vec<[f64; 3]>, f64) {
        let model = crate::text::parse(text).expect("parses");
        let sol = solve(&model).expect("solves");
        let scale = sol.scale.max(1.0);
        assert!(
            sol.residual
                .iter()
                .all(|r| r.abs() <= sol.tolerance * scale),
            "out of balance: {:?}",
            sol.residual
        );
        (sol.reactions.iter().map(|r| r.f).collect(), scale)
    }

    #[test]
    fn a_two_span_beam_has_the_three_eighths_five_fourths_reactions() {
        // Equal spans L under w: the ends carry 3wL/8, the middle support 5wL/4.
        let text = beam(vec![6.0, 6.0], -20.0).text().expect("text");
        let (r, _) = reactions(&text);
        let (w, l) = (20e3, 6.0);
        assert!(
            (r[0][1] - 3.0 * w * l / 8.0).abs() / (w * l) < 1e-9,
            "{r:?}"
        );
        assert!(
            (r[1][1] - 5.0 * w * l / 4.0).abs() / (w * l) < 1e-9,
            "{r:?}"
        );
        assert!(
            (r[2][1] - 3.0 * w * l / 8.0).abs() / (w * l) < 1e-9,
            "{r:?}"
        );
    }

    #[test]
    fn a_frame_carries_its_loads_to_the_bases() {
        let text = Generator::Frame {
            bays: vec![5.0, 4.0],
            storeys: vec![3.5, 3.0],
            beam_load: -25.0,
            lateral: 12.0,
            fixed_base: true,
            material: "S275".into(),
            column_section: "HEA200".into(),
            beam_section: "IPE300".into(),
        }
        .text()
        .expect("text");
        let (r, _) = reactions(&text);
        assert_eq!(r.len(), 3);
        let vertical: f64 = r.iter().map(|f| f[1]).sum();
        let horizontal: f64 = r.iter().map(|f| f[0]).sum();
        // Two floors of two beams: 25 kN/m over 9 m each; 12 kN at each of two floors.
        assert!(
            (vertical - 2.0 * 25e3 * 9.0).abs() < 1e-3 * vertical.abs(),
            "{vertical}"
        );
        assert!((horizontal + 24e3).abs() < 1e-6 * 24e3, "{horizontal}");
    }

    #[test]
    fn a_truss_of_every_kind_is_in_equilibrium_with_pure_axial_members() {
        for kind in TrussKind::ALL {
            let text = Generator::Truss {
                kind,
                span: 12.0,
                height: 2.0,
                panels: 6,
                load: -10.0,
                material: "S275".into(),
                section: "Chord rect b=60 h=60".into(),
            }
            .text()
            .expect("text");
            let model = crate::text::parse(&text).expect("parses");
            let sol = solve(&model).expect("solves");
            let tops = if kind == TrussKind::Warren { 6.0 } else { 7.0 };
            let vertical: f64 = sol.reactions.iter().map(|r| r.f[1]).sum();
            assert!(
                (vertical - tops * 10e3).abs() < 1e-6 * vertical.abs(),
                "{kind:?}: {vertical}"
            );
            // The bottom chord in the third panel by the method of sections, taking moments about
            // the top node T2 over the left part: (35·4 − 10·(4 + 2)) / 2 m = 40 kN.
            if kind == TrussKind::Pratt {
                let n = sol.members[2].end_forces[0].abs();
                assert!((n - 40e3).abs() < 1e-6 * 40e3, "chord force {n}");
            }
            // Pin-ended members carry no bending.
            for m in &sol.members {
                assert!(
                    m.end_forces[2].abs() < 1e-6 * sol.scale,
                    "{kind:?}: {:?}",
                    m.end_forces
                );
            }
        }
    }

    #[test]
    fn a_space_frame_writes_a_model_that_solves_and_balances() {
        let text = Generator::SpaceFrame {
            bays_x: vec![5.0, 5.0],
            bays_z: vec![4.0],
            storeys: vec![3.5, 3.5],
            beam_load: -10.0,
            lateral: 8.0,
            material: "S275".into(),
            column_section: "HEA200".into(),
            beam_section: "IPE300".into(),
        }
        .text()
        .expect("text");
        assert!(crate::is_space(&text));
        let model = crate::parse_space(&text).expect("parses");
        let sol = crate::space::solve_space(&model).expect("solves");
        let total_x: f64 = sol.reactions.iter().map(|r| r.f[0]).sum();
        // Six top-floor nodes at 8 kN.
        assert!((total_x + 6.0 * 8e3).abs() < 1e-6 * 48e3, "{total_x}");
    }

    #[test]
    fn bad_numbers_and_words_are_refused() {
        assert!(beam(vec![], -1.0).text().is_err());
        assert!(beam(vec![0.0], -1.0).text().is_err());
        assert!(beam(vec![f64::NAN], -1.0).text().is_err());
        assert!(beam(vec![5.0; MAX_COUNT + 1], -1.0).text().is_err());
        let evil = Generator::ContinuousBeam {
            spans: vec![5.0],
            udl: -1.0,
            material: "S275\nnode X 0 0".into(),
            section: "IPE300".into(),
        };
        assert!(evil.text().is_err());
        let odd = Generator::Truss {
            kind: TrussKind::Pratt,
            span: 10.0,
            height: 2.0,
            panels: 5,
            load: -1.0,
            material: "S275".into(),
            section: "IPE200".into(),
        };
        assert!(odd.text().is_err());
    }
}
