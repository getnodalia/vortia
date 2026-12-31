// SPDX-License-Identifier: GPL-3.0-or-later
//! The Spanish of what the engines refuse: the messages of `vortia_struct` and `vortia_eng`.
//!
//! The engines say their errors in English, once, where they are found, and know nothing about
//! the language of the window or the terminal. Whoever shows one hands it to [`spanish`], which
//! matches it against the templates below (`{}` is a value, `{q}` a quantity named in the
//! message) and says it in Spanish. A message no template fits comes back as it
//! was. The test at the end reads the engines' sources and fails when a message, or a quantity
//! it names, has no line here, so a new refusal cannot ship in English alone.

mod templates;

use templates::{quantities, templates};

/// The message in Spanish; one no template fits comes back as it was.
pub fn spanish(english: &str) -> String {
    translate_to_spanish(english)
}

/// Whether the environment names Spanish as the language of the person (`es_ES.UTF-8`).
///
/// `VORTIA_LANG` wins when it is set (`es` or `en`); otherwise the first of `LC_ALL`,
/// `LC_MESSAGES`, `LANGUAGE` and `LANG` that says something besides `C` or `POSIX` decides.
pub fn environment_is_spanish() -> bool {
    is_spanish(|name| std::env::var(name).ok())
}

fn is_spanish(var: impl Fn(&str) -> Option<String>) -> bool {
    let tag = ["VORTIA_LANG", "LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
        .into_iter()
        .filter_map(var)
        .find(|value| !value.is_empty() && value != "C" && value != "POSIX");
    tag.is_some_and(|tag| {
        let tag = tag.to_ascii_lowercase();
        tag == "es" || tag.starts_with("es_") || tag.starts_with("es-") || tag.starts_with("es.")
    })
}

fn translate_to_spanish(english: &str) -> String {
    // A line of a text model: "line 4: node A is not defined".
    if let Some((number, rest)) = english
        .strip_prefix("line ")
        .and_then(|r| r.split_once(": "))
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
    {
        return format!("línea {number}: {}", translate_to_spanish(rest));
    }
    let mut best: Option<(usize, &str, Vec<&str>)> = None;
    for (en, es) in templates() {
        if let Some(values) = fill(en, english) {
            let weight = en.len() - en.matches("{}").count() * 2 - en.matches("{q}").count() * 3;
            if best.as_ref().is_none_or(|(w, _, _)| weight > *w) {
                best = Some((weight, es, values));
            }
        }
    }
    match best {
        Some((_, es, values)) => build(es, &values),
        None => english.to_owned(),
    }
}

/// The values a template takes from a message, or `None` when the message is not that template.
fn fill<'a>(template: &str, message: &'a str) -> Option<Vec<&'a str>> {
    let pieces = literals(template);
    let (first, last) = (pieces.first()?, pieces.last()?);
    if pieces.len() == 1 {
        return (message == *first).then(Vec::new);
    }
    let rest = message.strip_prefix(first)?;
    let rest = rest.strip_suffix(last)?;
    let middle = pieces.get(1..pieces.len() - 1)?;
    let mut values = Vec::with_capacity(pieces.len() - 1);
    let mut at = 0;
    for piece in middle {
        let found = rest.get(at..)?.find(piece)?;
        values.push(rest.get(at..at + found)?);
        at += found + piece.len();
    }
    values.push(rest.get(at..)?);
    Some(values)
}

/// The text between the holes of a template (`{}` and `{q}`).
fn literals(template: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = template;
    loop {
        let hole = [rest.find("{}"), rest.find("{q}")]
            .into_iter()
            .flatten()
            .min();
        match hole {
            Some(at) => {
                out.push(rest.get(..at).unwrap_or_default());
                let width = if rest.get(at..).is_some_and(|r| r.starts_with("{q}")) {
                    3
                } else {
                    2
                };
                rest = rest.get(at + width..).unwrap_or_default();
            }
            None => {
                out.push(rest);
                return out;
            }
        }
    }
}

/// A Spanish template with its holes filled in order; a `{q}` is said in Spanish, and the
/// first letter is a capital when the sentence starts with it.
fn build(template: &str, values: &[&str]) -> String {
    let mut out = String::new();
    let mut values = values.iter();
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        out.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        if let Some(after) = tail.strip_prefix("{q}") {
            let (said, translated) = values.next().map_or_else(Default::default, |v| quantity(v));
            if out.is_empty() && translated {
                out.push_str(&capitalise(&said));
            } else {
                out.push_str(&said);
            }
            rest = after;
        } else if let Some(after) = tail.strip_prefix("{}") {
            if let Some(v) = values.next() {
                out.push_str(v);
            }
            rest = after;
        } else {
            out.push('{');
            rest = tail.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out
}

/// A quantity named in a message, in Spanish with its article; one that is not known (a symbol,
/// an input name) stays as it was, and is not capitalised.
fn quantity(english: &str) -> (String, bool) {
    let lower = english.to_lowercase();
    for (en, es) in quantities() {
        let Some(values) = fill(en, &lower) else {
            continue;
        };
        // The values are the person's own (a node's name): take them from the original text.
        let originals: Vec<&str> = values
            .iter()
            .map(|v| {
                let at = (v.as_ptr() as usize).saturating_sub(lower.as_ptr() as usize);
                english.get(at..at + v.len()).unwrap_or(v)
            })
            .collect();
        return (build(es, &originals), true);
    }
    (english.to_owned(), false)
}

fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn es(english: &str) -> String {
        spanish(english)
    }

    #[test]
    fn a_message_no_template_fits_is_left_alone() {
        assert_eq!(
            es("The model has no frobnicator"),
            "The model has no frobnicator"
        );
    }

    #[test]
    fn a_period_that_turns_is_said_as_a_part_of_a_turn() {
        let said = es(
            "the periodic sides 'a' and 'b' do not match: the face at (1.0 -0.5 0.0) has none a period of 1/6 of a turn away on the other side",
        );
        assert!(said.contains("no tiene otra a 1/6 de vuelta"), "{said}");
    }

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    #[test]
    fn the_environment_names_the_language() {
        assert!(is_spanish(env(&[("LANG", "es_ES.UTF-8")])));
        assert!(is_spanish(env(&[("LANG", "es")])));
        assert!(!is_spanish(env(&[("LANG", "en_US.UTF-8")])));
        assert!(!is_spanish(env(&[])));
        // `C` says nothing, so the next variable decides; the override beats them all.
        assert!(is_spanish(env(&[("LC_ALL", "C"), ("LANG", "es_MX.UTF-8")])));
        assert!(!is_spanish(env(&[
            ("VORTIA_LANG", "en"),
            ("LANG", "es_ES.UTF-8")
        ])));
        assert!(is_spanish(env(&[
            ("VORTIA_LANG", "es"),
            ("LANG", "en_US.UTF-8")
        ])));
        // A language that only starts with the letters is not Spanish.
        assert!(!is_spanish(env(&[("LANG", "est_EE.UTF-8")])));
    }

    #[test]
    fn archive_messages_keep_the_file_name_and_explain_the_failure() {
        let reason = es("no readable matching case");
        assert_eq!(
            es(&format!("cannot verify demo 1.dat.h5 ({reason})")),
            "no se pudo verificar demo 1.dat.h5 (no se encontró un caso legible asociado)"
        );
        assert_eq!(es("empty mesh a.msh"), "malla vacía en a.msh");
        assert_eq!(es("ambiguous case"), "hay varios casos posibles");
    }

    #[test]
    fn a_message_with_values_is_filled_in() {
        assert_eq!(
            es("Member AB has no section"),
            "La barra AB no tiene perfil"
        );
        assert_eq!(
            es("The model is too large (at most 100000 nodes and 100000 members)"),
            "El modelo es demasiado grande (como máximo 100000 nudos y 100000 barras)"
        );
    }

    #[test]
    fn a_quantity_is_said_in_spanish_and_capitalised_at_the_start() {
        assert_eq!(
            es("The width must be a positive number, got -3"),
            "El ancho debe ser un número positivo, no -3"
        );
        assert_eq!(
            es("A load at 7 m is outside member AB (length 6 m)"),
            "Una carga a 7 m queda fuera de la barra AB (longitud 6 m)"
        );
        assert_eq!(
            es("The x of node A must be a finite number, got NaN"),
            "La coordenada x del nudo A debe ser un número finito, no NaN"
        );
        assert_eq!(
            es("airspeed must be a positive number, got 0"),
            "La velocidad del aire debe ser un número positivo, no 0"
        );
    }

    #[test]
    fn a_quantity_that_is_a_symbol_stays_as_it_was() {
        assert_eq!(
            es("sx must be a finite number"),
            "sx debe ser un número finito"
        );
    }

    #[test]
    fn a_line_of_a_model_keeps_its_number() {
        assert_eq!(
            es("line 4: node Z is not defined"),
            "línea 4: el nudo Z no está definido"
        );
        assert_eq!(
            es("line 9: section needs a name"),
            "línea 9: un perfil necesita un nombre"
        );
        assert_eq!(
            es("line 2: define a section before the members"),
            "línea 2: define un perfil antes de las barras"
        );
    }

    #[test]
    fn the_instability_names_the_movement() {
        assert_eq!(
            es(
                "The structure is not stable: nothing stops the vertical movement of node B. Check that the supports hold it and that its members are connected"
            ),
            "La estructura no es estable: nada impide el movimiento vertical del nudo B. Comprueba que los apoyos la sujetan y que sus barras están conectadas"
        );
    }

    #[test]
    fn the_more_specific_template_wins() {
        // "{} must be a finite number" must not swallow the version that reports the value.
        assert_eq!(
            es("temperature must be a finite number, got NaN"),
            "La temperatura debe ser un número finito, no NaN"
        );
    }

    #[test]
    fn what_no_template_fits_is_returned_as_it_came() {
        assert_eq!(es("something else entirely"), "something else entirely");
    }

    #[test]
    fn every_template_has_matching_holes_and_fits_itself() {
        for (en, es_text) in templates().iter().chain(quantities()) {
            let holes = |t: &str| t.matches("{}").count() + t.matches("{q}").count();
            assert_eq!(holes(en), holes(es_text), "{en}");
            let sample = en.replace("{q}", "x").replace("{}", "7");
            assert!(fill(en, &sample).is_some(), "{en}");
        }
    }

    /// The refusals the calculators really give: every tool run with each input in turn pushed
    /// to values that the relations refuse. Whatever it says, it says in Spanish.
    #[test]
    fn every_refusal_a_calculator_gives_is_in_spanish() {
        let mut untranslated = std::collections::BTreeSet::new();
        let mut refusals = 0;
        for tool in vortia_eng::calc::tools() {
            for (k, _) in tool.inputs.iter().enumerate() {
                for bad in [0.0, -1.0, 1.0e12, 0.5, 5.0, 100.0] {
                    let given: Vec<(String, f64)> = tool
                        .inputs
                        .iter()
                        .enumerate()
                        .map(|(j, i)| (i.name.to_owned(), if j == k { bad } else { i.default }))
                        .collect();
                    if let Err(error) = tool.run(&given) {
                        refusals += 1;
                        let english = error.to_string();
                        if es(&english) == english {
                            untranslated.insert(format!("{}: {english}", tool.id));
                        }
                    }
                }
            }
        }
        assert!(
            refusals > 50,
            "only {refusals} refusals: the sweep is broken"
        );
        assert!(
            untranslated.is_empty(),
            "refusals in English:\n{}",
            untranslated.into_iter().collect::<Vec<_>>().join("\n")
        );
    }

    /// The same for models: a model each way of being wrong.
    #[test]
    fn every_refusal_the_structures_engine_gives_is_in_spanish() {
        let head = "material S355 e=210 fy=355\nsection S a=53.8 i=8356 h=300\n";
        let nodes = "node A 0 0\nnode B 4 0\nmember AB A B\n";
        let bodies = [
            String::new(),
            nodes.to_owned(),
            format!("{nodes}support A pin\nsupport B pin\nload member AB point p=1 a=9\n"),
            format!("{nodes}support A pin\nload member AB trap w1=1 w2=2 from=3 to=1\n"),
            format!("{nodes}support A pin\nsupport B roller\nsupport A zzz\n"),
            "frobnicate".to_owned(),
            "node A x y".to_owned(),
            "node A 0 0\nnode A 1 1".to_owned(),
            "member AB A B".to_owned(),
            "material X e=-5\nsection T tube d=10 t=9\n".to_owned(),
            "section Q ibeam h=10 b=10 tw=9 tf=9\n".to_owned(),
            "section R rect b=0 h=0\n".to_owned(),
            "support Q pin\nload node Z fy=1\nload member ZZ udl w=1\nload\n".to_owned(),
            format!("{nodes}support A pin\nsupport B roller\nload member AB udl w=nan\n"),
            "node A 1e300 0\nnode B 1 0\nmember AB A B\n".to_owned(),
        ];
        let mut refusals = 0;
        for body in bodies {
            for text in [format!("{head}{body}"), body] {
                for line in 0..=text.lines().count() {
                    // One statement at a time, so that every statement's own refusal shows.
                    let one: String = text
                        .lines()
                        .skip(line)
                        .take(1)
                        .collect::<Vec<_>>()
                        .join("\n");
                    for candidate in [text.clone(), one] {
                        if let Err(error) = vortia_struct::text::parse(&candidate)
                            .and_then(|m| vortia_struct::solve(&m).map(|_| ()))
                        {
                            refusals += 1;
                            let english = error.to_string();
                            assert_ne!(es(&english), english, "{english}");
                        }
                    }
                }
            }
        }
        assert!(
            refusals > 20,
            "only {refusals} refusals: the sweep is broken"
        );
    }

    // --- the engines' sources: nothing they say is missing here -----------------------------

    /// The text of every string literal that starts a call of `head` (`invalid(`, `err(` …) in
    /// `source`, escapes resolved and every `{…}` written `{}`.
    fn literals_after(source: &str, heads: &[&str], immediate: bool) -> Vec<String> {
        let source = source.split("#[cfg(test)]").next().unwrap_or(source);
        let mut out = Vec::new();
        for head in heads {
            let mut from = 0;
            while let Some(found) = source[from..].find(head) {
                let start = from + found;
                from = start + head.len();
                let before = source[..start].chars().last();
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') && !head.contains("::") {
                    continue;
                }
                if immediate && !source[from..].starts_with('"') {
                    continue;
                }
                if let Some(text) = first_literal(&source[from..]) {
                    out.push(normalise(&text));
                }
            }
        }
        out
    }

    /// The first string literal of a call, if one comes before the call closes.
    fn first_literal(rest: &str) -> Option<String> {
        let mut depth = 1;
        for (i, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return None;
                    }
                }
                '"' => {
                    let mut text = String::new();
                    let mut escaped = false;
                    let body = &rest[i + 1..];
                    let mut it = body.chars().peekable();
                    while let Some(ch) = it.next() {
                        if escaped {
                            match ch {
                                'n' => text.push('\n'),
                                '\n' => {
                                    while it.peek().is_some_and(|c| c.is_whitespace()) {
                                        it.next();
                                    }
                                }
                                other => text.push(other),
                            }
                            escaped = false;
                        } else if ch == '\\' {
                            escaped = true;
                        } else if ch == '"' {
                            return Some(text);
                        } else {
                            text.push(ch);
                        }
                    }
                    return None;
                }
                _ => {}
            }
        }
        None
    }

    /// `"{what} at {a:.3} m"` becomes `"{} at {} m"`.
    fn normalise(literal: &str) -> String {
        let mut out = String::new();
        let mut in_hole = false;
        for c in literal.chars() {
            match (c, in_hole) {
                ('{', false) => {
                    in_hole = true;
                    out.push_str("{}");
                }
                ('}', true) => in_hole = false,
                (_, true) => {}
                (c, false) => out.push(c),
            }
        }
        out
    }

    fn known(template: &str) -> bool {
        templates()
            .iter()
            .any(|(en, _)| en.replace("{q}", "{}") == template)
    }

    fn known_quantity(name: &str) -> bool {
        let key = name.to_lowercase();
        quantities().iter().any(|(en, _)| *en == key)
    }

    const MESSAGE_HEADS: &[&str] = &[
        "invalid(",
        "domain(",
        "no_solution(",
        "err(",
        "Error::Mechanism(",
        "notes.push(",
        "Error::NoSolution {",
        "Error::Domain {",
        "Error::Singular(",
        "Error::NotConverged(",
        "Error::Mesh(",
    ];
    const QUANTITY_HEADS: &[&str] = &[
        "positive(",
        "non_negative(",
        "finite(",
        "check(",
        "fin(",
        "within(",
        "pos(&format!(",
        "fin(&format!(",
        "what: ",
    ];

    macro_rules! engine_sources {
        ($($path:literal),* $(,)?) => {
            [$(($path, include_str!(concat!("../../", $path))),)*]
        };
    }

    #[test]
    fn every_message_the_engines_say_is_translated() {
        let sources = engine_sources![
            "vortia-struct/src/dynamic.rs",
            "vortia-struct/src/edit.rs",
            "vortia-struct/src/element.rs",
            "vortia-struct/src/modal.rs",
            "vortia-struct/src/space.rs",
            "vortia-struct/src/space/buckling.rs",
            "vortia-struct/src/space_edit.rs",
            "vortia-struct/src/space_text.rs",
            "vortia-struct/src/model.rs",
            "vortia-struct/src/sections.rs",
            "vortia-struct/src/solver.rs",
            "vortia-struct/src/text.rs",
            "vortia-eng/src/aero.rs",
            "vortia-eng/src/atmosphere.rs",
            "vortia-eng/src/calc.rs",
            "vortia-eng/src/fluids.rs",
            "vortia-eng/src/gasdynamics.rs",
            "vortia-eng/src/lib.rs",
            "vortia-eng/src/mechanics.rs",
            "vortia-eng/src/pipeflow.rs",
            "vortia-eng/src/propulsion.rs",
            "vortia-eng/src/solve.rs",
            "vortia-eng/src/thermal.rs",
            "vortia-fem/src/abaqus_solid.rs",
            "vortia-fem/src/elasticity.rs",
            "vortia-fem/src/heat.rs",
            "vortia-fem/src/mesh_solid.rs",
            "vortia-fem/src/sparse.rs",
        ];
        let mut missing = Vec::new();
        let mut seen = 0;
        for (path, source) in sources {
            for message in literals_after(source, MESSAGE_HEADS, false) {
                // The helpers that take the whole message as an argument are not messages.
                if message.is_empty() || !message.contains(' ') {
                    continue;
                }
                seen += 1;
                if !known(&message) && !known_quantity(&message) {
                    missing.push(format!("{path}: {message}"));
                }
            }
        }
        assert!(seen > 100, "only {seen} messages found: the scan is broken");
        assert!(
            missing.is_empty(),
            "messages without a Spanish template:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn every_quantity_the_engines_name_is_translated() {
        let sources = engine_sources![
            "vortia-struct/src/model.rs",
            "vortia-struct/src/sections.rs",
            "vortia-struct/src/solver.rs",
            "vortia-eng/src/aero.rs",
            "vortia-eng/src/atmosphere.rs",
            "vortia-eng/src/gasdynamics.rs",
            "vortia-eng/src/mechanics.rs",
            "vortia-eng/src/pipeflow.rs",
            "vortia-eng/src/propulsion.rs",
            "vortia-eng/src/thermal.rs",
            "vortia-eng/src/fluids.rs",
            "vortia-fem/src/heat.rs",
        ];
        let mut missing = Vec::new();
        let mut seen = 0;
        for (path, source) in sources {
            for name in literals_after(source, QUANTITY_HEADS, true) {
                seen += 1;
                if !known_quantity(&name) {
                    missing.push(format!("{path}: {name}"));
                }
            }
        }
        assert!(
            seen > 50,
            "only {seen} quantities found: the scan is broken"
        );
        assert!(
            missing.is_empty(),
            "quantities without a Spanish name:\n{}",
            missing.join("\n")
        );
    }

    #[test]
    fn every_message_the_command_line_says_is_translated() {
        let sources = engine_sources![
            "vortia-cli/src/calc.rs",
            "vortia-cli/src/forces.rs",
            "vortia-cli/src/main.rs",
            "vortia-cli/src/new.rs",
            "vortia-cli/src/post.rs",
            "vortia-cli/src/repair.rs",
            "vortia-cli/src/section.rs",
            "vortia-cli/src/sketch.rs",
            "vortia-cli/src/structure.rs",
        ];
        const HEADS: &[&str] = &[
            "usage_error(",
            "Failure::Usage(",
            "Failure::Failed(",
            "fail!(",
            "ok_or(",
            "ok_or_else(",
        ];
        let mut missing = Vec::new();
        let mut seen = 0;
        for (path, source) in sources {
            for message in literals_after(source, HEADS, false) {
                // Bare placeholders (`{}`, `{e}`) and one-word strings carry no sentence of ours.
                if !message.contains(' ') || message.starts_with("{}: ") {
                    continue;
                }
                seen += 1;
                if !known(&message) {
                    missing.push(format!("{path}: {message}"));
                }
            }
        }
        assert!(seen > 25, "only {seen} messages found: the scan is broken");
        assert!(
            missing.is_empty(),
            "messages without a Spanish template:\n{}",
            missing.join("\n")
        );
    }
}
