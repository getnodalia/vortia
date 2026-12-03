// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of the Engineering tools page: which calculator is open, what is typed in its
//! fields and what it answers. The drawing is in `app/tools.rs`; everything here is tested
//! without a window.

use std::collections::HashMap;

use vortia_eng::calc::{self, Report, Tool};

/// What typing in a field comes to.
pub type Outcome = Result<Report, String>;

/// The open calculator and the text in the fields of each one.
#[derive(Debug, Clone, Default)]
pub struct Toolbox {
    selected: usize,
    /// The text of each field, by tool id; a tool's fields are made when it is first opened.
    fields: HashMap<&'static str, Vec<String>>,
    /// What the list of tools is narrowed to.
    pub filter: String,
}

impl Toolbox {
    /// The toolbox on its first calculator.
    pub fn new() -> Self {
        Self::default()
    }

    /// The open calculator.
    pub fn tool(&self) -> &'static Tool {
        calc::tool_or_first(self.selected)
    }

    /// Opens the calculator with this id; an unknown id leaves the open one open.
    pub fn select(&mut self, id: &str) {
        if let Some(at) = calc::tools().iter().position(|t| t.id == id) {
            self.selected = at;
        }
    }

    /// The tools the filter lets through, in the catalogue's order (a tool matches on its id,
    /// its title in `title` and its summary).
    pub fn visible(&self, title: impl Fn(&Tool) -> String) -> Vec<&'static Tool> {
        let needle = self.filter.trim().to_lowercase();
        calc::tools()
            .iter()
            .filter(|t| {
                needle.is_empty()
                    || t.id.contains(&needle)
                    || title(t).to_lowercase().contains(&needle)
                    || t.summary.to_lowercase().contains(&needle)
            })
            .collect()
    }

    /// The text of every field of the open calculator, created from the defaults on first use.
    pub fn fields_mut(&mut self) -> &mut Vec<String> {
        let tool = self.tool();
        self.fields
            .entry(tool.id)
            .or_insert_with(|| tool.inputs.iter().map(|i| show_number(i.default)).collect())
    }

    /// Puts the open calculator's fields back to its defaults.
    pub fn reset(&mut self) {
        let tool = self.tool();
        self.fields.remove(tool.id);
    }

    /// Runs the open calculator on what is typed. A field that is not a number is reported by
    /// name; so is anything the engine refuses.
    pub fn evaluate(&mut self, label: impl Fn(&'static str) -> String) -> Outcome {
        let tool = self.tool();
        let texts = self.fields_mut().clone();
        let mut given = Vec::with_capacity(tool.inputs.len());
        for (input, text) in tool.inputs.iter().zip(&texts) {
            match parse_number(text) {
                Some(v) => given.push((input.name.to_owned(), v)),
                None => return Err(format!("{}: '{}'", label(input.label), text.trim())),
            }
        }
        tool.run(&given).map_err(|e| e.to_string())
    }
}

/// A number as typed: a decimal point or comma, optional exponent, surrounding spaces ignored.
pub fn parse_number(text: &str) -> Option<f64> {
    let t = text.trim().replace(',', ".");
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A number with five significant figures and no trailing zeros; scientific notation for the
/// very large and very small.
pub fn show_number(v: f64) -> String {
    if !v.is_finite() {
        return "—".to_owned();
    }
    let a = v.abs();
    if a == 0.0 {
        return "0".to_owned();
    }
    if !(1.0e-3..1.0e7).contains(&a) {
        let s = format!("{v:.4e}");
        return match s.split_once('e') {
            Some((m, e)) => format!("{}e{e}", trim_zeros(m)),
            None => s,
        };
    }
    let before = a.log10().floor() as i32 + 1;
    let decimals = (5 - before).clamp(0, 8) as usize;
    trim_zeros(&format!("{v:.decimals$}"))
}

fn trim_zeros(s: &str) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, translate};

    #[test]
    fn numbers_are_shown_with_five_figures() {
        assert_eq!(show_number(0.0), "0");
        assert_eq!(show_number(2.0), "2");
        assert_eq!(show_number(1.0 / 3.0), "0.33333");
        assert_eq!(show_number(101_325.0), "101325");
        assert_eq!(show_number(1234.5678), "1234.6");
        assert_eq!(show_number(1.8e-5), "1.8e-5");
        assert_eq!(show_number(-3.0e9), "-3e9");
        assert_eq!(show_number(f64::NAN), "—");
    }

    #[test]
    fn typed_numbers_accept_a_comma_and_reject_everything_else() {
        assert_eq!(parse_number(" 1,5 "), Some(1.5));
        assert_eq!(parse_number("2e3"), Some(2000.0));
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("fast"), None);
        assert_eq!(parse_number("inf"), None);
        assert_eq!(parse_number("NaN"), None);
    }

    #[test]
    fn a_calculator_opens_on_its_defaults_and_answers() {
        let mut b = Toolbox::new();
        b.select("normal-shock");
        assert_eq!(b.tool().id, "normal-shock");
        let outcome = b.evaluate(str::to_owned);
        let report = outcome.unwrap_or_default();
        let m2 = report
            .rows
            .iter()
            .find(|r| r.label == "Downstream Mach")
            .map(|r| r.value);
        assert!(m2.is_some_and(|m| (m - 0.5774).abs() < 1e-4));
    }

    #[test]
    fn editing_a_field_changes_the_answer_and_reset_restores_it() {
        let mut b = Toolbox::new();
        b.select("normal-shock");
        if let Some(f) = b.fields_mut().first_mut() {
            *f = "3".to_owned();
        }
        let m3 = b.evaluate(str::to_owned).unwrap_or_default();
        assert!(
            m3.rows
                .iter()
                .any(|r| r.label == "p2 / p1" && (r.value - 10.333).abs() < 1e-3)
        );
        b.reset();
        assert_eq!(b.fields_mut().first().map(String::as_str), Some("2"));
    }

    #[test]
    fn a_bad_field_is_named_and_a_bad_state_is_the_engines_message() {
        let mut b = Toolbox::new();
        b.select("oblique-shock");
        if let Some(f) = b.fields_mut().get_mut(1) {
            *f = "ten".to_owned();
        }
        let e = b.evaluate(str::to_owned).err().unwrap_or_default();
        assert!(e.contains("Flow deflection") && e.contains("ten"), "{e}");
        if let Some(f) = b.fields_mut().get_mut(1) {
            *f = "50".to_owned();
        }
        let e = b.evaluate(str::to_owned).err().unwrap_or_default();
        assert!(e.contains("no attached shock"), "{e}");
    }

    #[test]
    fn every_calculator_has_its_own_fields() {
        let mut b = Toolbox::new();
        for t in calc::tools() {
            b.select(t.id);
            assert_eq!(b.fields_mut().len(), t.inputs.len(), "{}", t.id);
            assert!(
                b.evaluate(str::to_owned).is_ok(),
                "{} on its defaults",
                t.id
            );
        }
        b.select("no-such-tool");
        assert!(!b.tool().id.is_empty());
    }

    #[test]
    fn the_filter_matches_ids_titles_and_summaries() {
        let mut b = Toolbox::new();
        b.filter = "shock".into();
        let ids: Vec<_> = b
            .visible(|t| t.title.to_owned())
            .iter()
            .map(|t| t.id)
            .collect();
        assert!(ids.contains(&"normal-shock") && ids.contains(&"oblique-shock"));
        assert!(!ids.contains(&"hohmann"));
        b.filter = "  ".into();
        assert_eq!(b.visible(|t| t.title.to_owned()).len(), calc::tools().len());
        b.filter = "xyzzy".into();
        assert!(b.visible(|t| t.title.to_owned()).is_empty());
    }

    // --- Spanish ---------------------------------------------------------------------------

    /// Every string literal in the engine's catalogue that a person reads.
    fn catalogue_texts() -> Vec<String> {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../vortia-eng/src/calc.rs");
        let source = std::fs::read_to_string(path).unwrap_or_default();
        let source = source
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_default()
            .to_owned();
        let mut texts = Vec::new();
        let mut rest = source.as_str();
        while let Some(at) = rest.find('"') {
            let after = rest.get(at + 1..).unwrap_or_default();
            let Some(end) = after.find('"') else { break };
            texts.push(after.get(..end).unwrap_or_default().to_owned());
            rest = after.get(end + 1..).unwrap_or_default();
        }
        texts
    }

    fn is_prose(t: &str) -> bool {
        // Ids and names are one lowercase token; format strings and symbols have no letters
        // of a word; what is left is read by a person.
        t.split_whitespace().count() > 1
            || (t.chars().next().is_some_and(char::is_uppercase)
                && t.chars().filter(|c| c.is_alphabetic()).count() > 2)
    }

    #[test]
    fn every_name_in_the_catalogue_has_a_spanish_line() {
        let known: std::collections::HashSet<&str> = crate::i18n::ES
            .iter()
            .chain(crate::toolbox_es::ES_TOOLS.iter())
            .chain(crate::structures_es::ES_STRUCTURES.iter())
            .chain(crate::heat_es::ES_HEAT.iter())
            .map(|(en, _)| *en)
            .collect();
        let mut missing: Vec<_> = Vec::new();
        for g in calc::Group::ALL {
            if !known.contains(g.title()) {
                missing.push(g.title().to_owned());
            }
        }
        for t in catalogue_texts() {
            if !is_prose(&t) || known.contains(t.as_str()) || symbolic(&t) {
                continue;
            }
            missing.push(t);
        }
        missing.sort();
        missing.dedup();
        assert!(
            missing.is_empty(),
            "no Spanish line for:\n{}",
            missing.join("\n")
        );
    }

    /// Names made of symbols and ratios (`p2 / p1`, `T0 / T`) read the same in both languages.
    fn symbolic(t: &str) -> bool {
        // Units that read the same in both languages, and the stand-in for an empty catalogue.
        let mut run = 0;
        let mut longest = 0;
        for c in t.chars() {
            run = if c.is_lowercase() { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        // A unit has no word of three lowercase letters; "No tool" stands in for an empty catalogue.
        longest < 3
            || t == "No tool"
            || t.contains(" / ")
                && t.split_whitespace()
                    .all(|w| w.chars().count() <= 4 || w == "/")
            || t.starts_with("'{")
            || t.contains('{')
            || t.starts_with("the ")
            || t.starts_with("no ")
            || t.contains(" must ")
            || t.contains(" has no ")
            || t.contains(" is not ")
    }

    #[test]
    fn the_spanish_of_the_tools_does_not_repeat_the_apps_table() {
        let app: std::collections::HashSet<&str> =
            crate::i18n::ES.iter().map(|(en, _)| *en).collect();
        let mut own: Vec<_> = crate::toolbox_es::ES_TOOLS
            .iter()
            .map(|(en, _)| *en)
            .collect();
        let n = own.len();
        own.sort_unstable();
        own.dedup();
        assert_eq!(n, own.len(), "a line is repeated");
        assert!(
            own.iter().all(|en| !app.contains(en)),
            "a line is also in the app's table"
        );
        assert!(
            crate::toolbox_es::ES_TOOLS
                .iter()
                .all(|(en, es)| !en.is_empty() && !es.is_empty())
        );
    }

    #[test]
    fn a_tool_title_translates() {
        assert_eq!(
            translate(Lang::Es, "Standard atmosphere"),
            "Atmósfera estándar"
        );
        assert_eq!(
            translate(Lang::En, "Standard atmosphere"),
            "Standard atmosphere"
        );
    }
}
